# SPEC: Host I/O Lifecycle

| Field | Value |
|---|---|
| Status | Current |
| Phase | 9 |
| Created | 2026-09-11 |
| Last reviewed | 2026-12-30 |
| Based on | ADR-0036, ADR-0021, ADR-0032, ADR-0061, ADR-0063, ADR-0064, ADR-0082, ADR-0084, ADR-0089, ADR-0111, ADR-0114, ADR-0115 |
| Invariant prefix | IO |
| Supersedes | — |
| Superseded by | — |

Only a `Current` specification constrains implementation; see [README.md](README.md).
Everything here is what Studio does.

## Scope

How Studio opens, runs and closes an output device, and how a playing song receives
commands and edits. Hardware clock mapping belongs to
[ADR-0022](../decisions/ADR-0022-hardware-time-mapping.md).

## Invariants

### IO-INV-001 — One owner per stream

One output owner opens, runs and closes the device outside the audio callback. Each opened
stream has its own checked number, which is never reused. Input, errors and completions that
belong to an earlier stream do nothing to a later one. A stream that starts to close keeps
everything its callback can reach until the callback has ended.

### IO-INV-002 — Stopping and changing the device

A musical stop may leave the device running with silence. Closing the device ends the
callback first and frees memory afterwards, never on the audio thread. Another rate, layout
or block size is a new stream. A callback that is larger than was prepared is silenced and
ends the stream. A failed preparation leaves the project and the song that plays as they were.

### IO-INV-003 — Only what was asked for

A device that does not report its block size is refused; a guess is never used as a limit.
A chosen device, rate or period is never replaced by another one. A name that matches more
than one device is refused.

### IO-INV-004 — A lost device

A lost device ends playback and shows the first cause. An active recording keeps every
accepted note. Nothing starts again by itself; the user starts playback.

### IO-INV-006 — What is shown

The output reports the rate and period in use, missing frames, and the cause of a failure.
The callback only writes to memory prepared for it. Text and logging happen elsewhere.

## Conformance tests

A row names the tests that pin the rule. Studio tests are in
`crates/studio/src/app/playback/`. `streaming_arrangement_*` is in `crates/render`. The
others are engine tests.

| Rule | Tests and gaps |
|---|---|
| IO-INV-001 | `retries_rejected_periods_with_fresh_queues_until_a_supported_rate_opens`. |
| IO-INV-002 | `an_invalid_callback_is_terminal_and_consumes_nothing`, `quarantine_blocks_reopen_after_overflow_or_unconfirmed_exit`. |
| IO-INV-003 | `explicit_output_never_falls_back`, `refuses_unsupported_devices_and_prefers_48k`, `alsa_period_and_retirement_evidence_matches_locked_dependencies`. |
| IO-INV-004 | `a_failure_with_lost_keys_keeps_a_partial_take`. |
| IO-INV-006 | `queued_retrigger_retains_the_first_backend_error_after_retirement`. |
| Compiled session | `delayed_collection_preserves_stop_and_resume_under_every_partition`, `actual_threads_prepare_and_render_with_disjoint_mutable_owners`, `loss_without_a_final_callback_cancels_transit_and_runtime_ownership` |
| Running reset | `prepared_start_cuts_crossing_notes_and_plays_later_onsets`, `running_fade_has_the_same_endpoint_and_receipt_under_every_partition`, `interrupted_fade_silences_the_outer_block_and_promotes_only_a_closed_origin`, `a_carried_lfo_sounds_as_if_nothing_was_edited`, `streaming_arrangement_applies_live_parameters_and_running_replacement_with_last_valid_plan` |
| Observation | `actual_session_taps_are_passive_across_partitions_transport_and_subscriber_stalls`, `observers_follow_actual_successor_quanta_without_changing_sound` |

## Studio output

Studio plays every preview, loop and arrangement through one output owner in
`crates/studio/src/app/playback/`. The project never stores the output request.

One worker thread renders blocks of 256 frames and puts them in a ring of 8192
stereo frames. The device callback only moves finished frames. It never renders,
allocates, locks or logs. The worker is allowed to do all of these.

- **Backend.** CPAL on ALSA under Linux. Another backend or platform refuses to open.
  The endpoints are the system default and `alsa:pipewire`. A PipeWire identity
  that matches more than one device refuses.
- **Format.** Stereo f32 only. Automatic rate tries 48, 44.1 and 96 kHz in that order.
  A chosen rate or period is never replaced by another one.
- **Period.** The opened stream reports its period, and the callback bound is that period.
  A period of zero or above 2048 frames refuses. An unusable trial closes
  completely before the next one opens. A callback with any other size is silenced,
  faults the output and says that it must be reopened.
- **Render ahead.** Playback starts at three periods, at least 768 frames. The
  target always leaves room for one more block. In an arrangement and in calibration it
  rises after missing frames, a low queue or a slow block, and returns towards the start
  value after 64 good blocks. Previews and pattern loops keep the start value.
- **Callback.** A frame carries the generation of its press. Old generations,
  nonfinite samples and missing frames play as silence. Missing frames are counted.
  The output applies a gain of 0.125 and limits samples to the range -1 to 1.
- **Identity.** Each opened stream gets a checked connection number that is never reused.
  Only one stream is open at a time. A new one waits at most 250 ms for the old one to close.
- **Failure.** A backend error, a wrong callback size or 500 ms without consumed
  frames ends playback. The first cause is kept and shown. There is no automatic
  retry; the user starts playback again.
- **Close.** Dropping the stream joins the ALSA worker before the ring, fault queue or
  gate can be freed. A test pins the CPAL and ringbuf versions this relies on. If a callback
  token is still alive, or the fault queue of 256 entries overflowed, the owner keeps the
  backing and refuses every later open until Studio restarts.

Studio opens no audio input and no MIDI input.
Keys from the user interface go through `LiveInputStream`.

Preview keys and loop recording use provisional producer shares, and physical timing is
not measured ([ADR-0022](../decisions/ADR-0022-hardware-time-mapping.md)). Studio claims
neither capacity nor placement against hardware time.

A take that a playback or device failure ends keeps every accepted note. It is `Complete`,
or `Partial` when keys were lost, and the reason is shown.

## Ordered compiled transport

[ADR-0061](../decisions/ADR-0061-ordered-compiled-session-ownership.md) fixes the order. A
stopped session holds its position while silent quanta advance the engine clock. Play
prepares a new activation from that position. Commands name quantum-aligned engine times in
submission order, and each new quantum handles its commands before the scheduler runs. A Stop
at the same time as a Play cancels it. One Play at a time may be outstanding, and one command
slot is kept for Stop. A callback fault silences the whole output and closes the session.

## Split compiled session

[ADR-0064](../decisions/ADR-0064-concurrent-compiled-session-handoff.md) adds
`SessionControl` and `SessionAudio` under `host::session::transfer`. Fresh
preparation checks plan/profile geometry and publication bounds and prepares the
command limits for both halves. Control owns the minter and admitted list;
audio owns renderer, registry, scheduler and slots. Only an immutable plan is
shared. The control metadata and command boxes are separately bounded; queue
storage remains a concrete host charge.

Preparing a command reserves one credit through delivery and collection. One
outstanding Play and the Stop reserve apply across all packet locations, including
unpublished and returned packets. An unpublished or rejected-send packet must be
returned through `cancel`; a completed one through `collect`. Collection resolves
the retained activation off-thread before returning credit. Failure returns the
owning packet. Older collected serials cannot overwrite a newer playback snapshot.

Command origins include the prepared table identity. Epoch and plan equality alone
cannot identify a table, including when one compiled plan is cloned and prepared
again. Scheduler and activation collection also preflight table identity.

A host drains a bounded queue prefix at its declared callback ingress cut, then
renders. Publication after the cut waits for a later callback. Commands delivered
before their requested boundaries are applied in submission order. Late delivery yields `DeliveryRefused`, including
for Stop; it does not silently apply later. A surviving Play must still match its
prepared stopped position at the actual boundary. These ordinary refusals never
fault the renderer or erase other audio. Protocol/origin/order/full errors return
the packet without insertion, and a host must retain any failed transfer.

`take_completed` moves a command box without freeing it. Backend shutdown closes
admission, fences callbacks and only then calls `close_after_quiescence`; remaining
runtime commands become retained cancellations. The host also recovers queued and
unpublished packets. A stalled completion reader cannot delay an already admitted
Stop. A terminal render fault silences the complete buffer, prevents later rendering
and leaves commands collectable after the fence.

### Running compiled reset

[ADR-0082](../decisions/ADR-0082-running-compiled-plan-reset.md) extends ADR-0064
and ADR-0009 with a compiled-only running reset through `PreparedPlanReplacement`.
Studio's arrangement playback uses it for every structural edit while playing. Preparation requires acknowledged Playing, no
uncollected command, no other candidate and no external producer declaration. A fresh pair, Q-frame
scratch and admitted timeline exist before a future aligned boundary B is selected.
The preparation event limit bounds cold timeline width, not producer density.
Studio admits 131,072 events as a provisional limit, with no producer reselection.

The successor is bootstrapped off-thread at B and the old anchor's position P through
its own ordinary Play activation. Adoption and collection finish without rendering a
DSP quantum: clock B, carry zero, empty exchange/credits, and catch-up/release charge
owed for the first actual quantum. New generation, epoch, table and issuer counters stay
intact. The payload is private until installation and its initial debt cannot be used
for a second activation. Position is never clamped to the edited end. When an edit
puts the end before the playhead, `ArrangementPlayback` emits nothing past the new end
and then stops or repeats as it does at every end.

Audio verifies source origin, command watermark, Playing anchor, exact B and empty
carry, plus the successor certificate. Late or changed-state attempts return Refused
without changing old audio. A successful exchange keeps both owners for exactly Q output
frames with old*(1-t)+new*t, t=(frame+1)/Q. The final frame preserves new sample bits.
Old registry and authoritative minter end together only after the fade, off-thread;
no old identity addresses the fresh table. No live release law changes.

[ADR-0111](../decisions/ADR-0111-global-lfos-through-running-resets.md) lets global LFOs
run on through this reset. `SessionControl::carry_lfos` takes the pairs of nodes that are
the same authored LFO in both plans, checks them against both and stores their slots in
the candidate, charged to its metadata allowance. Installation copies those states without allocation. A pair carries only
when waveform, seed and tempo sync are equal. A changed rate, depth, polarity or phase
offset applies from the carried phase. An LFO outside the pairs starts fresh.
Arrangement playback pairs Mod Grid LFOs by node and assigned track.

The owning return appears only after the fade. Collection clears the old credit before
promoting the fresh controller with its own counters and ledger. Return pressure retains
both owners and blocks new transport/edits. Any render failure silences the whole outer
callback, retains both owners, and returns Interrupted for closed-origin teardown. It
never resumes the old plan or acknowledges clean audio.

A pending seek, command or replacement makes the session busy. A busy attempt returns the
compiled candidate, and the caller retries on a later block without a new compile. So does
an attempt whose boundary would pass the end of the running arrangement. A refusal keeps
the running arrangement and its metadata.

### Session observation

`SessionAudio::render_observed` passes rendered quanta to the meters and scopes. Idle quanta
give no samples. [ADR-0084](../decisions/ADR-0084-observation-tap-handoff.md) moves the
readers to the new plan when a running reset is admitted; they read the new sound before the
fade gain. A failed handoff ends the old readers and never refuses the sound. A refused sound
leaves the readers alone.

### Live notes

`LiveInputStream` plays the keys of the user interface in previews and pattern loops. It owns
one plan and one live producer, keeps held keys and their pedal state, and has a separate lane
where a newer parameter value replaces a waiting one. A full result store refuses a new input
by name. Stop and panic always have room. A pattern edit that the running stream cannot take
stops the loop, and the next playback prepares a fresh stream.
Only the live-note operations of this owner run on the callback; preparation does not.

## Unresolved questions

| Question | Blocking? | ADR or task |
|---|---|---|
| Hardware clock mapping and latency | Before any claim about physical timing | ADR-0022 |
| Another audio backend | Before enabling it | ADR-0063 |

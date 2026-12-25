# D1 — Play a patch

D1.1 implements device-free audition in [the native renderer](../../crates/render/src/owned_patch/jobs/audition.rs).
The [Studio command](../../crates/studio/README.md#preview-an-instrument) supplies an explicit instrument ID.
D1.2 adds keyboard control and D1.3 applies live filter cutoff edits. D1.4 adds Linux ALSA output. The
[workspace checks](workspace-spec.md) and [workflow order](../ROADMAP.md#view-priorities)
define the user-visible goal. Keep transport, pattern playback, physical MIDI
and recording out of the first demonstration.

## D1.1 — Device-free checks

Run `cargo test --locked -p pertylizer-studio -- audition_tests`. The neutral
track comparison primes one silent Core quantum on each path, then compares
every stereo sample at equal musical times. The independent saw test compares
the fifth harmonic over 110 periods of A4. Its two render partitions must
match exactly. The white-box `audition_quotes_omit_exactly_the_track_stage`
test checks the IR shape and physical voice count. These checks cover one
supported patch family. They do not measure backend latency or hardware.

### Acceptance criteria

1. Start from the committed project snapshot, document identity and revision,
   selected or pinned InstrumentId and a fixed stereo host profile. Add an
   instrument audition binding in [native lowering](../../crates/render/src/owned_patch.rs).
   Share graph lowering, validation, tuning, patch trim, velocity, instrument
   and channel processing and master output. Omit the arrangement TrackMix
   explicitly. An unplaced instrument must work. Never synthesize a placement,
   borrow an arbitrary track or change the project. Reject dependencies on
   unavailable routing, invalid pitch, unsupported performance settings and
   unsupported audio paths with the specific reason. Check all binding,
   auxiliary, IR and Core storage estimates against the resulting graph.
   Keep the existing compiled-source path and its storage checks unchanged.
2. Build one live producer with no compiled source, polyphonic articulation
   and no stealing. [LiveInputStream](../../crates/engine/src/host/live.rs)
   admits a range of 1–8. [GraphIr::voice_instances](../../crates/engine/src/ir.rs)
   derives physical width from producer identities. Use an explicitly labelled
   preview with at most eight voices, one held key and room for tails. Refuse
   fewer than two voices for this prototype. Keep authored limits unchanged.
   Compare a single note to the equivalent compiled reference with neutral
   track mix and identical timing. Stop if the preview alters the agreed
   signal path, cannot be admitted or exceeds its measured storage budget.
3. Use Connection Lab instrument 23 at MIDI 69 for wiring. Explain the missing
   oscillator connection, then connect 42 out to 43 in and require finite,
   non-silent PCM. Its reference tuning, sine and zero release make it a poor
   listening test. Also test a separate 12-TET saw patch with a low-pass filter,
   amplifier and 250 ms envelope release, no delay or reverb. At 48 kHz,
   compare otherwise identical A4 renders with and without a cutoff change
   from 8 kHz to 800 Hz after one second. Require identical pre-edit samples,
   lower upper-harmonic energy after settling, one executed onset, nonzero
   energy in the first 50 ms after release and silence by 500 ms. Verify
   several block partitions, a rapid tap and retrigger during the tail.
   The final listening check requires hearing both changes on a real device.

## D1.2 — Own the press until it settles

Run `cargo test --locked -p pertylizer-studio -- audition_ui` for the
device-free keyboard checks. The [worker](../../crates/studio/src/app/playback/worker.rs)
discards rendered PCM when Audio is off. It retires a released plan after one second of
continuous digital silence or reports a tail cut at 30 seconds. A new
gesture on the same instrument and revision can reuse a ringing plan.
Only the cutoff edits described below keep preview active. Panic interrupts
the render owner directly. See D1.4 for device shutdown and callback ownership.

A document-level controller owns one active gesture outside the keyboard
widget. A new prepared plan gets a fresh generation and a fresh input source.
Publish ready only for the current document, compile request, instrument and
device profile. Reject stale results, duplicate presses and presses while the
target differs or a release is outstanding. Keep the original generation,
gesture identity, target, key and channel until termination. Give on and off
distinct increasing AuditionIds. No reuse on exhaustion.

Hold arms the next press. Pointer-up then leaves it sounding so the same
pointer can edit cutoff. Turning Hold off releases it. Otherwise pointer-up
anywhere releases. Capture loss, panel hide, mode changes (including detach), close and unmount must
also terminate the gesture, including latched notes. Observe panel lifecycle
independently of pointer capture. A changed selection waits for release before
switching. Show the sounding target separately. An incompatible edit cancels
the gesture. The next press rebuilds the plan. Switching plans can cut the tail. Normal release
keeps rendering the same plan.

Reserve both command and outcome capacity for on and off before accepting a
press. Use at least four live receipt cells, one guaranteed release hold,
and verify event shares for both edges. A release arriving before the first
render stays ordered after its onset. Drain and reconcile both outcomes
even for refused starts. Surface refusal, unsupported input and exhausted
tail voices. An unmatched or undeliverable release forces mute and retirement.
Keep an independent atomic stop path for project replacement, device loss,
worker failure and user Panic even when all queues are full. Invalidate the
generation before retiring. Normal key release uses a queued note-off and renders through its outcome.
For immediate cancellation the sole render owner stops rendering, interrupts
the stream and verifies each unresolved edge has a cancellation receipt.
D1.2 has no ordered transport end or device callbacks.

## D1.3 — Change cutoff without restarting a voice

The [cutoff lane](../../crates/studio/src/app/playback/live_edit.rs) runs between the UI and the
render worker. It keeps one pending value per authored filter and
one notification for the latest confirmed revision per gesture. The worker
checks all submitted versions after each 240-frame render. A stopped press
cannot acknowledge its replacement. Core rejects a plan whose addressable
parameters plus transport exceed the session share. For an admitted plan,
insufficient memory for the optional control lane disables live edits and
reports the limitation while notes remain playable.
Run `cargo test --locked -p pertylizer-studio -- audition` for the dial,
MCP operation, undo, redo, release, revision gap and stale receipt tests.

Classify consecutive committed snapshots at [Document::update](../../crates/studio/src/document.rs),
including undo and MCP. Only an otherwise identical snapshot with a registered
cutoff change takes the live path. Resolve authored node and FILTER_CUTOFF
to a plan-local slot before any rendering or input. Prepare only eligible
quantum-rate slots within the memory budget and strictly below the session
share. Report unavailable live controls. Rebuild on other edits or gaps.

Validate finite positive cutoff against the native field domain and below
Nyquist before publishing Hz. Coalesce versions per generation and slot,
independent of note capacity. A newer applied version supersedes older pending
edits. Report cancellations and never acknowledge across plan generations.
Test a drag flooding updates during release and a stale update after rebuild.

## D1.4 — Connect a device after the headless checks

For an orderly transport end use a future quantum boundary and
ReleaseCause::Stop or Panic. After rendering stops and callbacks have
joined, interrupt unresolved operations and account for cancellations.

The user approved the workspace cpal and ringbuf dependencies for Studio.
The [device owner](../../crates/studio/src/app/playback/device.rs) supports Linux ALSA, including
PipeWire through ALSA. CPAL 0.18.2 joins its worker in the ALSA stream
destructor. Callback tokens must also be gone before the next open. Recheck
the join on backend or dependency changes. A shared reservation serializes
project handover. The render owner opens on demand and drops the device after
the tail. During initial negotiation it tries distinct fixed and default
periods at supported rates until a configuration works. Each rejected stream
must close safely before trying the next. Compatible retriggers retain the
stream. A queued retrigger shares
the first device error even when it arrives during shutdown. The next fresh
press can retry once the error is reported. Changing Audio cancels an active
gesture and leaves an idle Hold armed. Release reports whether the renderer
produced a signal, even before the device has finished preloading. Hardware
buffers already submitted can play out.

The callback reads one tagged stereo frame per output frame. Preview gain
is 0.125 and samples are limited to the device range. The worker preloads
three periods or 720 frames, whichever is larger, then checks queue occupancy
at 1 ms intervals. It refuses periods above 2048 frames and faults after
500 ms without consumption at the high water mark. This timeout bounds the
queue wait. ALSA shutdown joins the backend thread on the worker, so a stuck
driver can delay completion and keep the device reserved. CPAL error values may own
strings. The callback defers their destruction through a separate 256-entry
queue. On exceptional overflow it retains excess errors and quarantines the
stream backing, disabling further opens for this process.

Run `cargo test --locked -p pertylizer-studio -- silent_device_smoke --ignored --nocapture`
for silent repeated playback, simulated device fault and worker unwind checks.
The intentional caught panic exercises the worker exit guard. Route to an
isolated test sink before running `routed_keyboard_output` with the same flags.
It plays A4, drags the cutoff down, cancels back to 8 kHz, commits 800 Hz, releases,
retriggers, stops with Panic and then switches Audio off. Check the monitored
signal for sustained 440 Hz, a weaker fifth harmonic and silence after each stop.
These checks do not establish physical speaker latency or hot-unplug behavior.

### Device acceptance criteria

Reuse no V1 application code. Negotiate stereo f32 and a supported
sample rate before preparing the matching host profile. Refuse unsupported
devices visibly. Rebuild on profile changes.

A dedicated worker owns the live stream. Preallocate bounded, generation-tagged
stereo frames and retain queue backing and shared state on a cold owner.
Pace the worker by timed command waits with a bounded command drain. Size
render-ahead against the negotiated callback period and measure latency and
underruns under load. The callback never wakes the worker. It consumes at
most one frame per requested stereo frame, outputs silence on missing, stale
or invalid data and rechecks mute and generation before handing back output.
Count starvation only while streaming. Idle, rebuilding and muted states
output silence. Already submitted hardware buffers cannot be recalled.

Both callbacks must avoid allocation, deallocation, blocking, logging,
system calls and panics. The error callback queues the error, flags failure
and mutes output. A worker exit guard flags failure and mutes output on
unexpected exit. Cold shutdown mutes,
stops publication, drops the device stream and proves backend completion and
callback exit before reclaiming shared owners or starting another generation.
If completion is uncertain, retain ownership and refuse restart. Verify the
backend fence, variable callback sizes, starvation, queued old audio, worker
failure, device removal, full queues, rapid project replacement and repeated
start/stop before enabling output. Never restart a failed playback automatically.

## D1.5 — Hear cutoff during a drag

The parameter host delivers accepted previews and terminal events to Studio.
A preview changes the current voice or its tail without writing to the project.
The render worker coalesces values per filter and confirms the last publication
after rendering. Each publication has a sequence number within the key press,
so an old receipt cannot confirm a later return to the same value.
Each preview rechecks the field when the project revision changes.
Unrelated changes can coexist with the drag until submission. The proposal
checks the revision it was submitted against before writing.
Release submits once. Escape, capture loss or rejection restores the current
document value unless a newer edit already superseded the gesture. A plan with
outstanding temporary values cannot be reused for a different key press.

Run the Studio tests filtered by `cutoff_drag` and `repeated_cutoff_values`.
A preview that writes to the project, a stale restore after another write,
an early confirmation of a repeated value, or more than one undo step
for a committed drag fails the check. In the isolated output test above, listen
for the sweep before release and the return to the original tone on Escape.

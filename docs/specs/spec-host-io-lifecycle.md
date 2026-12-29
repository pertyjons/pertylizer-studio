# SPEC: Host I/O Lifecycle

| Field | Value |
|---|---|
| Status | Current |
| Phase | 9 |
| Created | 2026-09-11 |
| Last reviewed | 2026-12-29 |
| Based on | ADR-0036, ADR-0024, ADR-0021, ADR-0032, ADR-0038, ADR-0054, ADR-0061, ADR-0062, ADR-0063, ADR-0064, ADR-0089, ADR-0090, ADR-0091 |
| Invariant prefix | IO |
| Supersedes | — |
| Superseded by | — |

Only a `Current` specification constrains implementation; see [README.md](README.md).
Each section below has one level: `production` when Studio uses it by default,
`simulated, test only` when only tests use it, or `behind mixed-transfer-rehearsal,
off by default` when a Cargo feature that no default build enables selects it.
The former application's playback routes and its Linux output harness are not in this repository.
Their contract is `pertylizer@3363410e:plans/v2/specs/spec-host-io-lifecycle.md`.

## Scope

The host coordinator owns device discovery, configuration, connection generations,
callback lifetime, bounded input buffering and recovery outside Sound Core.

## Non-goals

Hardware clock mapping, compensation and drift laws remain ADR-0022's gated
work. Plan crossfades and live-note migration remain ADR-0009, ADR-0010 and
ADR-0050's live obligations. This contract permits the initial adapter to
reconfigure while transport is stopped; it does not grant those later behaviors.

## Terminology

A connection generation identifies one connection attempt, independently of a
renderer stream epoch. A request records endpoint selection (including explicit
system-default selection), desired rate/layout/buffer preference and permitted
fallback choices. Negotiated configuration records the actual choice and any
permitted substitutions. Observations report actual callback shapes, timing
provenance, latency estimates, discontinuities and counters; observations are
not guaranteed capabilities.

## Accepted decisions

| ADR | Decision it fixes here |
|---|---|
| [ADR-0036](../decisions/ADR-0036-audio-device-and-input-lifecycle.md) | Host ownership, generations, preparation, interruption and explicit recovery |
| [ADR-0024](../decisions/ADR-0024-recording-take-and-commit-semantics.md) | Retained capture and finalization at interruption |
| [ADR-0021](../decisions/ADR-0021-host-profile-and-admission-policy.md) | Queried capabilities versus chosen budgets |
| [ADR-0032](../decisions/ADR-0032-sample-time-and-event-timestamps.md) | Epoch configuration and time scope |
| [ADR-0038](../decisions/ADR-0038-engine-egress-queue-classification.md) | Custodial results versus lossy observation |
| [ADR-0054](../decisions/ADR-0054-staged-producer-capacity-calibration.md) | Producer capacity stays provisional until reselection |
| [ADR-0061](../decisions/ADR-0061-ordered-compiled-session-ownership.md) | Ordered compiled transport and retained command ownership |
| [ADR-0062](../decisions/ADR-0062-coupled-transport-and-note-capture.md) | Total source ordering and coupled capture outcomes |
| [ADR-0079](../decisions/ADR-0079-mixed-host-raw-capture-interruption.md) | Raw-only late interruption and terminal priority in the combined host |
| [ADR-0081](../decisions/ADR-0081-combined-host-software-boundary.md) | Common input route, strict publication and explicit stopped/running reset behind a default-off feature |

## Invariants

The following requirements are normative.

Level: production where [Studio output](#studio-output) states a rule;
the complete state machine, capture interruption and input clocks are simulated, test only.

### IO-INV-001 — Ownership and state transitions

The host coordinator runs outside the audio callback. Each connection attempt
has its own observable state: `Stopped`, `Preparing`, `Ready`, `Running`,
`Quiescing` or `Unavailable`, and a typed, non-reused generation independent of
endpoint display name, enumeration position and the renderer's `StreamEpoch`.
The coordinator separately reports the selected request, active generation and
any candidate generation; a candidate's `Preparing` state does not overwrite
an existing connection's state. At most one candidate per requested endpoint is
prepared at a time. Exhaustion refuses another attempt rather than reusing a
generation.

An open/negotiation failure takes the candidate to `Unavailable`; a device loss
takes an active connection through `Quiescing` to `Unavailable`. A voluntary
shutdown ends in `Stopped`. A retry creates a fresh generation in `Preparing`.
Old generations remain owned until their callbacks and capture fences are
quiescent; `Unavailable` is not permission to free live callback state.

A lost or canceled candidate cannot activate. Before it owns callback resources,
loss ends in `Unavailable` and cancellation in `Stopped`; a late preparation
completion is refused. Once resources exist, either event enters `Quiescing`
and waits for the same backend/capture fences before reclamation. Candidate loss
does not invalidate an otherwise valid active connection. Candidate callbacks
produce silence and cannot enter the active generation's epoch.

The normal transition is `Stopped -> Preparing -> Ready -> Running`. Preparation
negotiates the configuration, obtains the capability inputs required by
`HostProfile`, admits the plan and allocates callback/input/capture resources.
`Ready` means these are owned and usable, not that a compile was merely queued.
If calibration needs running callbacks, the candidate stream supplies silence
and cannot deliver live ingress or monitoring until its mapping is ready.

Activation publishes the prepared state and its generation coherently. A
callback uses that immutable state for its entire invocation. Commands,
callback errors and completion acknowledgements from a retired generation
cannot act on its replacement. Opening an input connection inside an existing
render epoch still needs its own clock bridge and generation check.

### IO-INV-002 — Stop, reconfiguration and reclamation

A user transport stop follows session ordering and may leave the device running
silence; it does not create an epoch. Device shutdown instead enters
`Quiescing`: close new admissions, publish the stop boundary, retire callback
access, then reclaim streams and resources off-thread. Unsupported hardware
pause uses off-thread stream shutdown, not repeated calls inside the callback.
No final drop of a plan, asset, buffer or stream occurs on a real-time thread.

Rate, layout or prepared-capacity changes require a new renderer epoch and new
preparation under ADR-0032. An observed callback-size change within the admitted
maximum uses the existing epoch and partition-independent renderer. Studio's output
is stricter: it faults on any size other than its negotiated period. An actual
oversized callback takes the existing terminal fault: silence the complete
callback, invalidate both carries, publish `needs_reprepare`, and render no
later quantum in that epoch. Do not split or truncate it as a recovery shortcut.

Preparation failure leaves the project and last valid plan owned. The old
configuration may keep sounding only while its device and epoch remain valid;
retaining a plan is not a promise that a disconnected device can play it.
Restoring an old rate/layout after retiring its stream is another preparation,
not reuse of the old epoch. Initial reconfiguration occurs while transport is
stopped; seamless changes require the separately accepted live-swap contract.

A device-initiated rate, layout or callback-bound change while prepared reports
`DeviceReconfigured`, quiesces like a loss without needing another callback,
publishes `needs_reprepare`, and interrupts active capture as device
re-preparation. The old plan never renders under the new configuration.
Recovery is an explicit preparation against it, which the request's explicit
fallback set must permit; otherwise that candidate fails visibly and the last
valid plan remains owned.

### IO-INV-003 — Unknown capabilities and fallback

A missing buffer bound is reported as unknown. Neither CPAL's buffer estimate
nor the largest callback observed so far becomes a queried maximum. The initial
adapter refuses activation if it cannot establish the capability required by
HOST-INV-003. An adapter-specific way to establish that bound must be justified
against its backend contract before use. Supporting devices without such a
bound requires an explicit successor to the affected host-profile contract;
this contract does not relabel a chosen ceiling as hardware capability.

Rate/layout substitutions must belong to the request's explicit fallback set.
The result reports the actual choice before activation. Ambiguous endpoint
identity refuses selection; equal names are not proof of the same device.

### IO-INV-004 — Device loss and recovery defaults

Unexpected input or output loss stops transport, finalizes any active recording
as interrupted under ADR-0024, and disables monitoring. Keep the selected device
request and expose which connection failed. After detecting loss, callbacks
that still run produce silence; do not replay stale input or advance musical
playback to catch up with elapsed wall time.

The coordinator may retry the same unambiguous endpoint using one in-flight
attempt, bounded retry frequency and cancellation by a newer user request.
Successful reconnection returns to `Ready`: playback, recording and monitoring
do not resume automatically. A different device is used only under an explicit
fallback preference or a new selection. Enumeration and retry work stays
off-thread. This default also applies when only the input device disappears.

Loss may arrive without another callback. Finalization therefore cannot depend
on a future audio invocation: the coordinator waits for callback quiescence,
then hands retained recording storage to its owner. The last valid capture
boundary, discontinuity and interruption reason travel with the result. It must
not timestamp finalization by the much later GUI notification time.

### IO-INV-005 — Input clocks, monitoring and capture

The input adapter owns a bounded preallocated buffer and any prepared sample-rate
conversion/drift correction. Input and output are independent clock domains,
even if they currently report equal rates. ADR-0022 owns mapping, correction
law, uncertainty and input/output/round-trip latency; this decision fixes their
owner, not numeric latency values or a resampling algorithm.

Monitoring and recording have separate loss policies. Monitoring may discard a
documented portion of stale input to restore its admitted latency window; the
affected range and counters are observable. It must not make a hidden backlog
grow. Recording cannot inherit that eviction: once capture accepts data, retain
it on ADR-0024's custodial path. Capture exhaustion or an input discontinuity
ends an interrupted/partial take rather than reporting complete audio with an
unmarked hole. Worker or GUI backpressure never blocks an input callback.

### IO-INV-006 — Diagnostics and qualification

Expose requested and negotiated configuration, connection generation, lifecycle
state, active epoch/plan acknowledgement, failure cause, retry status, actual
callback size, input loss/backlog and timing provenance. Callback-side reporting
uses preallocated state/counters; formatting, logging and subscriber delivery
are off-thread. Lifecycle faults remain observable if telemetry is saturated.

## Types and ownership

Use validated domain newtypes for connection generation, endpoint identity,
rate, frame counts and timing quantities; connection state is a closed enum.
The coordinator owns requests, negotiated resources, active and candidate
connections. The session owns the active epoch. Callback code borrows the
published immutable prepared state. A plan owns no device handle or callback.
Requested configuration belongs to host/application settings, not project data.

## Lifecycle and timing

IO-INV-001 through IO-INV-004 define preparation, activation, quiescence and
recovery. Input and output bridges are per connection; equal reported sample
rates do not establish a common clock. The mapping law belongs to ADR-0022.

## Failure and diagnostics

IO-INV-002 through IO-INV-006 define terminal callback faults, unknown-capability
refusal, interruption and persistent diagnostics. Retained capture follows the
[recording contract](spec-recording-takes-and-commit.md), including source fences
and quality state. A worker/GUI notification cannot be the only payload owner.

## Real-time and resource constraints

All discovery, opening, retry, allocation and reclamation run off-thread.
Callbacks must not allocate, block, log or perform final destruction. Input
buffers and report channels are preallocated and admitted before activation.
[HOST-INV-003 and HOST-INV-020](spec-host-profile-and-render-limits.md#invariants)
retain their capability and recording-retention guarantees.

## Conformance tests

A row names the tests that pin the rule. Studio tests are in
`crates/studio/src/app/playback/`. `streaming_arrangement_*` is in `crates/render`. The others are engine tests.

| Rule | Tests and gaps |
|---|---|
| IO-INV-001 | Simulator: `readiness_means_owned_configuration_and_activation_requires_explicit_start`, `stale_callbacks_errors_commands_and_completion_cannot_change_the_replacement`, `candidate_loss_invalidates_readiness_and_fences_resources_without_changing_the_active_plan`, `generation_exhaustion_never_wraps_or_reuses`. Studio: `retries_rejected_periods_with_fresh_queues_until_a_supported_rate_opens`. Gap: no test publishes a plan and runs a callback concurrently under the simulated coordinator. |
| IO-INV-002 | Simulator: `changing_rate_layout_or_capacity_prepares_a_fresh_epoch`, `callback_partitions_preserve_audio_and_oversize_is_terminal_in_every_build_mode`, `device_reconfiguration_quiesces_visibly_and_recovers_through_reprepare`. Studio: `an_invalid_callback_is_terminal_and_consumes_nothing`, `quarantine_blocks_reopen_after_overflow_or_unconfirmed_exit`. |
| IO-INV-003 | Simulator: `an_enumerated_primary_failure_does_not_silently_try_a_fallback`, `unknown_bound_refuses_even_with_an_estimate_or_requested_ceiling`, `endpoint_identity_and_explicit_fallback_are_observable`. Studio: `explicit_output_never_falls_back`, `refuses_unsupported_devices_and_prefers_48k`, `alsa_period_and_retirement_evidence_matches_locked_dependencies`. |
| IO-INV-004 | Simulator: `loss_needs_no_final_callback_and_reconnection_never_starts_playback`, `loss_uses_minimum_capture_frontier_with_or_without_a_final_callback`, `reconnection_cannot_replace_retained_results_or_resume_capture`. Gap: no Studio test covers a take that a device failure ends. Automatic retry is not built. |
| IO-INV-005 | Synthetic input: `monitoring_overflow_never_changes_original_pcm_or_timing`, `slow_input_clock_with_stalled_worker_keeps_monitoring_in_window_and_capture_exact`, `drift_beyond_the_correction_bound_faults_visibly_without_hidden_backlog`. Gap: no device input exists. |
| IO-INV-006 | Studio: `queued_retrigger_retains_the_first_backend_error_after_retirement`. Gap: Studio reports no input backlog or timing provenance. |

The engine sections are pinned by these tests:

| Section | Tests |
|---|---|
| Ordered compiled transport | `play_stop_and_resume_follow_engine_boundaries_under_every_partition`, `same_time_stop_cancels_play_before_offer_and_releases_it_on_collection`, `first_adoption_idle_cancellation_and_resume_neither_allocate_nor_reclaim` |
| Ordered note capture | `audio_raw_take_and_receipts_are_partition_invariant_without_callback_allocations`, `absent_start_fence_refuses_coupled_play_without_faulting_output`, `source_queue_and_receipt_saturation_cannot_spend_the_stop_slot` |
| Ordered serial loop recording | `ordered_loop_audio_raw_passes_carry_and_receipts_match_callback_partitions`, `stop_at_exact_loop_boundary_prevents_wrap_and_empty_final_pass`, `command_and_source_budgets_admit_exactly_the_charged_storage` |
| Finite loop recording transfer | `real_queues_and_three_threads_match_serial_audio_raw_passes_carry_and_outcomes`, `fence_racing_stop_has_retained_refusal_and_explicit_retry_without_extending_take`, `repeated_split_of_reunited_untouched_session_never_reuses_transfer_identity` |
| Split compiled session | `delayed_collection_preserves_stop_and_resume_under_every_partition`, `actual_threads_prepare_and_render_with_disjoint_mutable_owners`, `loss_without_a_final_callback_cancels_transit_and_runtime_ownership` |
| Stopped readmission | `installation_preserves_actual_clock_epoch_position_and_has_no_second_priming_quantum`, `credits_cover_unpublished_candidates_and_survive_multiple_uncollected_installations` |
| Running compiled reset | `prepared_start_cuts_crossing_notes_and_plays_later_onsets`, `running_fade_has_the_same_endpoint_and_receipt_under_every_partition`, `interrupted_fade_silences_the_outer_block_and_promotes_only_a_closed_origin`, `a_carried_lfo_sounds_as_if_nothing_was_edited`, `streaming_arrangement_applies_live_parameters_and_running_replacement_with_last_valid_plan` |
| Session observation | `actual_session_taps_are_passive_across_partitions_transport_and_subscriber_stalls`, `reset_and_continuation_observers_follow_actual_successor_quanta_without_changing_sound` |
| Voice continuation | `held_voice_recompile_matches_a_single_plans_sample_exact_trim_change`, `stale_witness_is_invalidated_and_the_next_edit_uses_reset`, `authoritative_minter_bindings_are_checked_before_publication` |
| Global structural continuation | `a_global_structural_stage_preserves_actual_held_voices_and_later_releases`, `unsupported_shape_precedes_limits_and_shifted_strip_rows_obey_them` |
| Voice storage relocation | `relocated_voice_history_parameters_bends_and_releases_match_unedited_audio`, `changed_voice_meaning_refuses_before_the_structural_resource_limit` |
| Compatible readmission | `stopped_native_state_and_delay_history_survive_reordered_plans_at_four_rates_and_partitions`, `duplicate_source_or_destination_refuses_before_any_history_owner_moves`, `migration_budget_failure_spends_no_replacement_credit` |
| Simulated input clock | `rational_clock_oracle_checks_hand_authored_frames_and_uncertainty`, `independent_clocks_arrival_order_and_callback_partitions_match` |
| Threaded input capture | `producers_merger_and_audio_match_serial_with_full_queues_and_stalled_receipt_worker`, `independent_halt_stops_audio_with_worker_stalled_and_full_completion_queue` |
| Mixed transfer | `fault_free_transfer_is_callback_partition_invariant_and_joins_with_complete_custody`, `joined_teardown_reports_a_live_note_until_its_future_key_up_is_published` |
| Two-source bridge | `two_real_source_rings_feed_raw_and_the_bridge_into_settled_reports`, `concurrent_saved_host_matches_serial_sound_and_custody_with_blocked_retirement`, `raw_completion_backpressure_clears_without_a_final_callback`, `autonomous_saved_prefix_matches_serial_in_three_partitions_at_four_rates_and_both_layouts` |
| Combined software host | `independent_cadence_matches_serial_at_four_rates_both_layouts_with_reset_and_backpressure`, `a_foreign_raw_policy_cannot_authorize_a_raw_only_halt_in_another_host`, `software_connections_are_distinct_and_reopening_never_reuses_them` |
| Native mixed continuation | `mixed_fixed_continuation_keeps_handles_warm_history_and_future_ingress_at_four_rates`, `structural_continuation_keeps_held_and_future_live_notes_across_reindexing_at_four_rates`, `two_source_continuation_preserves_sustain_source_frontiers_and_running_loop` |
| Authored note reindexing | `actual_global_gate_edits_reindex_held_native_voices_and_future_program_at_four_rates`, `invalid_authored_note_maps_refuse_atomically_before_sounding_state_or_authority_moves` |
| Software mixed MIDI CC | `interleaved_channels_keep_the_omni_cell_in_arrival_order`, `the_smallest_owner_serves_a_change_before_a_key_up_or_refuses_at_arm`, `a_plan_holding_a_live_controller_cell_never_continues` |
| Real mixed load producers | `identical_producer_continuation_preserves_phase_and_initialized_value`, `stop_and_seek_leave_absolute_producer_phase_unchanged`, `six_real_producers_share_a_quantum_and_measure_actual_combined_occupancy` |

## Studio output

Level: production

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

The [simulated output host](#simulated-output-host) is not part of this path. Studio opens
no audio input and no MIDI input, so it has no device input clock and no input monitoring.
Keys from the user interface go through `LiveInputStream`.

Preview keys and loop recording use provisional producer shares. The reselection in
[ADR-0054](../decisions/ADR-0054-staged-producer-capacity-calibration.md) has not been
made, and [ADR-0022](../decisions/ADR-0022-hardware-time-mapping.md) timing is not
qualified. Studio claims neither capacity nor physical timing. Whether live
notes may ship before the reselection is an open decision of the owner.

A take that a playback or device failure ends keeps every accepted note but is labelled
`Complete`, with the reason shown. IO-INV-004 requires `Interrupted`. See the open
decision under [TAKE-INV-005](spec-recording-takes-and-commit.md#take-inv-005--overdub-replace-and-concurrent-project-edits).

## Simulated output host

Level: simulated, test only

`perty_engine::host::SimulatedHost` runs IO-INV-001 to 004 and 006 with the real
compiler and renderer and with declared capabilities. It opens no hardware. Exclusive Rust
borrows serialize its callbacks, and an explicit acknowledgement models delayed
quiescence. It proves the coordinator's response to a fence, not a backend's fence.
Its start/stop latch freezes rendering while silent; it is not the ordered session
transport. Every retry is an explicit request.
In this simulator, fallback lookup advances past missing endpoints only; an
enumerated endpoint's open/configuration failure is surfaced. A newer request
must wait for shutdown and quiescence of a prepared candidate before replacing it.

`SimulatedHost::prepare_note_capture` attaches one `SimulatedNoteRecorder` to the active Ready output's
generation and epoch. Its complete
descriptor and arrays use the recording byte admission. A borrowed
`NoteCaptureControl` admits exact-input publication and explicit capture boundaries
only while that output remains Ready or Running; it cannot replace the recorder.
Arm rejects a context from another epoch, sample rate or prepared stream anchor
before consuming a result slot.
The simulator's transport stop refuses an active take until the caller explicitly
finalizes it. This is not the ordered runtime-session transport consumer.

Output loss, voluntary shutdown and simulated note-source loss close that view.
Terminal render faults close it in the callback; the coordinator subsequently
finalizes capture. The selected end freezes at the minimum previously acknowledged
frontier among the take's sources, bounded by its selected end. An unfenced source
establishes no prefix; count-in loss can select an empty interval at epoch origin.
Accepted raw records beyond that end remain readable outside selection. Neither a
later GUI timestamp nor the renderer's quantum-ahead clock supplies the boundary.
One source reaching the requested end requests a stop; it does not seal the take
while another source's publication frontier still lags. Loss in that waiting state
still interrupts at the minimum known frontier. A take already sealed before loss
keeps its sealed outcome and interval. Different publication frontiers consumed
before loss can therefore produce different selected intervals; a shutdown
acknowledgement cannot stand in for the missing publication fence.
Each bound source acknowledges shutdown separately, without advancing its frontier.
Finalization and output-resource retirement wait for their applicable source
fences; output retirement additionally requires an explicit backend acknowledgement.
A backend acknowledgement attempted too early refuses and must be retried after
source quiescence. No acknowledgement is inferred from a silent callback.

Capture results remain owned after output retirement and replacement. A new output
returns Ready without resuming capture. Preparing another recorder refuses until
the owner has acknowledged current result quality, discarded every retained result
and explicitly released the quiescent storage after backend retirement. Loss of an
unselected but bound note source also stops the output and names that source in
persistent diagnostics. Candidate loss does not affect the active recorder.

Host interruption keeps each queued capture command until dispatch returns its
cancellation receipt, also after output retirement or replacement. Pending receipts
block release of the recording storage. Capture commands do not operate the output's
transport latch; the [ordered compiled owner](#ordered-compiled-transport) does.

## Ordered compiled transport

Level: simulated, test only

[ADR-0061](../decisions/ADR-0061-ordered-compiled-session-ownership.md) defines the
optional ordered transport mode in `SimulatedHost`. Enable it on a fresh Ready
renderer; device `start` begins callbacks, while session Play/Stop independently
control musical playback. The legacy transport stop refuses this mode. The
[ordered capture extension](#ordered-note-capture) attaches note capture through
the same owner; direct capture control remains unavailable in that mode.

A stopped session holds its playhead while silent quanta advance the renderer's
sole engine clock. Play prepares a new activation from that position, cuts crossing
notes and applies normal parameter catch-up. Commands name aligned engine times in
nondecreasing submission order. Whole-callback shape and maximum length validation
precedes every command. Carry delivery applies no commands; each new quantum
handles its boundary before the scheduler is called. Already rendered carry retains
its normal one-quantum latency across Stop.

`SessionLimits` admits the command descriptor array, runtime descriptor and retained
scalar outcomes against an explicit byte budget. Scheduler, arbiter and activation
payloads retain their existing preparation admission. One outstanding Play retains
its activation until off-thread receipt collection, and cannot consume the final
command slot. Already accepted Stop effects do not depend on receipt consumption.
Same-time commands plus Play's complete catch-up cost must fit the session share;
this is conservative even for a subsequently cancelled Play. Command identities
combine the connection generation with a checked serial; refusal consumes neither.

A same-time Stop cancels a Play only while it remains pre-offer. Accepted scheduler
offers are irrevocable. Their retired resources stay in the original command slot
until off-thread promotion or withdrawal. Loss cancels unapplied commands, preserves
applied outcomes and blocks resource retirement until all receipts are collected.
Callback faults silence the complete output and close admission through Quiescing.
If the final playhead cannot be represented, closure reports the fault once and
marks playback Unavailable; retained outcomes remain collectable on the next call.

## Ordered note capture

Level: simulated, test only

[ADR-0062](../decisions/ADR-0062-coupled-transport-and-note-capture.md) extends the
compiled transport owner. `prepare_ordered_capture` attaches the retained recorder
and a fixed source queue while Ready. Its descriptors and action/outcome slots use
`SessionSourceLimits`; recorder arrays and tempo contexts retain their recording
byte admission. Preparation and arm are off-thread. No direct start, stop, publish
or fence method escapes through `SessionCaptureControl`.

A recording Play requires an armed context matching its stopped position, exact
requested start, rate and epoch. Its immutable ticket and each Stop's captured ticket
travel with the command. Rearm waits for every command/source receipt to be collected.
Stop snapshots only the recorder's currently active ticket; a sealed or discarded
take cannot attach itself to later ordinary commands. Already queued Stops keep
their original tickets. Ordinary Play does not start recording; `offer_session_recording_play` explicitly
couples both operations. Stop ends the associated armed or recording take.

Source actions use nondecreasing publication/frontier times. All equal-time fences
must be offered before equal-time publications; a later fence refuses without
spending identity. Dispatch preserves publication order and original capture stamps.
The serial owner supplies each explicit fence's actually consumed source sequence.
No source frontier is synthesized. This is an exclusive-borrow prefix proof, not a
physical backend acknowledgement.

A same-time Play followed by Stop cancels before fences or capture start. Stop runs
before equal-time fences. A surviving recording Play then drains the complete fence
prefix, checks activation admission and starts capture before its infallible offer.
A missing start fence yields a capture-refusal outcome and leaves Play unoffered;
there is no delayed start. The pending take remains owned for an explicit end.
Remaining source actions before the quantum end follow the command group.

Every command carries an optional, separate `SessionCaptureOutcome`. Routine capture
refusals never propagate as output faults. Stop changes audible state even when its
capture result refuses or source fences delay sealing. Only an invariant failure
between successful activation preflight and offer enters the terminal session-fault
channel. Every source action likewise retains Published, Fenced, Refused or Cancelled
until collection. Loss preserves both receipt lanes; output retirement and capture
result disposal cannot bypass still-held outcomes.

## Ordered serial loop recording

Level: simulated, test only

[ADR-0067](../decisions/ADR-0067-ordered-serial-loop-recording.md) adds the finite
`LoopRecordingSession` under the session API. It consumes an armed, unstarted, fresh
`LoopCaptureSession` at engine clock zero with intact priming carry, retaining
exclusive ownership of the renderer, journal, recorder
and both receipt lanes. Its generation uses the simulator's checked common issuer.
Standalone loop constructors and the ordinary linear session retain their contracts.
Every preparation refusal returns the original capture owner, including any existing
take; attempting to convert an active or already rendered fixture cannot discard it.

One recording Play is admitted at the immutable reserved capture start. The
initial-time constructor retains its original behavior; the
[reusable host](../decisions/ADR-0071-reusable-simulated-live-host.md) adds explicit
future-start preparation and checks source-clock reachability. Stops are ordered,
quantum-aligned commands using the existing session identities and outcomes. A new Play,
rearm or plan replacement cannot reuse this finite owner's stopped state. Play reserves
one command slot for Stop; collection is required before occupied receipt slots are reused.
Each same-time command group fits the loop's Session share. A successful Play uses the
already admitted initial restore; cancelled/refused Play and Stops are charged as bounded
operations in a stopped quantum without compiled-loop publication.

Stop precedes an equal-time loop wrap and freezes the actual loop-source position.
It selects silence for subsequent quanta without advancing DSP state. Existing output
carry keeps its original delivery order and priming latency. Dormant note identities stay
exclusively owned until off-thread destruction; no resume or plan swap can redeem them.
Equal-time Play followed by Stop cancels Play; Play after an earlier Stop also cancels.
A surviving Play drains the same-time source-fence prefix before starting capture.
A missing start fence yields a retained capture refusal and no delayed playback start.
Stop changes playback even when the source has stalled or capture refuses its request.

Only a successful whole callback commits its journal boundaries and Stop endpoint.
Stop closes observation with `Finished` at the pre-wrap snapshot; an earlier terminal
remains immutable. A terminal callback failure silences the complete output and closes
observation at the previous successful frontier. Applied receipts describe executed
controls, not delivered audio. The take's minimum endpoint and strongest outcome still
bound capture selection, including raw input accepted during a subsequently failed call.

The existing serial source FIFO preserves stamps and identified outcomes. After Stop,
delayed source actions may still be offered in FIFO order; `drain_stopped_sources` consumes
the finite admitted source FIFO, including explicit source frontiers beyond the last
audio clock. This advances neither engine time nor the selected audio endpoint and
manufactures no source frontier. Off-thread finalization waits for
all participating fences and writes pass/carry metadata before sealing.

Device/source loss closes command and source admission, cancels pending actions and
freezes selection at the minimum acknowledged audio/source endpoints. Each source must
acknowledge quiescence before interrupted finalization. Neither retirement acknowledgement
nor finalization needs another audio callback. Results and both receipt lanes remain
readable, and result discard refuses outstanding command or source outcomes.

The command budget charges its fixed slots and additional wrapper inline storage.
Source queue storage, recording storage, journal heap and the loop renderer retain their
own existing byte ceilings. Hot operations allocate and deallocate nothing.

After normal sealing, `close_completed` closes publication and cancels pending actions;
source quiescence and explicit quality acknowledgement then permit result discard.

## Finite loop recording transfer

Level: simulated, test only

[ADR-0068](../decisions/ADR-0068-finite-loop-recording-transfer.md) adds the finite
`loop_transfer` consumer. A fresh empty-lane `LoopRecordingSession` splits into
`LoopRecordingControl` and `LoopRecordingAudio`. Audio exclusively retains the existing
renderer, journal, raw recorder and serial lanes. Control owns a separate fixed credit ledger.
The callback uses the serial whole-callback algorithm and bounded admission/receipt moves.

Each opaque owning packet has a checked `LoopTransferId`, distinct from the eventual serial
command/source identity. Each split issues a fresh transfer generation, including a repeated split
of an untouched reunited session. C command credits and S source credits cover every unresolved location,
including caller-held packets, concrete queues, audio cells and unread completions. Play reserves
one command credit for Stop; source traffic cannot consume it. Cancellation returns an unpublished
packet's ID. Only control cancellation or collection returns a credit. Protocol refusals return
the packet, while semantic delivery refusals retain an identified completion. No late boundary moves.
Acknowledged snapshots cannot rewind when completions are collected out of order.

One off-thread merger publishes ordered source actions. The concrete host captures one ingress FIFO
prefix before each callback and admits only that prefix. A fence arriving behind acknowledged audio
before Stop is refused; after Stop, explicit delayed source progress follows the serial recorder's
rules. The caller must collect that refusal and explicitly re-offer the needed fence after Stop,
or interrupt if the source cannot provide it. An unresolved fence keeps finalization unavailable.
Neither an ingress cut nor joining audio supplies a source acknowledgement.

After normal Stop, callback access joins before worker custody. Closing control publication leaves
serial source admission open for already queued or delayed fences. The joined owner may admit and
drain those packets without rendering, then return their completions. `reunite` requires matching
origins, an empty control credit ledger and empty runtime receipt cells, returning both intact owners
on refusal. The worker then owns the serial session and may finalize after explicit final fences.
Normal sealing precedes serial `close_completed`, source-quality retirement and explicit discard.
No result/discard API is available on split audio; a completion in a return queue still blocks reunion.

Device loss instead closes serial admission after callback join, freezes acknowledged selection and
cancels pending work. Every queued, unpublished, failed-transfer and runtime outcome must be resolved.
Independent source quiescence is still required before interrupted finalization. No final callback
is needed. Concrete queue backing and both owners must survive callback join; the core handles alone
are not a physical-backend lifetime proof.

Transfer metadata has an explicit byte ceiling in addition to existing session storage.
Concrete host queues require separate bounds. Repeated split and reunion never reuse a
transfer ID.

## Split compiled session

Level: production

[ADR-0064](../decisions/ADR-0064-concurrent-compiled-session-handoff.md) adds
`SessionControl` and `SessionAudio` under `host::session::transfer`. Fresh
preparation checks plan/profile geometry and publication bounds and uses the same
runtime builder as the serial host. Control owns the minter and admitted list;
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
before their requested boundaries preserve the serial host's FIFO, same-time
cancellation and sample behavior. Late delivery yields `DeliveryRefused`, including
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

### Stopped compiled-plan readmission

Level: simulated, test only

The split session's stopped-only replacement follows
[ADR-0064](../decisions/ADR-0064-concurrent-compiled-session-handoff.md#stopped-prepared-plan-readmission).
Five credits bound all prepared candidates and their owning retirements, including
unpublished values. Isolated compiled notes may retire with their old owner as
specified below; their count is explicit and their identities never migrate.
Ordinary transport admission remains frozen until every credit
is resolved off-thread. Installation preserves device epoch and actual clock,
requires empty outgoing carry and no external note obligations, and returns an identified
installed/refused outcome with the owning resources. A host must establish its own transport and
custody proof.

### Running compiled reset

Level: production

[ADR-0082](../decisions/ADR-0082-running-compiled-plan-reset.md) extends ADR-0064
and ADR-0009 with a compiled-only running reset through `PreparedPlanReplacement`.
Studio's arrangement playback uses it for every structural edit while playing. Preparation requires acknowledged Playing, zero ordinary
credits, no other candidate and no external producer declaration. A fresh pair, Q-frame
scratch and admitted timeline exist before a future aligned boundary B is selected.
The preparation event limit bounds cold timeline width, not producer density.
Studio admits 131,072 events as a provisional limit, with no producer reselection.

The successor is bootstrapped off-thread at B and the old anchor's position P through
its own ordinary Play activation. Adoption and collection finish without rendering a
DSP quantum: clock B, carry zero, empty exchange/credits, and catch-up/release charge
owed for the first actual quantum. New generation, epoch, table and issuer counters stay
intact. The payload is private until installation and its initial debt cannot be used
for a second activation. If the new song has ended at P, the successor is instead fresh
Stopped(P), without debt. Position is never clamped to the edited end.

Audio verifies source origin, command watermark, Playing anchor, exact B and empty
carry, plus the successor certificate. Late or changed-state attempts return Refused
without changing old audio. A successful exchange keeps both owners for exactly Q output
frames with old*(1-t)+new*t, t=(frame+1)/Q. The final frame preserves new sample bits.
Old registry and authoritative minter end together only after the fade, off-thread;
no old identity addresses the fresh table. No live/mixed release law changes.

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

Level: production for normal rendering and the running reset; stopped installation is simulated, test only

`SessionAudio::render_observed` forwards normal rendered quanta through the
passive store; idle quanta execute no DSP and generate no tap samples. After a
successful render, foreign stores end, retain queued old frames and their old
plan label, and receive no new samples. [ADR-0084](../decisions/ADR-0084-observation-tap-handoff.md)'s paired observed running entries coordinate
handoff after actual sound admission at B. They observe successor taps before
reset fade gain, once per rendered quantum across partial carry, and end the
store on interruption. Observation preparation or binding refusal ends the old
labelled tail without rejecting sound. Sound refusal leaves the store untouched.
An attached envelope requires observed begin; lost paired stores or bypassed
observed rendering report detachment without claiming the original was ended.

`install_replacement_observed` also hands over observation after successful
stopped reset or compatible migration. Every sound/migration refusal and cold
cancellation leaves the store untouched. Observation refusal ends only the old
labelled tail, independently of sound admission. An attached envelope requires
the observed entry and is returned whole if sent through legacy installation.
Acknowledgement remains immediate; resumed normal observed rendering captures
the first successor quantum without a second priming quantum. Stopped idle
quanta produce no tap samples. Same-plan reset still advances the generation.

Unobserved stopped and running entries omit graph observations: end the
old store before offering, then bind a fresh store after installation. This gap
has no subscribed frame coverage; it is not measured zero or ring eviction. Under this gap policy, after refusal or
cancellation bind a fresh store to the retained old plan. Ended handles remain
ended and their labelled tail may still be drained.

### Experimental native compiled voice continuation

Level: simulated, test only

[ADR-0083](../decisions/ADR-0083-native-compiled-voice-continuation.md) adds
`RunningEditMode::ContinueOrReset` to the owning running replacement lane.
It retains the actual renderer and authoritative minter for an identical native
physical layout and complete ordered compiled program. No application in this repository
selects it; Studio uses the reset, which cuts held notes at the boundary. Only authored non-voice
Trim bases may change, with no smoothing, automation or note-magnitude writes to
those rows. All other prepared state/configuration, authored IDs, execution
scopes/tags, slot assignments, voice policies and tuning must match. Plan-local
mixer, parameter, note and passive tap addresses are checked before normalization.
Script/controller,
feedback, sampler, loop/capture and external-source cases remain outside the proof.
Unsupported programs choose the preceding running reset; binding/resource failures
retain old sound and surface a diagnostic.

Before Play publication, an optional owning witness copies the exact stamped
activation list, bounded by count and actual capacity. Only applied Play collection
makes it active. The proof binds plan, epoch, table, activation sequence and anchor;
stale metadata is retired cold and selects reset. Two cold successor event copies
are relabelled without minting: the renderer's list and the next active witness.
Every occurrence/generation/time/order is retained. The actual minter's live keys
are checked before publication and rebound at collection without resetting issuers,
generations, ledger or free/retired indices. There is no identity-table rebuild.

At exact aligned B with zero carry, unchanged Playing anchor and no ordinary
credits, preflight validates every runtime binding before mutation. A changed
Trim row must be exactly fresh base state or the static base override restored by
ordinary Play, including absence of ramps and dynamic contributions. Installation
sets the complete row to its new base and retains actual voice/DSP state, clock,
anchor and scheduler cursor. Old plan/event/catch-up owners move into the envelope
for off-thread collection. Ordinary render cannot bypass this transition. Installed
requires the first successful nonempty successor render; zero frames remain pending.
Interrupted closes the actual successor binding for teardown without resuming old
audio. Owning return pressure freezes transport and edits until collection.

Callers without an attached identity authority must ensure graph identity continuity
themselves. Two identical whole note programs identify the same performance. Witness
failures are reported without disabling ordinary Play or reset. `ContinuationLimits`
bounds stamped event count, witness capacity and transition capacity separately. Command
credits bound queued witness owners, plus one active witness; a continuation charges
two new event copies, proof and fixed payload. Retired owners remain held until collection.

### Experimental stable-voice global structural continuation

Level: simulated, test only

[ADR-0085](../decisions/ADR-0085-stable-voice-global-structural-continuation.md)
adds native global-path geometry changes to `ContinueOrReset`. Physical voice
steps, including compiler-inserted fade/sum steps, and parameter rows remain
physically exact in this first consumer. ADR-0087 relaxes that restriction for
an unchanged logical voice program. Authored voice identities/scopes, note
addresses and complete magnitude fan-out still match. Matched authored kernel
configurations and parameter bases cannot change. Global additions start
fresh; compatible global states move by stable node/scope under the existing
non-voice migration proof. Global note-driven rows refuse except ADR-0091's
precisely bounded dormant native Global Envelope case below. Positional sends,
modulation,
controllers, scripts, samples, feedback and compensation records refuse this case.
Output latency, device geometry, producer partition and ordered semantic program
stay unchanged. Parameter events resolve through authored node/parameter identity.
Matched global nodes whose role, layout or parameter rows would prevent complete
migration refuse the compatible case. Unsupported shape is checked before the
structural record budget, so it still chooses reset even with a small budget.

Before mutation at B, validate all global/voice state, history and parameter
extents. Move prepared geometry and history owners while keeping the actual
renderer clock, anchor, epoch, live registry, carries and diagnostics. The actual
minter retains its issuers and table at collection. The existing owning first
render/acknowledgement, late refusal and interrupted teardown rules remain.
`maximum_transition_records` bounds both plans' operation/parameter rows plus
the identity partition, separately from event and actual metadata-capacity limits.

### Experimental native voice storage relocation

Level: simulated, test only

[ADR-0087](../decisions/ADR-0087-native-voice-storage-relocation.md) extends the
structural consumer to relocated physical storage with an unchanged logical
voice program. Pair non-global steps in execution order, anchored by every
stable authored voice identity/scope. Kernels, prepared native configurations,
roles, local instances, layouts and in-place policies match. Inputs name the
same preceding voice writers under the bijection, regardless of arena reuse.
Relocated voice programs refuse global inputs; the fixed physical case checks
any global input's stable authored identity and scope. Instance/sum groups
translate through the map and prepass extent stays exact.

Every authored voice control group retains its instance count and full parameter
metadata; actual parameter rows relocate by authored address plus instance
offset. Note targets and ordered magnitude fan-out match after checked node,
parameter and tuning rebinding. Logical playable indices bind by stable authored
node under ADR-0091; the actual registry at B and actual IdentityTable at owning
collection receive the same checked note map. Device geometry, event shares,
producer ranges/holds, tuning, output latency and complete ordered semantic
program remain unchanged. Existing global matching still applies. Channel/bus control
slots rebind through
stable authored parameter addresses, with every remaining mixer field exact.
Tap addresses retain authored node/port and logical index; payload node/buffer
geometry comes from the successor plan.
Changed voice programs, compensation and structural mixed/live state migration
remain outside this case.

Admit flat node/history and parameter maps off-thread, charging actual capacities
and the existing transition record limit. Validate all source/destination extents
and both strictly increasing node/parameter maps before any state transfer.
Copy small records, swap history owners and exchange geometry without callback
allocation or destruction; retain the actual registry, minter, time and owning
return custody. Unsupported shape chooses reset before resource refusal.
Stereo copy and accumulate spend one fade step per frame and apply its gain equally to
every channel. Positioned controls use frame offsets.

### Experimental compatible global-state readmission

Level: simulated, test only

`SessionControl::prepare_compatible_replacement` opts into a bounded internal
path on the stopped compiled session. No application in this repository uses it. The ordinary replacement keeps
its reset behavior. This experiment does not accept ADR-0010, migrate sounding
voices or change the mixed-reset law.

The compiler retains authored non-voice node IDs, exact execution scopes and
runtime state slots; that table's capacity is charged by host table accounting.
Preparation matches node and parameter IDs, requiring equal scope (including
channel/bus tags), native prepared configuration, output layout and complete
parameter metadata. Runtime slots are addresses, never identity. New, changed
or ineligible nodes stay fresh. Sends remain fresh. Note targets and note-magnitude destinations also stay fresh,
even outside Voice scope, so retirement cannot leave an orphan gate or pitch.
VM/sample table references are not migration signatures.
Modulation, script/controller routing and feedback refuse this path. Stateful
unidentified steps, including latency compensation, refuse too. Inert conversion
copies outside voice sum/instance groups may remain fresh. Voice state stays
fresh: preserving channel or bus histories is not sounding-voice continuity.

The map binds both plan IDs; installation additionally requires the exact
outgoing identity table, including after a same-plan republication. It checks
every source/destination state and history extent, the one-to-one node map and
all parameter spans before mutation. Map arrays retain their fallibly reserved
capacities, use allocation-free unstable sorting and perform no shrink-to-fit
conversion; their reported bytes cover every retained capacity. Installation copies small current state
and parameter records and swaps preallocated per-node history owners. The
outgoing owner receives the incoming fresh history buffers. Work scales with
matched records, not delay length; no history payload is copied, allocated or
freed in the callback. History accounting charges one Box owner per state
record, without a terminator, plus every sample payload. Clocks, carry and note
identities are not copied.

An isolated compiled-only stopped owner may retire its old note registry and
minter with the old pair. The receipt reports `retired_compiled_notes`; the
incoming registry stays fresh. Any declared external producer range, adopted
ingress store, outstanding activation or mixed partition retains refusal. A
chained, uncollected intermediate minter with compiled notes also blocks
readmission. Play uses the existing activation law: crossing notes are cut,
parameter catch-up is applied and later onsets sound. No note is retriggered to
pretend voice continuity. Other stopped/command checks still apply. A migration refusal
retains the owning candidate and fences older publications like other non-origin
refusals. Five credits bound the number of owning maps. Each preparation gives
its map one fifth of that call's remaining control-byte allowance after charging
the incoming controller. `migration_bytes()` reports that map separately from
`control_bytes()`. Different limits across calls do not form one aggregate byte
ceiling; the host budgets all outstanding owners and their transport. Collection
destroys the map and outgoing owner off-thread.

## Simulated input clock and capture

Level: simulated, test only

[ADR-0069](../decisions/ADR-0069-simulated-input-clock-and-capture.md) adds a finite
serial `host::input::InputCaptureSession` over the loop recorder. Each input owns an
independent connection generation, selected endpoint, configured synthetic clock and
fixed observation/receipt cells. Preparation returns Ready; start is explicit.
Retirement and a new same-endpoint attempt require resolved observations and input
quiescence. Stale callbacks cannot affect a replacement or restart the old take.

The clock maps synthetic ticks using a declared rational rate and source origin;
only uncertainty wholly inside one engine-frame bucket yields an exact simulated stamp.
Each message retains its original tick and arrival. Frontiers promise both that every
prior arrival is strictly earlier and every future nominal is at or after the frontier.
The merger orders by arrival, fences first at equal time, and withholds equal-frontier
messages until every participating source advances. These promises preserve the existing
zero-lateness recorder contract. They are not hardware calibration or queue observations.

Full input storage retains accepted cells and the first refused observation. A full
serial source lane leaves cells queued; other delivery refusals retain their actual
identified outcomes and interrupt. Stop cannot wait for a stalled source. Delayed
fences may finish after Stop, but queued arrivals behind the recorder's Stop floor
remain explicit refusals. Peer-source withholding itself can cause that lateness even when the other producer
honors its frontier promises. Complete recording under arbitrary worker delay is not promised.

Loss closes admission and freezes acknowledged selection. Each input needs its own
simulated quiescence acknowledgement; finalization needs no later audio callback.
Normal completion also closes sources before retirement. Release returns the intact
take and input owners only after all receipts and quiescence are resolved. Callback
paths allocate and deallocate nothing; all observation storage has explicit byte ceilings.

## Threaded simulated input capture

Level: simulated, test only

[ADR-0070](../decisions/ADR-0070-threaded-simulated-input-capture.md) joins the input
merger to finite loop transfer. A fresh `InputCaptureSession` splits into
`InputCaptureControl`, `InputCaptureAudio` and an independent terminal halt handle.
The merger owns input cells and core transfer credits; audio owns the complete
renderer, journal and recorder. Prepared budgets cover both halves and shared
signal storage. The host separately charges fixed queues and failed-send cells.

Producer queue acceptance precedes model admission. The host retains every
queued original observation through admission or an explicit returned refusal.
The merger assigns input identities and retains original clocks/observations until
input-receipt collection, including while core packets or completions are in transit.
A returned core completion frees its core credit, not its input cell. Source
cancellation interrupts instead of silently omitting accepted input from a Complete
take. The serial and split consumers share the explicit-prefix arrival-order rule.

A monotone terminal signal works independently of queue space or worker progress.
Audio polls before packet admission and rendering, and publishes closure after an
audio-originated fault. A pending halt refuses new packet custody; rendering or joined recovery then
closes lanes, retains outcomes and freezes
the last whole acknowledged callback. A racing later request is handled at the next
poll or after callback join; successful audio is never retroactively silenced.
Terminal Stop produces Interrupted, without an ordered Stop receipt. Normal queued
Stop retains its timestamped outcome. The first requested terminal cause wins;
retained input diagnostics may describe a later different cause. When the merger
observes a terminal signal, previously undiagnosed inputs receive `PeerInterrupted`.
Here that marker denotes imposed closure, including user Stop and backend halt;
it does not identify a failed peer. Original diagnostics remain intact.

No result, mutable inner owner or source-quiescence operation escapes either half.
After joining callback access, the host resolves all transfers and reunites ownership.
Merger-side late/uncertain diagnostics reach the raw recorder before results become
readable. Uncertainty attribution for an interrupted active take uses its final
frozen selection; a diagnostic outside that interval remains retained without a
quality marker. Finalization is unavailable while split, so even a fault after ordered Stop
interrupts before a Complete result can escape. After normal reunion/finalization,
the serial late/uncertain Partial rule still applies until source retirement.
The host joins each producer and resolves its queued observations
before explicitly acknowledging that source; audio join alone is insufficient.

Failed owning operations preserve their owners, including an opaque serial owner
if quality reconciliation cannot complete. Reconnect still requires retirement and
a fresh generation, returns Ready, and cannot reuse a previous terminal signal.

### Continuous simulated delivery experiment

Level: simulated, test only

The internal continuous test host exercises ADR-0070 over repeated callback cuts.
Two input producers, one merger and one audio owner remain on separate threads for
one finite take. Only Play, Stop and initial source fences are queued before audio
starts. Eight waves of new observations are then generated after audio captures
its prefix for each service period. Audio proceeds without waiting for those
producers or the merger; packets sent after the cut wait for the next period.
Fixture channels coordinate the logical schedule outside callback work. Actual
wall-clock overlap depends on OS scheduling and is not an acceptance condition.

`InputCaptureControl::packet_input_id` correlates an outstanding source packet
with its retaining input cell. The host reports an explicit producer frontier
only after successfully pushing that packet and every preceding FIFO packet.
Packet preparation, queue occupancy and returned-credit counts cannot substitute
for that proof. Command and foreign packets have no local input correlation.

The tested profile uses 256 device-output frames per logical service period,
512 frames of synthetic lookahead, and the existing 64-frame prepared silence.
A wave generated after period r's cut must be queued before period r+2's cut.
The merger may service it during r or r+1; servicing it during r+2 is too late
for that cut. The host requests ADR-0070's terminal halt before rendering across
a missed cut. Original timestamps are never moved to rescue the take.

| Resource | Admitted test-host ceiling |
|---|---|
| Input cells per source | 16, including retained input receipts |
| Core source credits | 32, including packet and completion transit |
| Command credits | 4, with the existing Stop reservation |
| Producer queue per source | 9 observations; 12 fixed producer retry cells |
| Merger-to-audio queue | 32 packets |
| Audio-to-merger queue | 8 completions |
| Transport backing and association storage | 64 KiB; fixture channels and result logs are separate |

These are selected sufficient capacities for this finite fixture, not minimal or
production-live sizes. The eight waves contain 32 note messages and 16 explicit
frontiers, plus two initial frontier receipts. Stop is at frame 2816; output spans
3072 frames. The same original independent-clock input produces identical PCM,
raw records, pass/carry metadata, 50 input receipts and two command outcomes under
256-frame, 64-frame and irregular callback partitions at either supported merger
service delay. Occupancy observations can vary with thread interleaving; assertions
check the declared ceilings, not an invariant benchmark high-water number.

The tests run late-delivery and undersized-queue controls before the supported
matrix. A missed deadline, stalled source frontier or stalled merger interrupts
without losing an accepted observation or a returned refusal. Recovery joins
producers and audio, resolves queue/retry cells and receipts, and requires each
source's explicit quiescence acknowledgement. A loss case supplies no final
callback and verifies old-take retention and fresh-generation reconnect.

The executable checks are `continuous_delivery_controls_precede_supported_deadline_and_capacity_matrix`,
`continuous_source_and_worker_stalls_halt_at_the_declared_cut`,
`continuous_no_final_callback_loss_retains_old_take_and_reconnects_explicitly`, and
`packet_correlation_identifies_only_its_retaining_input_owner` in
[`threads/continuous.rs`](../../crates/engine/src/recording/notes/loop_capture/tests/ordered/input/threads/continuous.rs).

This is a logical delivery-budget experiment with an enumerated fixture and
controlled service delays. The driver can wait between logical periods, and the
claims exclude OS response-time guarantees, hardware timestamps, production
buffer sizing and arbitrary load.

### Live notes and synthetic audio input

Level: production for `LiveInputStream`; `SwappingLiveStream` and synthetic audio input are simulated, test only

[ADR-0073](../decisions/ADR-0073-continuous-simulated-live-input.md) defines reusable result
and held-key cells and a separate coalescing, versioned parameter lane. A full observation
store refuses a new input with a named capacity error. Stop and panic keep separate custody.
Render's audition and pattern loop use this owner, and structural pattern edits
prepare a fresh one. The type names and the `simulated-ingress` feature keep their old
name; a default Studio build enables the feature.

[ADR-0074](../decisions/ADR-0074-concurrent-live-host-and-duplex-capture.md) extends
ADR-0009's reset and crossfade owner with a prepared live plan. Audio acquires it only at a
quantum boundary. A rejected candidate keeps the old plan sounding, and a closed or faulted
owner cannot be revived. Retired owners stay in custody until off-thread destruction.

`SimulatedAudioInput` keeps original PCM, its rate and layout, clock stamps and the first missing
source frame. Monitor buffering, resampling and drops never alter that take. Overflow and
worker capacity keep an exact prefix. Loss needs no final callback.

### Host-owned mixed transfer rehearsal

Level: behind mixed-transfer-rehearsal, off by default

[ADR-0078](../decisions/ADR-0078-host-owned-mixed-transfer-rehearsal.md) permits a
default-off Rust API for one bound initial plan with one compiled
and one live note producer and one simulated live source. The host supplies one
empty bounded command queue and one empty bounded result queue, each with at
least the admitted ordinary ingress depth `C`. Both queue halves remain with
the host and are lent to control calls and audio callbacks. Note-on, channel
bend and the exact key-up are the only exposed requests. The ordinary
`PerformanceIngress::prepare` mixed-plan refusal remains in force.

An onset receives a handle only after control has reserved its result and
key-up places. A positive sound result comes from audio service, never from
source staging or command push. Control returns the original observation on a
pre-consumption refusal. A terminal fault publishes one halt to both halves;
the observing callback and later callbacks are silent. Joined off-thread
teardown accounts for outstanding command IDs, handles and queue packets. A
missing returned queue endpoint reports incomplete custody explicitly. Its
sounding identity report comes from the stopped renderer registry, so a
future key-up served before publication still names the sounding note; a
snapshot failure is returned explicitly.

This surface admits no pedal, Panic, plan replacement, loop playback or second source.
The following sections extend it. Whether this code stays is an open decision of the owner.

### Two-source mixed bridge rehearsal

Level: behind mixed-transfer-rehearsal, off by default

The `mixed-transfer-rehearsal` feature also offers a concrete two-source bridge
over the host-owned transfer. Its two source rings keep independent connection
generations and packet serials. The bridge stages each source's messages and
frontiers through a bounded peer fence, forwards admitted sound commands, and
retains exact source and command custody through joined teardown.

Capacities are selected only for the serial 64-frame host:
EVD-0026 (`pertylizer@3363410e:plans/v2/evidence/phase-09/EVD-0026-combined-host-capacity-selection.md`)
for Stereo and
EVD-0027 (`pertylizer@3363410e:plans/v2/evidence/phase-09/EVD-0027-mono-mixed-host-capacity-selection.md`)
for Mono with an explicit fold. Other block sizes and concurrent delivery are not qualified.
The collection programs are kept as ignored tests, but they check files of the former
repository and cannot run here.

A full raw preparation queue can return no packet without an error. Neither that nor a failed
ring push counts as raw delivery.

### Combined software host and strict publication

Level: behind mixed-transfer-rehearsal, off by default

[ADR-0081](../decisions/ADR-0081-combined-host-software-boundary.md) accepts the
bound common software host. `MixedBridgeControl::route_raw_first`
performs raw admission before sound staging, keeps the source-ring identity and
returns raw and sound outcomes separately. `MixedRawPolicy` implements
[ADR-0079](../decisions/ADR-0079-mixed-host-raw-capture-interruption.md): only an
actual classified late raw halt stops raw alone; unknown/terminal outcomes and
direct raw errors stop the host. The exact receipts and errors remain retained. Classification is bound to the
raw source generations. An interrupted raw proof exempts raw coverage only after
a classified late halt, retaining its actual last queued frontier; sound and
terminal checks still apply.
The tolerant bridge still fences delayed peers and records late sound separately.

The optional strict mode requires promised source prefixes. `MixedPublication`
is minted from actual stage heads, frontiers and the publication window.
`MixedRawPublisher` produces a source-generation-bound raw proof only after real
FIFO sends succeed. A failed push and packet preparation grant no credit.
A latest-value channel copies complete pairs through atomic fields bracketed by
checked versions. The callback makes one bounded read attempt before draining
commands, checks actual renderer carry/quantum demand, and never combines pieces
of two updates. Missing strict coverage latches the first host reason and
silences the observing callback and later output before raw rendering. Output
shape/profile validation precedes this source preflight. Strict mode is not the
tolerant peer policy and does not reclassify a raw-only interruption.

A sealed transition proves that no source work is due before its end and binds
both arms and the reset boundary. The wrapper rejects an old-arm proof on the
successor or a wrong transition when crossing a pending reset. Source/recording
ownership survives the sound reset. Old-source key-ups keep their reset
classification; new sound never reinterprets them as a newer key's release.
Retirements are offered immediately after the render that produces them. A full
return channel retains the entire owner while callbacks continue. A missed reset
offer returns its fresh owner for abandon and off-thread rearming.

`SoftwareInputPair` issues two distinct connection generations and never reuses them.
They authorize software arrival provenance, never hardware-clock provenance.

The bound host permits a stopped reset, or an explicit running reset under ADR-0081, to a
fresh owner of an edited plan with the same rate, layout and maximum block size. Running
mode cuts the old compiled program at B + Q. The successor starts its own armed program.
The host keeps the crossfade and reset tombstones and copies no DSP or voice state. A
rate change returns the complete successor for off-thread teardown and re-preparation.

## Native mixed continuation

Level: behind mixed-transfer-rehearsal, off by default

[ADR-0090](../decisions/ADR-0090-fixed-native-mixed-continuation.md) admits an
in-place mixed replacement with identical native voice geometry, producer
partition and compiled program modulo plan labels. Global Trim base changes
follow the continuation proof. A target owned by an ADR-0093 runtime parameter
program cannot change its base under continuation; it selects explicit reset.
That fixed entry never attempts a structural proof. A separate structural entry
under [ADR-0099](../decisions/ADR-0099-structural-mixed-continuation.md) first tries
the fixed law and then the authored native voice/global structural proof. Its
caller must hold authoritative lineage. It preserves an unchanged native voice
program across node, parameter-group and logical note reindexing. Unsupported
Controller/NoteSource nodes, producer programs, authored sources, scripts,
samples, sends, compensation, modulation/feedback and relocated global inputs
into voices remain outside the structural proof. The exact-law fallback retains
its supported unchanged producer-program scope. The transfer serial, epoch and table identify the
source owner; the DSP plan is a replaceable binding.

The actual registry, minters, generations, release holds and source frontiers
stay in place. At the chosen quantum boundary, complete prospective validation
precedes all binding changes of actual entries, queued ingress and loop/program
storage. Structural note and whole-parameter-group maps check authored identity,
plan, extent and their inverse before answering. Retained producer partitions,
compiled/live destinations, restoration groups and scoped restores must map
bijectively with unchanged instance spans. Minters, registry, ingress, the list
in force, capsule and loop template are covered. Redeemed end records retain
historical labels; consumed arbiter events are retired before new publication.
Cold and boundary record charges bound declared traversed entries before
mutation, including actual ingress and event-list extents. They are not a CPU
deadline or a count of every binary-search comparison. Installation precedes
same-boundary compiled Stop and command service.
Initial adoption must have finished. Every prepared or uncollected activation
owner blocks continuation, including refused/cancelled receipts already taken
from audio. One owning continuation credit serializes plan-specific operations.
Raw live input and protected Panic keep their existing order.

InstalledRendered confirms the whole installing callback, including every
reset-wrapper segment. A later error in that callback instead returns
InstalledFaulted and silences the whole block. Both promote actual installed
cold metadata; only InstalledRendered evidences successful output. Refusal
changes no actual plan. Withdrawal and quiescent recovery retain accounted
custody without a final callback. Preparation moves pre-admitted successor
control metadata into the continuation credit, charging actual capacities under
its byte grant. Collection/cancellation returns displaced or unused metadata
cold. After a destroyed packet, quiescent recovery exchanges already owned
metadata without allocation, deallocation or reconstructed authority. It reports
InstalledUnconfirmed if already installed and makes no rendered-output claim.
One displaced metadata owner may remain until the next cold preparation. Recovery
is public on the plain transfer, bridge and reset wrapper; the latter requires
empty secondary custody. Unresolved or foreign custody refuses intact.

## Authored note reindexing in compiled sessions

Level: simulated, test only

[ADR-0091](../decisions/ADR-0091-authored-note-reindexing.md) extends isolated
native continuation to logical note index changes under stable authored target
identity. Native voice program, instance counts, kernel meaning and ordered
routing retain the existing proof. Compare each retained voice target's own
ordered magnitude group through mapped node, parameter and tuning addresses;
range offsets may change. Private forward/inverse maps check plan, extent and
inverse identity before any actual binding changes. Charge both vector capacities
and include target extents in structural record work.

The actual renderer registry is rebound at B and actual control IdentityTable
at owning receipt collection. Table, epoch, generations, ages, victim selection
and pool indices are retained. The old/new timeline and stamped witness use the
same stable authored mapping. All session commands remain frozen until the
owning receipt is collected; the caller retains unsent Stop/Play/Panic intent.
A command carrying an old plan cannot cross B.

Structural global note-driven DSP stays fresh. Only an unconnected native Global
Envelope with no scheduled consumer and no magnitude destination on another node
is eligible as a dormant global target. A note identity, future score/witness
reference or parameter writer to its gate/magnitude nodes excludes preservation
and selects explicit reset. Dormant targets may be added, retained or removed.
Changed native voice meaning also selects reset. Exact-layout unchanged-target
preservation is unchanged; the distinct structural mixed entry follows ADR-0099.

## Software mixed MIDI CC

Level: behind mixed-transfer-rehearsal, off by default

[ADR-0100](../decisions/ADR-0100-software-midi-cc-mixed-owner.md) defines the
software controller lane for saved Mod Grid MIDI CC cells. It is separate from
normalized note capture and does not attach a native MIDI endpoint or qualify
a physical clock. No user interface in this repository sends it.

An armed owner stages typed controller/channel keys with its source packet and
frontier. A command names no stale plan slot; audio resolves the channel and
omni cells against the immutable route table of the owner in force. Preparation
validates global MIDI CC sources, sorts the table and retains its storage cold.
A command writes at most two entries, with no callback heap activity, lock,
panic, I/O or logging. Its result names the command/packet; split, refusal,
coalescing and teardown must settle custody explicitly.

Coalescing may replace only the lane's latest writer of that controller number,
with the same channel and nominal stamp. An intervening other-channel write
shares the omni cell and cannot be reordered. A later stamp cannot inherit an
earlier entry's time. Across both logical sources, retained cell state and fresh
owner seeding must agree with the bridge's declared equal-stamp source order.
After fully served, non-refused input, a reset cannot introduce a different
value without new input.
A pre-consumption refusal has no merge stamp: packet-identity exhaustion or
a halted bridge must not fabricate one from a computed nominal time. Such valid
input remains the newest explicitly unstamped intent. Only consumed staged,
coalesced or split input retains the actual consumed stamp.

Controller commands use ordinary command places and the credits their actual
bound cells need, from zero to two. Arming refuses an owner whose credit budget
cannot cover one possible change. A no-route change needs no credit. Normally
drained queues must make progress: an impossible fixed reservation cannot wait
forever ahead of a key-up. Protected releases, pedal lifts, Panic, Stop and
recording finalization remain unavailable to continuous controllers.

A fresh owner is seeded cold before rendering, and input staged during a sealed reset reaches
the eventual owner. The continuation proofs refuse Controller nodes and check both the old
and the prospective cell tables. An edit of a plan that holds a controller cell therefore
uses explicit whole-owner reset.

## Real mixed load producers

Level: behind mixed-transfer-rehearsal, off by default

[ADR-0093](../decisions/ADR-0093-real-mixed-producer-load-consumers.md) adds
only its parameter-only global Trim programs and periodic global Delay clears
to the mixed owner. The compiler proves stable target ownership,
downstream influence and aggregate envelopes before a renderer can be prepared.
Ordinary owners refuse these programs. Saved-project lowering does not declare
them. Their authored source and internal arena are registered in the
[host profile specification](spec-host-profile-and-render-limits.md).

Absolute sample phase survives Stop, Seek and compatible continuation. A fresh
owner publishes the latest parameter phase value through its charged authored
path. A periodic internal action clears history only through its separate
current-quantum record, copied into an offset-ordered control run after external
controls at equal offsets. An over-emit ends the whole epoch. Presence,
observed idle occupancy and unavailable producers remain distinct in reports;
combined peaks use actual same-quantum external operation and internal charges.
These mechanism controls do not qualify representative production occupancy.

## Unresolved questions

| Question | Blocking? | ADR or task |
|---|---|---|
| Platform clock mapping, drift law and latency evidence | Before any production use of physical timing | ADR-0022 |
| Complete producer capacity calibration | Studio already serves live notes with provisional shares; the owner decides whether that is accepted | ADR-0054 |
| General compatible state and live-note migration | The continuation sections name the proved subsets; anything else uses reset. The owner decides whether Studio should use continuation | ADR-0010, ADR-0048, ADR-0083, ADR-0085, ADR-0087, ADR-0099 |
| Capability and quiescence proof for another backend | Before enabling that backend; unknown required bounds refuse | IO-INV-002, IO-INV-003, ADR-0063 |
| Whether to keep the mixed rehearsal | No; default builds do not use it | ADR-0075 |

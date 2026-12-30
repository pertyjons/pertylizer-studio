# SPEC: Recording Takes and Commit

| Field | Value |
|---|---|
| Status | Current |
| Phase | 9/10B |
| Created | 2026-09-11 |
| Last reviewed | 2026-12-30 |
| Based on | ADR-0023, ADR-0032, ADR-0049, ADR-0115, ADR-0117 |
| Invariant prefix | TAKE |
| Supersedes | — |
| Superseded by | — |

Only a `Current` specification constrains implementation; see [README.md](README.md).
Everything here is what Studio does, except where a line says otherwise.

## Scope

How Studio records keys over a playing pattern loop, keeps the take and puts its notes in the
project. A take lives in memory only. Studio records no audio.

## Terminology

A take is one recording with its context and outcome. A pass is one turn of the loop,
`[start, end)`. An occurrence is one played note, whatever its key.

## Invariants

### TAKE-INV-001 — Arming and capture

Arming fixes the target, the interval, overdub or replace, the grid and the tempo. Overdub
without a grid is the default. Nothing in the project changes while recording. A key is
captured before it is played, so a key that the renderer refuses to sound is still recorded.
Every accepted note stays in the take, however the recording ends.

A take that lost keys is `Partial`. Studio says so, and the user may apply it. Every other
ended take is `Complete`.

### TAKE-INV-002 — Note lifetime

A note lasts from key down to key up. A key held when recording starts is not recorded, and
its release closes nothing. When recording stops, open notes close at that position. A pedal
or controller that the pattern cannot hold keeps the take from being applied; notes are never
made longer to imitate it.

### TAKE-INV-003 — Loop recording

Each pass is kept. A key at the wrap belongs to the new pass. A note held over a wrap stays one
note: selecting both passes gives one long note without a second attack. A selection that starts
inside a held note is refused. A note that continues after the selection is refused unless the
user chooses to trim it.

### TAKE-INV-004 — Musical time

Notes are placed with the tempo that was in force when recording was armed. The nearest tick
wins, and the earlier one on a tie. A position
outside the recorded interval is refused, not moved. The grid moves note starts only, when the
take is applied, and the take itself stays unsnapped. No latency is compensated. A note
shorter than one tick becomes one tick long.

### TAKE-INV-005 — Overdub, replace and concurrent project edits

Overdub adds the notes. Replace first removes the notes that start inside the interval. The
whole change is one undo step. Applying puts the notes in the present project, also when it
has changed since arming; the panel says that it has. If the edit is refused, nothing changes and
the take is kept. An applied take is gone, so it is never inserted twice.

The recorder keeps the take in memory. While a take is neither applied nor discarded,
closing or replacing the document is refused
([ADR-0117](../decisions/ADR-0117-one-take-and-an-ordinary-edit.md)).

### TAKE-INV-006 — Room for the take

Room for the notes and their releases is reserved before recording starts. A take that
becomes full stops there, keeps every note and says that it is full. A discarded take is
gone. A take does not survive a crash.

## Production loop recorder

`ActiveLoopRecorder` in `crates/render/src/owned_patch/jobs/loop_record.rs` captures and
projects the notes. `crates/studio/src/app/playback/capture.rs` starts and ends it on the
render worker.

- **Source.** One source, the keys of the user interface. Arming needs its held keys and pedal
  state. Unknown state refuses.
- **Time.** A key carries the loop frame that was audible when it arrived. The recorder maps
  that frame to a pass and a tick with the loop's clock .
  Capture is never snapped, and no latency is compensated. The armed grid is applied at commit.
- **Start.** Without a count-in, recording starts at the position that is heard. With one, it
  starts at a loop start at least three beats ahead. Keys held at the start are not
  recorded, and their releases close nothing.
- **Passes.** One take holds 32 passes. Each pass is `[start, end)`. A release at a wrap, or
  one that rounds to it, closes the note at the end of the earlier pass. A held note
  continues with the same occurrence identity. Recording ends by itself after the last
  audible pass.
- **Limits.** A take holds at most 2048 projected note segments, one per pass that a note
  can reach. Arming reserves room for the raw events, and every accepted
  onset reserves its own release. The recorder keeps one take at a time.
- **Monitoring.** Capture comes before monitoring. A key that the renderer refuses to sound is
  still recorded.
- **Full take.** A note that no longer fits ends the recording. The take is `Complete` up to
  there and says that it is full.
- **Lost keys.** A key more than one second late, or one that maps to no position, ends the recording
  as `Partial`. So does an overflow of the 128-event key queue. The accepted notes stay in the take and can be applied.
- **Stop.** Disarm and Stop first take the keys that wait in the queue, and then close open notes at the audible position. The loop
  keeps playing after a disarm. Starting playback elsewhere in the loop is ignored while recording.
- **Review.** The user chooses passes and whether to trim a carry-out note. The preview
  tells when the project or its tempo has changed. Closing the document refuses until the take is applied or discarded.
- **Repeated key.** A second key-down on a held key closes the first note, and the next release closes
  the second. The computer keyboard cannot produce this input.
- **Order.** A key with a time before the last recorded event of that key ends the recording, as late
  input does.

## Conformance tests

A row names the tests that pin the rule and any gap.

| Rule | Tests and gaps |
|---|---|
| TAKE-INV-001 | `a_failure_with_lost_keys_keeps_a_partial_take`, `lost_keys_end_the_take_as_partial`, `keys_that_wait_at_the_stop_belong_to_the_take`, `pattern_loop_live_recording_concurrent_sources_fences_wraps_and_commits_cleanly`. |
| TAKE-INV-002 | `count_in_waits_for_a_loop_start_and_records_nothing_before_it`, `releasing_all_keys_ends_the_recorded_notes`, `pattern_loop_live_recording_count_in_monitor_isolation_and_stop_panic_retention`. Gap: no test covers a repeated key-down. |
| TAKE-INV-003 | `isolated_carry_in_and_gapped_selection_refuse`, `carry_out_refuses_by_default_and_trims_when_opted_in`, `contiguous_multi_pass_joins_into_single_note_without_duplicate_attack`. |
| TAKE-INV-004 | `ten_passes_keep_their_timing_at_every_rate_tempo_and_block`, `exhaustive_pass_refuses_interior_inversion_and_conversion_failure`, `nearest_ties_and_plateaus_choose_earliest_tick_in_interval`. |
| TAKE-INV-005 | `a_take_goes_into_a_changed_project_as_one_step`, `a_take_survives_a_conflicting_edit`, `a_kept_take_keeps_the_document_open`, `replace_mode_only_removes_notes_starting_inside_half_open_window`. |
| TAKE-INV-006 | `a_full_take_ends_with_every_note_it_accepted`, `pattern_loop_live_recording_audible_tail_and_reserved_release_capacity`. |

## Unresolved questions

| Question | Blocking? | ADR or task |
|---|---|---|
| Latency compensation for recorded keys | Before any claim of aligned placement | ADR-0022 |
| A MIDI keyboard | A repeated key-down must then close the oldest note first | TAKE-INV-002 |

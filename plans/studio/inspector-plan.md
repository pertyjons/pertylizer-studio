# Stage 3 — Patterns and Arrangement Inspector

Studio-only implementation, 2026-12-20. The [user guide](../../crates/studio/README.md#patterns-and-arrangement-inspector)
describes the available controls. This branch uses existing project operations.
All engine, V2, file format and dependency work stays outside this worktree.

## Studio scope

This was the scope on 2026-12-20. Since then the Inspector edits every performance value and
binds Note Grids, and pattern loops play both. See the [T6–T7 delivery](tracker-plan.md#t6t7-delivery).

- Both editors use the [shared panel](../../crates/studio/src/app/roll/inspector.rs) with the
  Patch Inspector mode menu, title and pages. Track, clip and pattern
  controls live in [objects](../../crates/studio/src/app/roll/inspector/objects.rs). The
  [note fields](../../crates/studio/src/app/roll/inspector/notes.rs) read authored values
  directly and validate the final selection before publishing one batch.
- [Bar::grid](../../crates/studio/src/app/phrase.rs) retains advanced note data by ID.
  Replacements and independent copies merge the edited fields back into
  that data. [Pattern preview](../../crates/studio/src/app/playback/sequence.rs) keeps its
  plain-note restriction. The Inspector shows actual read-only values
  for per-note performance data and unrepresentable grid notes.
- Missing durations, zero durations, hidden notes, overlapping equal
  pitches, pattern graphs, automation and slots still limit grid editing.
  Inspect notes from the pattern's Notes page in these cases. Independent
  copies with assigned editor lanes or per-note graphs remain unavailable.
  The latter would share graph state with the source. Linked placements
  retain that relationship explicitly.
- [SetPlacement](../../crates/project/src/authoring/operations/editing.rs)
  retains the source pattern. Make unique therefore remains unavailable.
  Deleting and recreating a placement would break its identity.
- No simulated values enter an edit, preview, export or save. The panel
  shows unavailable actions as explanatory text. Creating sends, editing
  automation, editing graph bindings and inspecting automation tracks
  are outside this Studio slice.

## Engine integration status and remaining work

Per-note `legato`, `glide`, and `vibrato` are now implemented end-to-end in
`synth_engine_v2`, [NativeIntent::prepare](../../crates/render/src/owned_patch/sources.rs),
and Studio Note Inspector (`71302519`), and auditioned natively in arrangement
playback. Since 2026-12-28 [pattern loops](../../crates/studio/src/app/playback/sequence.rs)
play all of them too, and only Record needs plain notes. The Inspector edits every
expression and ornament field and binds Note Grids. Remaining open items:

- Add an operation-boundary `Make unique` action for existing placements
  (copying owned references and retargeting without breaking placement identity).

### Existing V2 behavior to retain

- [Note shaping](../../crates/project/src/note_shaping.rs) combines accent
  and a ghost factor of 0.4 before saturating velocity. For example, velocity
  0.5 with unity accent and ghost enabled yields 0.2. Gate applies only to
  positive explicit durations without legato, with a minimum of one tick.
- [Interval resolution](../../crates/project/src/note_intervals.rs) suppresses
  zero duration and resolves absent duration to the release boundary for
  selected onsets. Check both cases with the same onset and selection.
- [Seeded note transforms](../../crates/project/src/note_transforms.rs)
  evaluate note probability before note-scope processing. Verify zero rejects
  and one retains the articulation. Keep authored and generated notes distinct.

### Decisions before a future integration

- Trace V2 note shaping, occurrence identity and voice allocation. Specify
  legato predecessor and envelope behavior for gaps, ties, overlapping chords,
  voice stealing and loop boundaries. Define glide source, duration and
  interpolation against instrument and oscillator glide. Verify vibrato
  phase, delay, rate and pitch composition with tuning and transpose.
- Record expected onset, release, velocity and pitch for each fixture in
  each playback path. Account for preview tempo and retrigger differences.
  Verify probability at both endpoints and repeatability under the existing
  seed policy. Cover ornament lead-ins at tick zero and no-op counts.
  Check bounded expansion and real-time safety before changing scheduling.
- Determine how copying owned references and retargeting fit the operation
  boundary. Check graph ownership, automation lanes, node slots, editor state
  and external references. Document supported cases and explicit refusals.
  Do not reinterpret persisted data or introduce new serialized semantics.

## Layout and field inventory

Reuse the [Patch Inspector](../../crates/studio/src/app/inspector.rs) right tool window, title,
follow, auto-open and pin behavior and [instrument controls](../../crates/studio/src/app/inspector/instrument.rs).
Use tabs, grouped property rows, editable text, typed choices, toggles and
draggable numbers with direct entry. Keep the selected object and parent
visible. Show derived values read-only and make references navigable.

| Selection | Fields and overview |
|---|---|
| Track | General with name, description, color and instrument. Mix with volume, pan and mute. Routing with send target, level, pre-fader, enabled and automation references. |
| Clip | General with source pattern, track, song start and optional length override alongside effective length. Playback with loop mode, transpose and gain. References with node bindings, linked locations and Make unique. |
| Pattern | General with name, description and length. Notes with count, range, ordering, graph, slots and automation references. Usage with every linked placement and jump action. |
| Note | General with pitch, pattern-relative start, optional duration, velocity and legato. Glide with optional absolute pitch or semitone offset, time and interpolation. Expression with accent, gate, ghost, probability and vibrato depth, rate, delay and shape. Ornament with count, spacing, spacing curve, dynamics, placement, pitch offset and grace gate. Show note graph separately. |

Pair note names with MIDI numbers and musical positions or lengths with
ticks (960 per quarter). Use the existing octave convention and project
meter. Keep exact ticks available for values without a simple musical form.
Preserve normalized velocity when displaying rounded MIDI values. Mixed
values show a dash distinct from absent or inherited values. Changing one
property affects only that property across selected notes.

## Verification

[Mounted editor tests](../../crates/studio/src/app/tests/audition_ui/interval_grid/editor_panels/inspector.rs)
cover selection modes, typed track and clip edits, advanced note preservation,
multi-edit undo and independent copying. Additional acceptance checks for
future integration follow.


- Load a rich native fixture, change one field per gesture, compare the
  entire document against the expected single change, undo, redo, save
  and reopen. Repeat from both editors. Check invalid input, Escape,
  unsupported content, deletion under pin and multi-selection failure.
- Compare rendered events and PCM against the recorded playback fixtures.
  A non-silent render alone cannot demonstrate articulation. Verify an
  unaffected voice remains unchanged. Check export and arrangement agree
  for the same range and settings.
- During playback collapse the roll, change tabs and reopen it. Check
  selection, independent viewports, follow and pin, keyboard traversal
  and access to every field at 900 × 600 and 125% zoom.

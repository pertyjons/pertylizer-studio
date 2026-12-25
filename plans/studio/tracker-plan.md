# Tracker and the shared pattern editor

**Status:** T1–T5 are done, 2026-12-25. T6–T9 have not started. Physical input checks and
listening on hardware remain open.
Try [Tracker Lab](../../crates/studio/README.md#tracker). See the [Studio queue](../ROADMAP.md#selected-studio-work).
Baseline 4a9ef2f2, 2026-12-21. Follow the [view priorities](../ROADMAP.md#view-priorities)
and [workspace ownership rules](workspace-spec.md).

## One pattern, one editor

A musician records a chord in Tracker, adjusts the middle note in Piano Roll,
changes its velocity in Note List and hears the result on the next loop. Switching
views during the performance keeps the same target, held notes and transport.
A view switch that needs to convert or reconcile editable notes fails the design.

The mounted document's [Pattern](../../crates/project/src/patterns.rs) and
[Note](../../crates/project/src/notes.rs) are the only authored music. Both views
read the same revision through the same shared editor. No editable row matrix,
parallel note collection, per-view player, sync events or new file format.
A derived index may map visible cells to NoteIds for one revision. Discard it
on revision changes. Never reconstruct a note from displayed cells.

| Owner | Responsibility |
|---|---|
| Application Core | Stable identities, validated operations, atomic history, revisions and persistence |
| Shared pattern editor | Resolve the target and selected IDs, validate gestures, build edits from full notes, apply snap, clipboard, transforms, Inspector and step entry |
| Shared audio session | One pattern transport, audition, monitoring, metronome, recording and pending take preview across all presentations |
| View | Map gestures to shared actions and draw the result. Own focus, cursor, viewport, zoom, column visibility and follow mode |

Keep the selection when switching presentations in one editor. Separate workspace
editors retain their own selection and viewport. Retain the source placement
for navigation and instrument context. Edits to a linked source affect every
placement. An unplaced pattern needs an explicit audition instrument. A pending
gesture must verify its document, revision and target before applying.

## Implementation notes, 2026-12-22

Both editor instances now have a Tracker toggle. The shared editor uses the
native snapshot for complete notes and the same derived intervals for both
views. It keeps project-owned note order for ties. The Tracker index is
rebuilt from the editor projection and stores no editable values. The
[interaction tests](../../crates/studio/src/app/tests/audition_ui/interval_grid/tracker.rs)
cover step chords, cross-view undo, native reload, voice movement, selection,
cancellation and changes during loop playback. The
[Table probe](pert-ui-integration.md#tracker-viewport) explains local drawing.

Individual voice headers collapse, the gutter counts colliding starts and
Backslash cycles through them. Shift navigation selects a rectangle for
field edits. Implicit lengths retain their native absence on unrelated edits.
Check keyboard layout, pointer hit areas, narrow widths and focus loss on a
physical device in both workspaces.

The Studio worker uses Core PatternLoopPlayback. It accounts for frames still
queued at the device and applies eligible updates during a pass. Monitor input
is bounded and independent of Step Record. The device-free worker uses a
simulated drain. Physical input alignment remains unqualified. Pattern preview
continues to refuse advanced note fields and reports unsupported edits.

Core `preview_overdub` layers selected complete passes through the same
`preview_loop_commit` projection used for commit. Replace cannot use an additive
layer. The exact capture rehearsal and recording owner tests exercise serial
capture, conflict, retry, replay and undo. The [mounted file service](../../crates/files/src/native_project/recording.rs)
now retains a single recording owner through edits, saves, conflicts and
retries. Closing or staging replacement requires explicit take disposal.
Saving writes only the committed project.

The [test-only exact loop producer](../../crates/render/tests/support/exact_loop.rs) exercises
one neutral software source with zero lateness on a cold thread. It uses a
separate compiled loop with an empty event schedule to observe boundaries.
The producer fences input and retires before the application
[projects the retained log](../../crates/render/src/owned_patch/jobs/loop_take.rs). The [Studio tests](../../crates/studio/src/document/tests/loop_take.rs) cover ten passes
at 44.1 and 48 kHz, chords, repeated pitch, wrap release, continuation, pedal
refusal, exhausted storage and missing fences. They also exercise overdub
preview and handoff to the committed revision.

On 2026-12-25 the live worker began placing keys played over a loop. The device
callback counts the loop frames it takes, the UI thread stamps each key with
that count and the worker maps it through `LoopClock`
([input.rs](../../crates/studio/src/app/playback/sequence/input.rs)). The count
advances one device period at a time and excludes output latency, which
ADR-0022 still owns. Note history shows the result.

Tracker and Piano Roll draw the same placed keys from one temporary overlay
([take.rs](../../crates/studio/src/app/playback/take.rs)). It holds the two
latest passes that were played over and ends with the loop. It is a display
beside Core's recorder and must be fed from `live_recording_preview` once Record
is enabled, so that what is shown is what will be committed. Nothing is
captured yet.

Keep live Record disabled. The exact producer uses supplied sample times
and does not monitor input. The live worker still needs concurrent input
and source fences on its own consumed-frame clock, monitoring outcomes,
count-in, transport controls, shared take display and explicit pass decisions.
Verify physical input and timing before enabling live recording.

The [loop tests](../../crates/render/tests/pattern_loop/overdub.rs) cover an
audible release 200 frames before the next attack. At queue depths of 128 and
200 frames the attack still fits. At 256 frames the worker reports a miss
and plays the retained note on the following pass. This uses synthetic audio
consumption at 48 kHz. Run the [exact capture tests](../../crates/project/tests/recording_exact.rs)
with the `mixed-source-rehearsal` feature, which enables the serial fixture.

## Implementation order and exit checks

T1–T3 deliver the roadmap interaction. The requested recording work in
T4–T5 is a separate milestone. T6–T9 describe later extensions and do
not reorder the other Studio views.

At the start of T1, trace the T4 render deadline and T5 Core dependencies below.
This trace does not require implementing T4 or T5. Keep existing audition for
step entry. Defer any new transport interface until the clock and monitoring constraints are known.

### T1. Extract the existing behavior first

**Done.**

Start with [roll.rs](../../crates/studio/src/app/roll.rs), [selection](../../crates/studio/src/app/roll/selection.rs),
[Inspector](../../crates/studio/src/app/roll/inspector/notes.rs) and [phrase.rs](../../crates/studio/src/app/phrase.rs).
Move musical decisions out of widgets incrementally. Replace the editor's
split Tone and details reconstruction with shared reads of full notes and
field-specific edits by ID. Keep render projections downstream. Route Patterns,
Arrangement detail and Note List through the same actions before adding Tracker.
Read the full pattern independently of Bar::from_pattern. Show notes even
with automation, node slots, implicit durations, overhangs or overlapping
pitches. Preserve those fields. Explain unsupported edits and playback
separately. Verify that changing one eligible field keeps the rest intact.
Share the roll's explicit Poly setting so an empty pattern accepts a first
chord when enabled. Existing overlaps alone cannot determine input policy.

Run the existing [interval grid](../../crates/studio/src/app/tests/audition_ui/interval_grid.rs)
and [panel tests](../../crates/studio/src/app/tests/audition_ui/interval_grid/editor_panels.rs)
before and after extraction. For equivalent actions on identical starting
documents compare complete document results, history steps, undo, redo and
native reload. Include off-grid starts, exact velocity, untouched expression,
ornaments, graph references, note order, linked placements and stale writes.

### T2. Draw and navigate the same notes

**Done.**

Offer Tracker beside Piano Roll in Patterns and Arrangement detail. Prototype
pert-ui Table on the upgraded Studio revision with virtual rows, a frozen time column,
cell ranges and a single active editor. TableItems resolves visible content
from the shared revision. Row keys identify time anchors within this view.
Check narrow widths, horizontal scrolling, keyboard interception and following
the playhead without stealing focus. Test moving the playhead with a stationary
edit cursor and editing velocity while Follow is suspended by navigation.
Test the 40 logical pixel minimum column width and whether revealing a row
can keep playback centered. Before custom drawing, check the pinned facade,
extras, examples and gallery. Record any gap, Studio responsibility and
observable check in the [integration inventory](pert-ui-integration.md).
Use a fixed time gutter, beat accents, compact monospace cells, duration trails,
independent edit cursor and playhead, optional centered follow and collapsible voice groups.

Seed the initial display from editor.row_grid when available. Derive rows
from musical time and the chosen spacing. View changes never issue SetRowGrid.
Show signed tick offsets relative to the displayed row anchor.
A note seven ticks after the anchor must keep all seven through a velocity edit.
Provide a chooser for colliding starts and explicit overflow when space runs out.
Every note remains reachable by ID, including a partial final row.

Use existing [NoteLaneIntent](../../crates/project/src/editor.rs) for explicit
voice choices via [SetNoteLane](../../crates/project/src/authoring/operations/editing.rs).
Reserve assigned intervals first. Place unassigned notes in start order with
authored tie order and stable identity, using the first available voice.
Resolve conflicting hints visually without rewriting them. Empty added columns
are session state. Only explicit moves or Clean may reorganize stored hints,
in one undo step. Opening, zooming and sorting must leave the revision unchanged.
Until T4 handles metadata updates, disable lane writes during looping with
a reason. A voice column confers no audio routing or new same-pitch overlap support.

### T3. Play and step record

**Done.**

Play auditions only. Step Record inserts at the cursor with configurable octave,
velocity, positive length and advance. Zero advance keeps the cursor in place. Group
held chord keys into one
edit and advance once on chord completion. Ignore keyboard auto-repeat.
Use arrows for cells, Tab for voices, Delete for the focused field, Enter for
details and Escape for cancellation. Text editing consumes its own keys.
Release monitored keys on focus loss or Panic. Verify chord insertion, selection
handoff, edits in both directions and one undo from the other view.

### T4. Establish the shared clock and loop

**Done.**

Check the [sequence worker](../../crates/studio/src/app/playback/sequence.rs) with SetNoteLane,
live parameters and note edits in one running session. Keep unsupported rich
notes explicit in [Bar::read](../../crates/studio/src/app/phrase.rs).

Use project tempo and the same supported rendering semantics in both views.
Define one owner for input timestamp mapping to audible engine time, queue
delay and any calibrated correction. Measure against consumed audio frames.
Never time notes from UI refresh or the producer's render position. Keep
monitoring responsive while looping. Keep scheduling bounded and allocation,
blocking, document writes and logging outside the real-time path.

Exercise repeated keys and wrap with gaps below, at and above one engine
quantum. Keep authored timing exact and surface playback limits before enabling a
workflow that needs those retriggers.

Before enabling Record, demonstrate how a completed note reaches its next
occurrence even if the worker has begun the next pass. Test the render deadline
with early and late releases and varying queue depth. Cache updates per whole
pass alone cannot guarantee this. If an occurrence is already rendered, expose
the missed deadline and retain the take. Do not claim seamless overdub until
the supported timing window is established. Physical alignment depends on
ADR-0022. Verify software timing separately from device and MIDI measurements.

### T5. Live Record and overdub

**Done** in software. Physical timing is not verified.

Follow the [recording contract](../../docs/specs/spec-recording-takes-and-commit.md)
and [existing note commit path](../../crates/project/src/authoring/recording/notes.rs).
Block live loop recording until concurrent input transfer, source fences,
loop session controls and monitoring are qualified. Reuse the existing
[project_loop_notes](../../crates/engine/src/recording/notes/projection/loops.rs)
for pass-relative segments and continuation identity. Use the [loop commit path](../../crates/project/src/authoring/recording/loop_notes.rs)
for pass selection, explicit carry-out trimming and atomic pattern commit. Never rewrite the armed source
or quantization to simulate a retry. Verify TAKE-INV-005 revision, identity, retry and
undo guarantees on the actual commit path before shipping. Keep the following
workflow conditional on those prerequisites.

1. Arm a stable target, input source, base revision, interval, tempo and
   transport mapping, mode, quantization and explicit capture_lateness_allowance.
   Refuse unknown held-key or pedal state. Reserve bounded capacity.
   Offer count-in and metronome.
2. Capture validated key and pedal events before voice allocation.
   Monitoring failure cannot erase input. Monitor once. Show held and
   completed notes from one shared temporary take overlay in both views.
3. Retain each pass separately. An event exactly at wrap belongs to the new
   pass. A held key continues across it without a synthetic attack. Preserve
   the raw timing. Default to Overdub and quantization off. Optional snapping
   changes starts only, breaks ties earlier and preserves duration.
4. Offer explicit layered monitoring of selected passes. Excluding the last
   pass from preview keeps the take recoverable. Prevent double playback when
   a committed revision replaces the overlay. Disarming should let playback
   continue. Stop and Panic must leave no stuck notes.
5. Apply selected passes through an explicit atomic transaction. Replace only
   notes starting in the selected half-open interval. Preview the affected
   notes. A revision conflict retains the take for resolution. Never silently
   clip, move or drop an unrepresentable note. Keep project undo distinct
   from pass selection. Reuse the operation identity after uncertain
   acknowledgement and verify exactly one insertion. Preview overlap and
   overhang playback limits separately from valid project edits.

Join contiguous passes by performed occurrence. An isolated carry-in refuses
automatic projection. A carry-out requires explicit previewed trimming with
synthetic closure or refusal. Keep key duration separate from sustain. Refuse unsupported pedal
or expression data and retain the take. Never auto-replace from a partial take.

Test ten passes against known input timestamps at 44.1 and 48 kHz, multiple
tempos and buffer sizes with delayed UI updates. Require the same projected
ticks as the reference tempo mapping with no cumulative drift. Include a chord,
repeated pitch, pedal, release at wrap, held note across wrap, exhausted capacity,
conflicting edit and switching views mid-take. Compare monitored attacks and
next-pass audio to detect omissions and duplicates. Listen on hardware before
claiming physical timing. T5 completes the recording milestone.

#### Implementation notes, 2026-12-25

- [record.rs](../../crates/studio/src/app/record.rs) holds the choices, the document
  keeps the take and commits it through Core's recording registry, and the loop
  worker captures each key before it sounds it.
- Mode and snap are fixed when recording starts, since a retry may not change them.
  A changed project is shown in the preview, and Apply then retries on the revision
  that was previewed.
- A take holds up to 32 passes and 2048 notes. A key reserves a note in every
  remaining pass. When the take is full, recording ends with all accepted notes.
  Keys may reach the worker up to one second late. A later one ends the recording,
  and that take cannot be applied.
- Without count-in, keys pressed within the queued audio after Record, normally well
  under a tenth of a second, sound but are not recorded.
- `recording_load` measured the worker on the development machine: eight-note chords,
  capture, preview and metronome used 3 % of each 256-frame block at 48 kHz in the
  median and 7 % at most. This describes one machine and one patch. It does not
  select the ADR-0054 shares or qualify hardware timing.
- Listening to a Replace take before Apply is not offered, because the notes it
  removes would have to be silent.

### T6–T9. Extend the shared tools

- **T6 — Commands.** Start with pitch, velocity, length and tick offset.
  Add legato, glide, vibrato, accent, gate, ghost and probability through
  the same Inspector actions. Compact shortcuts expand to typed fields.
  Clearing a field preserves all others. Copy just velocity across a block
  and undo once. Defer effects lacking defined Core semantics.
- **T7 — Ornament and Note FX.** Reuse the same editors and binding actions.
  Show note and pattern owners separately. Keep generated output distinct
  from authored notes. Verify playback support independently.
- **T8 — Automation.** Add shared automation and node slot editing actions.
  Display interpolated curves and editable points separately. Test adding, clearing, copying and undoing a
  lane without altering notes or unrelated lanes.
- **T9 — Multiple tracks.** Group voices by placement and track on arrangement
  time. Resolve repeated linked sources before applying block edits so one
  note cannot be edited twice. Keep MIDI input channels, voice columns and
  instrument routing independent. Start with one armed target.

Route any new Core decisions through PROCESS (`pertylizer@3363410e:plans/v2/PROCESS.md`).
Obtain specific approval before any change to protected contracts or formats.

Use V1 Tracker (`pertylizer@3363410e:crates/pertylizer/src/gui/sequencer/tracker.rs`) and
V1 recording (`pertylizer@3363410e:crates/synth_engine/src/recording.rs`) as interaction references.
Check CAP-1086 through CAP-1096 in the inventory (`pertylizer@3363410e:plans/v2/inventories/capabilities.md`).
Build a reproducible Tracker Lab around the opening workflow and retain the
existing Piano Roll regression cases throughout.

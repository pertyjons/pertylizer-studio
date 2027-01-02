# Note Grid module inventory

Studio edits the sixteen V2 Note Grid module kinds through the
[shared graph adapter](../../crates/studio/src/views/grid.rs). The navigation strip follows project
bindings and the canvas saves edits through Application Core.
The [reference picker](../../crates/studio/src/app/roll/inspector/references.rs) includes eligible
patterns bound to a graph. [Reference notes](../../crates/studio/src/app/roll.rs) use
the [authored pattern](../../crates/studio/src/app/phrase.rs) before Note Grid processing.

Selection follows a graph between a single binding and a graph without an
owner, including a global Mod Grid. Removing an owner never redirects its
selection to a different pattern, note or track.

## Modules

The V1 palette (`pertylizer@3363410e:crates/pertylizer/src/gui/note_grid_view.rs`) supplies the order
and initial values below. The first four share their
Note FX controls (`pertylizer@3363410e:crates/pertylizer/src/gui/sequencer/note_fx.rs`) with the linear
rack. See also the V1 processors (`pertylizer@3363410e:crates/synth_sequencer/src/note_processor.rs`)
and V1 graph (`pertylizer@3363410e:crates/synth_sequencer/src/note_graph.rs`). Field names below follow
[V2 configuration](../../crates/project/src/note_grid.rs). N means a note stream,
V a scalar output. Times use ticks unless stated otherwise. Normalized controls
use 0–1. Display bounds and effective limits must never rewrite a saved request.

| V1 card / V2 type | Ports | Starting configuration | Behavior and editor requirements |
|---|---|---|---|
| Scale Quantize / `scale_quantize` | N → N | root C (0), mask 2741 | Root 0–11, 12-bit scale mask 0–4095. Zero passes through. Equidistant pitches prefer the higher note. |
| Chord / `chord` | N → N | intervals [0,4,7,0,0,0,0,0], selection Prefix(3), strum 0, direction Up, mode Chromatic, root C (0), mask 2741, inversion 0, out_of_range Clamp | Presets, ordered chromatic/diatonic chips, inversion (−3..+3), out-of-range policy (Clamp/Drop/Fold), diatonic scale mask, and strum direction. Keep inactive intervals and distinguish All from Prefix. Active preparation admits up to eight tones. V1 strum slider ends at 480. |
| Transpose / `transpose` | N → N | semitones 0, out_of_range Clamp | Signed pitch shift (−48..+48 semitones) with ±1 octave shortcuts in Studio and Clamp/Drop/Fold out-of-range policy. |
| Note Filter / `note_filter` | N → N | min_key 0, max_key 127, min_velocity 0, max_velocity 1, invert false | Passes or rejects notes by MIDI key and normalized velocity window (inverted min > max matches empty window). |
| Velocity Mapper / `velocity_mapper` | N → N | mode Scale, min 0, max 1, curve 0, fixed 0.8 | Scales, shapes, inverts, or fixes incoming note velocity; exact endpoint preservation on min/max. |
| Note Length / `note_length` | N → N | mode Fixed, fixed 480, scale 1, min 60, max 3840 | Fixed mode sets explicit duration including open notes (`duration: None`); Scale and Clamp rewrite finite durations while preserving open notes. |
| Arpeggiator / `arpeggiator` | N → N | mode Up, rate Sixteenth, octaves 1, gate 0.75, swing 0, velocity AsPlayed, latch/legato/continuous phase off, custom [] | Eight modes. Named divisions, ticks and millihertz are separate choices. Preserve zero requests and the original octave count (effective 1–4). Custom mode admits up to 16 offsets. |
| Humanize / `humanize` | N → N | velocity 0.15, gate 0, seed 0 | Separate velocity and duration amounts. Preserve the full unsigned seed, including when displaying or rerolling. |
| Euclidean / `euclidean` | → N | steps 16, pulses 4, rotation 0, step length 240, pitch 60, velocity 80/127 | Generator. No upstream notes required. V1 count controls span 0–64 and pitch spans 0–127. Retain requests above step count. |
| Probability Gate / `probability_gate` | N + threshold → N | probability 1, seed 0 | Wired scalar replaces the threshold at the incoming onset. The stored amount remains available after disconnect. |
| Note LFO / `note_lfo` | → V | Sine, period 960, phase 0, depth 1 | Sine, triangle, saw or square. V1 period control spans 0–61440. |
| Step LFO / `step_lfo` | → V | steps [1,0.5,0.75,0.25], step length 240 | Editable ordered levels, including empty and frozen tables. Active evaluation admits 64 entries. Preserve longer authored tables. |
| Note Envelope / `envelope` | → V | attack 0, decay 480, peak 1, trigger SourceOnset | SourceOnset reads raw notes. StreamOnset reads the final stream and can form feedback. Native scalar preparation currently rejects that trigger. |
| Script / `script` | N + in1…in4 → N | source `out.pitch = note_pitch` | Note-event script. Preserve uncompiled text. Active execution requires successful note-script preparation. The instrument Script editor has different bindings. |
| Delay / Echo / `delay` | N → N | delay 480, repeats 3, feedback 0.6 | Version 2 is structural. Zero or >7680 ticks is dry. Effective echoes top out at 16. Show saved requests separately. |
| Ratchet / `ratchet` | N → N | step length 120, count 4, decay 1 | Subdivide within the gate. Zero spacing or count ≤1 passes through within the admitted range. Count >16 fails preparation. |

## Catalogue and ownership

The [Note Grid catalogue](../../crates/project/src/authoring/presentation/note_grid.rs)
uses the same ModulePresentation, groups, labels, captions and help as DSP cards.
Its 65 entries describe top-level editable fields. Ordered vectors, tagged rates
and the chord selection each count as one field. Delay version is structural.
The [typed presets](../../crates/project/src/authoring/presentation/note_grid/presets.rs)
initialize new nodes. Never overlay them on an existing configuration.
Resolve a loaded configuration with `presentation::note_grid::module`.
Use `stream_input`, `stream_output`, `value_output` and `control_inputs` on
the actual configuration. Presentation order has no project identity.

| Integration step | Existing support | Remaining work |
|---|---|---|
| Module discovery | Add module offers all sixteen Note Grid presets. Cards and Inspector share metadata and ports. | Add browsing by category and tags. |
| Parameter binding | The project tree and canvas share field bindings. Cards include presets, editable offsets, Step LFO drawing and saved Script diagnostics. | Extend diagnostics to unsaved drafts. |
| Graph edits | Create grids, add or remove nodes, draw or disconnect cables, move cards, choose an output and bind patterns. | Add graph management. The [Inspector](../../crates/studio/src/app/roll/inspector/note_fx.rs) binds patterns and notes. |
| Playback | Finite material preparation has tests for all sixteen kinds under specific capabilities. | Check additional chains. [Loop tests](../../crates/studio/src/app/playback/sequence/tests/note_grid.rs) cover live edits. |

## Shared parameter contract

[ModuleSpec](../../crates/studio/src/views/module/spec.rs) supplies the card, Inspector and project
tree with one ordered set of parameter groups and ports. DSP, Note Grid and
[Mod Grid](../../crates/project/src/authoring/presentation/mod_grid.rs) supply
their own metadata and types. Each field carries its path, control, label,
help, value, reset value and display units. A binding addresses the stable
node ID and field path. A hosted Script keeps its own ID.

[GridSource](../../crates/project/src/authoring/parameter_fields/grid.rs)
checks grid-owned paths and decodes edits through the concrete configuration.
A Mod Grid module retains its DSP fields and adds `/grid_seed` for the
wrapper's optional seed. Required project references keep their current
identity on reset. The [grid field register](../../crates/project/src/authoring/parameter_domains/grid.rs)
defines the controls for structured values. Enter seeds as decimal digits
or use Auto for a hosted module. Chord selections accept All or a prefix
count. MIDI channel selections accept Omni or a zero-based request.
The shared exact field type selects the control and encoding. The project
tree uses single-line controls, with a JSON string for multiline Script
source. The card and Inspector share an editable source buffer. Apply checks
the original field before writing. Reload replaces the draft with the
current project value. Card, Inspector and project rows share revision-checked writes. The project tree can edit
grid fields without a canvas. Live dial preview covers instrument patches, channel inserts, returns and master effects.

## Connections and editing gaps

- V1 selects a terminal from the longest chain. V2 stores `NoteGridOutput::Source`
  or a terminal `NodeId`. Source means pass-through. A disconnected processor can
  still be the active head. A generator head ignores seeded input. Draw the
  terminal explicitly and keep off-path nodes editable. Input and output
  markers do not add two more module kinds.
- [Topology analysis](../../crates/project/src/note_grid/analysis.rs) checks
  owners, direction, one writer per input, at most one stream successor,
  terminal validity and cycles. A scalar source can feed multiple destinations.
  Retain `NoteSignal::Value` and `Gate` distinctly on control edges. Gate is
  not a DSP comparator here. A note edge has no named source port. Resolve
  socket indices to `NoteInput::Notes` or `Control(PortKey)` in the adapter.
- The [grid adapter](../../crates/studio/src/views/grid.rs) translates note and modulation
  endpoints into [GraphCanvas](../../crates/studio/src/views/graph.rs) sockets. Both editors
  share [card construction](../../crates/studio/src/views/graph/cards.rs), [ModuleFrame](../../crates/studio/src/views/module_frame.rs)
  and [tool windows](../../crates/studio/src/components/panels.rs) with Patch Editor.
  Note streams and values have their own visual signal types.
- [Grid edits](../../crates/project/src/authoring/operations/grids.rs) allocate
  project identities in the operation batch. Grid positions use the same
  layout writer as DSP nodes. [Pattern properties](../../crates/project/src/authoring/operations/editing.rs)
  bind an existing grid. A connected module or an active output must be
  disconnected or reassigned before removal.
- V1 offers create, duplicate, rename, color, delete, usage counts, and
  make-unique at the binding. Distinguish pattern and individual-note owners.
  Per-note processing precedes pattern processing. Show who will be affected
  before editing a shared graph. Keep unbound, pass-through and inactive distinct.

## Verification and first playable slice

[Native transformation](../../crates/project/src/note_transforms.rs) and
[scalar evaluation](../../crates/project/src/note_controls.rs) have different
capability checks. Loading or analyzing a graph alone proves neither playback
nor fidelity to V1. Relevant regression tests include the following.

- [Workspace tests](../../crates/studio/src/app/tests/grids.rs) exercise card and cable drags,
  topology errors, pattern bindings, history and saving both types of grid.
- [Studio grid tests](../../crates/studio/src/views/module/tests/grids.rs) mount all sixteen Note
  Grid types, the five grid-specific Mod Grid types and a hosted DSP module.
  They check field addresses, reset, invalid edits, history and native reload.
- V1 import (`pertylizer@3363410e:crates/synth_v1_import/tests/project_note_graphs.rs`) checks all twelve
  kinds, terminal selection, control roles, descriptions and positions.
- [Rack tests](../../crates/project/tests/chord_selection.rs) verify that Chord then
  Quantize gives pitch 60, and reversing them gives 61 in the test fixture.
- [Document tests](../../crates/project/tests/document/main.rs) cover layout ownership,
  explicit output, topology refusals, sequences, seeded gates, controls, Script,
  generator behavior, timing and nested note and pattern scopes.

Use the [two bundled playback labs](../../crates/studio/README.md#note-grid-and-mod-grid) for
the [Studio walkthrough](NEXT.md#note-grid). The [transport tests](../../crates/studio/src/app/tests/audition_ui/note_labs.rs)
exercise the Patterns link, Play and Stop, and the original archives’ refusal
messages. The [streaming tests](../../crates/studio/src/app/tests/grids/playback.rs) compare
rendered samples for Ratchet and Chord → Arpeggiator across parameter and
cable edits, undo, redo and native reload. The
[written-out tests](../../crates/studio/src/app/tests/grids/written_out.rs) play
all twelve types against the same notes entered without a graph and require
identical samples. They also cover cable order, note before pattern graphs, seeds,
the clip's end and refusals. Each comparison starts a new
transport. Live replacement and physical audio output are separate checks.
On 2026-12-25 each note processor was added to a bound graph in `--note-grid-lab`,
chosen as **Output** and played, without audio output. A refusal starts with the
module's card and grid, and a Script error gives the line, column and compiler
message. [grid_refusal.rs](../../crates/render/src/owned_patch/jobs/grid_refusal.rs)
owns these texts for arrangements, pattern loops and WAV export.
The [timeline tests](../../crates/studio/src/app/tests/grids/written_out/timeline.rs)
compare Euclidean, Step LFO, Note LFO, Note Envelope, Script, Arpeggiator, Delay,
Chord, Humanize and Ratchet with written-out notes in repeated and shortened
clips and through a tempo step and a tempo ramp. Every pass starts its grid over. A
note must start inside its pass but may be held past the end. A Probability Gate with
a fixed probability drops the same authored notes in every pass. Humanize repeats
each note's velocity and duration, while a Script that calls `rand()` draws a new
velocity on each pass. An Arpeggiator in hertz keeps its time when the tempo changes.

The [pattern loop tests](../../crates/studio/src/app/tests/grids/written_out/timeline/pattern_loop.rs)
compare three passes and the start of the fourth with written-out notes at 48 kHz.
A step and a ramp both take the tempo from 120 to 60 bpm. Ratchet follows the
tempo, while the 4 Hz Arpeggiator keeps its pulses 250 ms apart to the nearest
tick. Both loops return to the start after exactly 36,000 frames per pass.

Keep [P07-R001](../ROADMAP.md#open-engine-obligations)
open for unverified playback paths, such as other module settings
and other Note Grid processors in pattern loops with tempo changes.

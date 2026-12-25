# Studio workspace plan

Studio experiment plan, 2026-12-13. Inventory baseline `fe299878` on `prototype/studio-global-tools`.
Use the [workspace specification](workspace-spec.md) for UI acceptance cases.
The [workflow order](../ROADMAP.md#view-priorities), capability
dispositions and project contracts retain their existing owners.

Follow the [view priorities](../ROADMAP.md#view-priorities)
across editors. The numbered panel experiments below describe local layout
work. Revisit the Mini Mixer after the missing views have working versions.

## Integration baseline

Use the [pert-ui inventory](pert-ui-integration.md) before designing controls.
[Stage A](ui-foundation.md) separates the shared shell, per-document session,
editor registry and instrument context. Native file workflows and project
history share the Phase 10D service. B addresses object navigation and focus,
C covers windows and layout restoration, and D connects live audio and jobs.
Next test return to a specific note or module, drafts across history changes,
native focus across windows and recovery after a failed layout restore.
A history action that edits a different project or a Back action that changes
a project revision invalidates this design.

## Decision to test

Can one global tool area and independent editors support composing, sound design,
analysis and mixing without losing the target of an edit? Reject this arrangement
if a common workflow requires changing another window's target, if hiding a tool
ends an unrelated operation, or if an editor cannot be recovered with its context.

Try the existing outer layout with a persistent status toolbar and two bottom
groups. Keep one local tool layout where an editor needs panels. Keep rulers,
track headers, keyboard gutters and expression lanes aligned with their editor.
Try opening specialist editors on demand from the object being edited and from
View. Keep the path back to the originating selection. The destinations below
do not imply a permanent row of tabs.

## Patterns and Arrangement panels

Stages 1 and 2 of the 2026-12-18 plan are implemented for evaluation.
Both editors start with Patterns open. Instruments can open below it.
Arrangement accepts pattern drops on empty bars and instrument drops on
track headers. Each drag carries the object identity and project revision
from the press.
The [stage 3 Inspector](inspector-plan.md) is available for evaluation.
[Stage 4 Transform](../../crates/studio/README.md#transform-selected-notes) shares the right edge
with Inspector. Its visual preview and selection belong to each workspace.
[Stage 5 Note List, Occurrences and Ghost Notes](../../crates/studio/README.md#note-list-and-references)
share the lower right group. Note List can also dock at the bottom.
Playback work and identity-preserving Make unique remain separate.

The [panel tests](../../crates/studio/src/app/tests/audition_ui/interval_grid/editor_panels.rs)
cover note identity during playback, independent wheel zoom, resizing, browser
updates, layout reset and restoration. At 900 × 600 and 125% zoom they check
the visible grid area and edit velocity after scrolling. Collapsing Piano Roll
removes its height from the minimum workspace size. The remaining controls
can still require scrolling at that size.

The [workspace specification](workspace-spec.md) covers local tools and
integrated controls. The [Patch Editor](../../crates/studio/src/app/patch.rs) is the reference
for panel handling.

| Stage | Experiment |
|---|---|
| 1. Layout | Give Patterns and Arrangement separate `ToolWindowLayout` instances. Let the Arrangement timeline take the full height when its Piano Roll is collapsed. Restore the split when reopened. |
| 2. Browsers | Open Patterns at the upper left and offer Instruments below it in both views. Show pattern length, usage count and unused patterns. Try dragging a pattern onto the timeline and an instrument onto a track. |
| 3. Inspector | Use the right panel for the selected track, clip, pattern or note. Share the note inspector between both editors. For clips, show linked placements and offer Make unique. |
| 4. Transform | Try Quantize, Humanize, transpose, reverse, time stretching and velocity scaling on selected notes. Check that one undo reverses one application. |
| 5. Note and reference tools | Synchronize Note List with the Piano Roll selection. Use Occurrences to jump to a placement and Ghost Notes to choose reference material and opacity. |
| 6. Mini Mixer | Try volume, pan, mute, solo, sends and a shortcut to Patch Editor in Arrangement. Reuse live Mixer controls and check each meter against its own signal. |

Keep Snap, zoom, Fit, Follow and drawing tools close to the grid. Leave
the overview, ruler, track headers, piano keys and velocity lane aligned
with it. Move detailed values into panels as their controls become available.

For the first trial, select a note in Arrangement during playback, collapse
the roll, switch to Patterns and back, then reopen the roll. Check that
playback continues, the same placement and note remain selected, and each
roll keeps its own viewport. Repeat at 900 × 600 and 125% zoom. Check that
closing and reopening side panels leaves the grid and its controls reachable.

### Ideas for later

These are candidates outside the six stages.

| View | Panel or feature | Possible use |
|---|---|---|
| Patterns | Scale & Chords | Highlight scale tones for a chosen root and build chords. |
| Patterns | Pattern Settings | Edit length, description and preview settings. |
| Arrangement | Tracks | Browse, sort, group and hide tracks. |
| Arrangement | Markers | Jump to song sections such as Intro, Verse and Chorus. |
| Arrangement | Selection | Select clips by pattern, instrument or time range, then move, transpose or unlink them together. |
| Both | Multi-selection inspector | Show shared values and apply relative edits to several notes or clips where supported. |

Check native project support before proposing saved markers, sections,
track groups or per-pattern and per-clip colors. Any format change needs
separate approval.

## Coverage map

The capability ledger (`pertylizer@3363410e:plans/v2/inventories/capabilities.md`) owns disposition.
The GUI audit (`pertylizer@3363410e:plans/v2/reviews/phase-00b-gui-audit.md`) and its
follow-up (`pertylizer@3363410e:plans/v2/reviews/phase-00b-gui-final-coverage.md`) describe V1.
The ranges below group all rows labelled GUI, GUI action, GUI route or GUI workflow
at the baseline. This is a navigation map. A row can include replacements,
removals and several related entry points. It gives no implementation credit.

| Capability IDs | Proposed starting point | What to exercise |
|---|---|---|
| CAP-0031–0039 | Shell and editor families | Cross-check view access, input gating, theme, inspection and accessibility across windows. |
| CAP-0048–0055 | File, Edit, transport and startup | New, open, save as, undo, redo, play and recovery with a text draft in another window. |
| CAP-0511–0518 | Workspace navigation | Reach Start, Mixer, Mod Grid, Note Grid, Patterns, Patch Editor, Samples and Arrangement. |
| CAP-0519–0527 | File commands from the owning editor | Route project, patch, template, sample, log and audio operations back to their original target. |
| CAP-0546–0551 | Start | Use the same commands as File and the instrument browser for recent projects, patches, imports and creation. |
| CAP-0960–0979 | Shell, instrument browser and properties | Instrument lifecycle and voice settings, MIDI, keyboard, panic, project metadata, optimization, warnings, performance and connection status. |
| CAP-0980–0991 | File, Settings and recovery | Distinguish replacing a patch from replacing a document. Exercise unsaved changes, export cancellation and reopen. |
| CAP-0992–1005 | Application services and activity log | Keep autosave, engine feedback, recording, external edits, analysis jobs and errors observable with their views hidden. |
| CAP-1006–1026 | Patch Editor | Cables, signal probes, inline editing, matrix slots, scripts, macros, inserts, monitoring, recording and navigation. |
| CAP-1027–1034 | Patch groups | Nested editing, exposed ports, templates and deletion. |
| CAP-1035–1065 | Transport and Arrangement | Record, loop, overdub, tempo map, sections, track assignment, placements, linking, preview and follow. |
| CAP-1066–1085 | Piano Roll in Patterns and Arrangement | Notes, expression, ornaments, per-note graphs, automation, Mod Grid navigation, step entry and local playback. |
| CAP-1086–1096 | Tracker | Voice columns, note entry, graph and expression cells, automation and keyboard focus. |
| CAP-1097–1102 | Pattern browser | Find, create, duplicate, delete and switch representation for placed and unplaced patterns. |
| CAP-1103–1106 | Pattern Note FX | Bind, clear, make unique, freeze and open the referenced graph. |
| CAP-1107–1113 | Note Grid | Graph library, wiring, processor settings, note scripts and canvas layout. |
| CAP-1114–1119 | Mod Grid | Graph library, global and track scope, assignments, taps, sources, target resolution and profiling. |
| CAP-1120–1131 | Mixer | Track, return and master paths, sends, mute, solo, effects and a route back to instrument inserts. |
| CAP-1132–1141 | Samples | Library, waveform, root note, loops, crop, processing, input monitoring, recording, references and export. |
| CAP-1142–1144 | Start and activity log | Surface warnings, filter, inspect and export a log. |
| CAP-1145–1148 | Analyze instrument | Render controls, A/B reference, display modes, JSON copy and WAV export. |
| CAP-1149–1150 | Legacy implementation review | Follow the removal and replacement dispositions before proposing any corresponding UI. |
| CAP-1229–1233 | Patch, groups and audition | Automatic layout, reparenting, exposed ports and audition from the roll, step entry and tracker. |

Additional checks come from file and service surfaces (CAP-1151–1165), background
lifecycles (CAP-1208–1222), state ownership (`pertylizer@3363410e:plans/v2/inventories/state-ownership.md`),
identities (`pertylizer@3363410e:plans/v2/inventories/identities.md`) and
module readiness (`pertylizer@3363410e:plans/v2/inventories/module-readiness.md`). Review changes since
the V1 audit and new V2 workflows separately. Examples include sample mapping,
tuning, conversion reports and recording takes. The analysis tool inventory
(CAP-0003 and its members) does not imply a GUI for every MCP operation.

## Workflows that could invalidate the design

### Note processing, automation and modulation

1. Place one pattern twice, then open it in Arrangement and Patterns. Change
   velocity, glide and an ornament in one representation. Check the same authored
   note in the other and in Tracker. Keep each view's scroll and zoom independent.
2. Open a pattern's Note FX graph, then the graph referenced by one note. Show
   the binding owner, graph identity and other users. Return to the original note.
   The [pattern](../../crates/project/src/patterns.rs) and [note](../../crates/project/src/notes.rs)
   carry distinct references. Resolve execution and composition against the
   applicable engine contract before promising a processing order.
3. Share a graph between two patterns. Compare editing the shared graph with
   making one binding unique. Check the affected references after undo and reopen.
   Treat freezing as a separate authoring operation. Preview affected events and
   report unsupported or lost results before replacing authored material.
4. From an automation lane, open a Mod Grid writing to its target. Compare
   global and track assignments, relative and absolute targets, and audio taps
   against the [native model](../../crates/project/src/mod_grid.rs). Switch tracks
   and verify which resolved destination is shown. Return to the same lane.
5. For a patch control, distinguish its authored value, automation, matrix
   modulation and any observed value. Test editing with the other views hidden.
   Avoid inventing an effective value when the host cannot observe it.

### Instrument analysis and live observation

Follow the [Analyze delivery plan](../../plans/studio-analyze.md) for A1–A5,
starting with live instrument analysis, Freeze and Hold last note.

Open Analyze from a patch and repeat from a mixer channel with an explicit
instrument source. Try a full editor or independent window for the
V1 comparison workflow (`pertylizer@3363410e:crates/pertylizer/src/gui/analyze.rs`). Keep small live
meters, scopes and spectra available as tools. Keep channel, bus and master
measurements visibly distinct from a rendered test note.

- Capture instrument, document revision, note, velocity, duration, tail, expected
  pitch and signal path with a render. Compare waveform, envelope, pitch, spectrum,
  harmonics and stereo. Pin result A, change cutoff and render B. The keyboard's
  pinned audition instrument and the analysis reference are independent.
- Change selection or project while a job runs. Complete jobs out of order.
  Check that an older result cannot overwrite the current result or be exported
  under a different instrument. Show stale or unavailable data and the source of
  JSON and WAV output. Test cancellation, silence and an unsupported patch.
- For a live probe, identify the tap and pre/post processing point. Remove the
  source while its panel is detached. Check for an unavailable indication and no
  silent retargeting. Measure observation cost separately from rendering a note.

### Sessions, input and window lifetime

- Set a patch instrument, pin keyboard audition, select a different track and
  pattern, then a return bus. Check all targets independently. Delete the pinned
  instrument and undo. Never choose a different target solely by row or name.
- Hold a note while changing cutoff. Test a second input method or a hold control
  because the pointer is captured by the key. Exercise release, cancellation,
  focus loss, window close, project replacement and panic. Verify the audible
  result separately from key highlighting.
- On a host with local detachment enabled, detach Modules, activate Mixer
  and close Modules. Repeat with a detached
  keyboard and a hidden main window. Both host closes pass with pert-ui
  `3129aeb`. The Patch Editor enables independent panel detachment.
  Reopen from the footer or the Patch Editor sidebar button.
- At 1920 × 1080, 1280 × 820 and 900 × 600, try both tools, one and neither.
  Repeat with enlarged UI. Check access to selection, status, panel recovery
  and editor commands. Empty interactive areas or unreachable controls fail.
  Compare a compact layout and temporary editor maximization.
- Save and reopen with detached views, pending edits and an analysis job.
  Distinguish user layout preferences from project data. Decide which geometry
  survives, how to recover off-screen windows and how to identify layouts across
  document remounts before choosing storage. Test stale external edits and
  cancelled replacement. Keep failure reporting available outside the editor.

## Delivery and coverage tracking

The baseline has 9 GUI area rows, 7 actions, 23 routes and 197 workflows.
Count each CAP identifier once even when several rows describe one gesture.
The inventory check (`pertylizer@3363410e:crates/pertylizer-studio/check_workspace_coverage.py`) compares the range table with
the live ledger. Run it with `python3 check_workspace_coverage.py` from this
directory. Investigate additions or changes of meaning before extending ranges.

| Work | Current evidence | Next check and decision point |
|---|---|---|
| Shell and tools | Global keyboard and history, local panels, status toggles and whole tabs run in Studio. | Check hidden parents, focus, density and draft retention before extending detachment. Keep specialist tabs visible for comparison during this trial. Compare opening on demand before choosing a permanent strip. |
| Play a patch | Connection Lab renders A4 with live Cutoff preview and supports Linux ALSA output. | Use Carpenter Pulse Bass. Exercise Hold or keyboard input, change cutoff, release and try an unsupported patch. Follow the [patch walkthrough](NEXT.md#step-1--play-a-patch). |
| Edit with confidence | `edit_with_confidence` verifies drag and cable history, native reopen, stale write refusal and exact A4 samples. | Repeat the [listening check](../../crates/studio/README.md#commands-and-history) on a device. |
| Write a phrase | Patterns edits and loops a native phrase. Note Grid and Mod Grid show examples. | Listen to [Phrase Lab](../../crates/studio/README.md#write-a-phrase) and check edits on the next pass. |
| Arrange a song | Arrangement places native patterns on bound tracks. The embedded Piano Roll edits linked references together. Arrangement playback streams in real time. | Check [Arrangement Lab](../../crates/studio/README.md#arrange-a-song) with two linked bars, one independent copy and a second instrument. Listen across the loop boundary and stop during playback. |
| Mix and export | Mixer supports track volume, pan, mute, solo, master gain and stereo master peaks. | Balance two parts and listen to the export. Inspect sends, taps and stale results before promising analysis. |
| Specialist screens | Samples shows project PCM and editable zone maps. Analyze observes keyboard audition and holds the last note. | Compare rendered A/B snapshots and raw sample audition with a real source before choosing their final presentation. |

### Additional V2 checks

| Starting point | Trial and observable failure |
|---|---|
| Samples → [sample map editor](../../crates/project/src/authoring/sample_map_editor.rs) | Open a zone, navigate to its sample and back. Reorder zones and replace the sample. A silent switch to another zone or lost loop information fails. |
| Instrument → [tuning](../../crates/project/src/tuning.rs) | Compare a project default and an explicit selection. Verify expected pitch in analysis without assuming a note number alone determines frequency. |
| Armed track → [recording takes](../../docs/specs/spec-recording-takes-and-commit.md) | Change focus during a loop, inspect a take and retry a failed commit. A duplicate take, silent loss or changed recording destination fails. |
| Open → conversion report | Load an example with omissions. Locate conversion differences before saving. Keep native rejection separate from legacy conversion and retain access to warnings. |
| External changes → editing session | Change a parameter with a draft open in a detached editor. Confirm that a stale write cannot replace the newer revision. Check the activity log with the editor hidden. |
| Mixer → Analyze | Compare an instrument, a track contribution, a return and the master. An ambiguous source, stale result presented as current or fabricated meter fails. |

### Review sequence

Use the [targeted Rust gate](../../docs/workflow/gates.md#gate-selection)
for `pertylizer-studio` and the named
[checks](workspace-spec.md#verification-and-release-limits) for focused iteration.
Compare the same example with both bottom panels, either and neither. Repeat in
a native secondary window and on a single display. If a target is lost, record
the origin, destination, input, window state and expected target before changing
the navigation model. The hidden-owner close, initial F10 and remount checks now have Studio
regression tests. A direct redock request still requires a visible owner.
A Linux Wayland probe on 2026-12-14 detached Patch Editor, disabled the
primary of two Mutter virtual displays and closed the secondary window.
The original editor returned to the remaining Studio window.

## Maintaining the plan

For each upcoming workflow, look up individual ledger entries, including their
disposition and dependencies. Record the entry point, editing target, return
path, observable acceptance case and gaps in that slice's work. A static preview
does not demonstrate editing or playback. Keep unresolved cases visible.

Start with the shell, target selection and audition checks as part of playing
a patch. Test graph navigation and analysis before fixing a permanent tab list.
Use the V2 process (`pertylizer@3363410e:plans/v2/PROCESS.md`) when a durable decision or
normative contract becomes necessary. No new storage or protocol is proposed here.

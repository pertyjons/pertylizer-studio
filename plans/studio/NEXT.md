# Studio work

Follow the [view priorities](../ROADMAP.md#view-priorities)
for implementation order. This file tracks active work.

The trials dated 2026-12-25 below used `--mcp-ui` in lab windows of 1280 × 820.
They read the screen and the audio status. They do not replace listening,
physical input or save and reopen, which a lab window refuses.

## Start

[Start](../../crates/studio/README.md#start) has panels for the project's instruments and
details. No bottom panel is planned, because the global tools are already there. Next:

1. Recent projects above Instruments. Studio does not remember opened files yet. Keep the list
   in a user file beside `appearance.json`, with a summary of each project so that **Details**
   can describe one without opening its archive.
2. Recovery offers and **New project** on the page. Recovery is only in the File menu, and there
   is no New project.
3. The bundled examples, and opening on Start when no project is given.

Instruments from other projects need preset import first. Studio only exports presets.

## Tracker

Record works over a pattern loop: count-in, metronome, separate passes, Overdub or
Replace, snap, listening before Apply, and one undo step. See
[Record over a loop](../../crates/studio/README.md#record-over-a-loop) for use and
[T5](tracker-plan.md#t5-live-record-and-overdub) for what is still open: listening
on hardware, physical timing (ADR-0022) and the capacity of the live event path
(ADR-0054). MIDI input is not connected, so there is no pedal to record.

On 2026-12-25 step chords, Shift ranges, pitch steps and undo worked in Patterns
and Arrangement. Voice folding, Backslash, hexadecimal entry, Delete and
cancelling a chord with Escape or lost focus were tried in Patterns, seek and
Follow in Arrangement. In [Tracker Lab](../../crates/studio/README.md#tracker), still check
physical input, narrow windows and the sound of keys played over a loop.

On 2026-12-28 every command code, column copy, ornaments, Note Grid binding, undo,
and save and reopen worked in hidden windows of 1000 × 700 and 1400 × 1000, without audio
output. The view scrolls to keep the minimap away from the column with the cursor. In an editor
that fits a single voice it still covers **Cmd**.

On 2026-12-28 lanes as columns and **All tracks** worked in hidden windows of 1000 × 700 up to
1600 × 1300, without audio output: typing, a block over rows, column copy, step entry in the
selected clip, Delete, a Transform preview, undo, playback and going back to one pattern. Still check
them by hand and with sound, and:

- **All tracks** shows no automation lanes and no minimap.
- With a panel open beside it, **Rows**, **Hex** and **Compact** are in the overflow menu.
- A lane whose slot is unbound in a clip stops the whole arrangement. Studio says which clip.

Run `cargo test -p pertylizer-studio --bin pertylizer-studio document::tests::loop_take::`
for the mounted exact-source rehearsal, and with `app::record::` or
`app::playback::capture::` for recording in Studio.

## Note Grid

Use the [bundled playback labs](../../crates/studio/README.md#note-grid-and-mod-grid). Keep
Phrase Lab available for starting an empty pattern. Check editing and
playback separately against the [Core prerequisites](../ROADMAP.md#open-engine-obligations).
A playback refusal does not establish support for the original graph.

On 2026-12-25 **03 Ratchet pulse** in `--note-grid-lab` opened its bound graph,
and the arrangement played bar 5. Disconnecting Humanize → Ratchet and changing
the count could each be undone and redone, and the count was still there after
returning to Patterns and reopening the binding. An unbound pattern reports that
it has no note processing. The removed cable could be drawn again by hand. Still
save and reopen the project in an ordinary window and check the binding,
connection and value.

All twelve module types are covered by
[playback tests](note-grid.md#verification-and-first-playable-slice), and a
refused module is named in the status bar with its reason.

A long **Step LFO** sequence makes its card wider than the window, so its output
socket is out of reach without panning or **Fit**.

## Mod Grid

The first interaction connects a source to a target, shows which track or project
the assignment concerns and lets it be heard in the arrangement.

Done on 2026-12-25:

- [Playback tests](../../crates/studio/src/app/tests/grids/modulated.rs) compare every
  playable source, the mix targets, both scopes and the audio tap positions with
  a known result. How far patch, effect and return targets move is not measured.
- A grid that cannot play names its module and the reason.
- Euclidean, Random Gates, Turing and Kinetic play. The renderer used to refuse
  them when connected to a target. They are read one quantum of 64 frames late, as
  they are inside a patch.
- In a lab window an LFO was added, connected to the master volume by mouse and
  played in the arrangement. A target on a track that shares its instrument, a
  track target in a global grid and a key press were each refused with their reason.
- **Scope** in the toolbar switches between Global and any number of instrument
  tracks. Each choice is one undo step and the grid stays open.
- Targets and audio taps are chosen by name on the card and in the Inspector. The
  renderer says which of them play, and
  [tests](../../crates/studio/src/app/tests/grids/choices.rs) compare every answer
  with a compiled song, including patch modules, effects, returns, Scripts, shared
  instruments and a track without clips.
- A target names the tracks that it is heard on and opens their strips in the Mixer,
  which scrolls to them. A return opens its own strip.
- **Add module** offers Euclidean, Random Gates, Turing and Kinetic beside LFO, with the
  defaults that a patch gives them. A test renders each one from every output.

On 2026-12-26 `--mod-grid-lab` was added, with one instrument for each track. A
[test](../../crates/studio/src/app/tests/grids/playback.rs) hears each of its three grids
in the arrangement. In its window, browsing the grids, changing a macro with undo and
redo, cutting a cable and drawing it again, switching to Global and following the link to
the Mixer worked. A **This track** target in a global grid and a pattern loop were refused
with their reason. In Analyze the master stayed below −18 dBTP without clipped samples in
the last two bars. It cannot yet show
[what the grids change](../studio-analyze.md#gaps-found-with-the-mod-grid-lab--2026-12-26).
Still listen to it, use physical input, and save and reopen in an ordinary window.

The trial also showed cards stacked below the window and new modules on top of others.
Since then all three module canvases open cards without saved positions along the signal
flow, place new modules on free space and have **Auto arrange** and **Fit**. See
[Patch navigation](../../crates/studio/README.md#patch-navigation). Cards snap to the
canvas grid and keep a cell between them.

The same day **Add module** got the Envelope Follower. Until then no grid could play one:
the renderer refused every cable to its input, also from an **Audio Tap**. It now hears
the audio behind the tap.

No further building step is planned here. Open questions:

- Tracks that share an instrument also share one mix stage, so a grid cannot move
  one of them. Chrome & Graph Teaching Demo is refused for this reason. Investigate
  why the engine is built this way before changing it.
- Pattern loops and playing a single instrument are refused while a project has a
  Mod Grid, except for a lone macro on the master volume.

## Layout backlog

On 2026-12-25 the [Patterns and Arrangement panels](workspace-plan.md#patterns-and-arrangement-panels)
worked in `--arrangement-lab`: dragging patterns onto bars and an instrument onto
a track header, with undo, clip length in the [Inspector](../../crates/studio/README.md#patterns-and-arrangement-inspector),
pinning, ghost notes and the jump from Occurrences. In Patterns, so did
[transforms](../../crates/studio/README.md#transform-selected-notes) and sorting, editing, filtering and
docking the [Note List](../../crates/studio/README.md#note-list-and-references).

Still edit a track and a chord in the Inspector, and try Transform and Note List
in Arrangement. Cancel a mouse drag with Escape. Check the
[Studio-only scope](inspector-plan.md) before extending the available fields.

The bottom stripe is empty in Patterns until a panel is docked there. Consider
showing the editor's hint line in it, in Patterns and Arrangement, to give the
notes one more row of height.

## UI tooling alongside audio work

The [oscillator pilot](../../plans/ui-tooling/README.md) runs locally on
the locked framework. The generated checks cover all 16 oscillator
fields. The [component gallery](../../crates/studio/README.md#component-gallery) uses the
reproducible V2 fixtures. The [visual check](../../crates/studio/README.md#visual-regression-check)
covers four cards and the resize matrix. Run the [UI review](../../crates/studio/README.md#ui-review)
for replay, geometry and visual evidence. The separate
[parameter checks](../../crates/studio/README.md#parameter-coverage) exercise all 558 native
fields on isolated outline rows and 557 on cards. The compact layout check covers transport
overflow and keyboard actions in windows from 900 × 600 at 125% zoom. On 2026-12-16 Modules reopened after closing it with Mixer
active and Keyboard reopened with a working Hold toggle after closing it
with the main window minimized (GNOME Wayland, `649352f3`). Next check
manually adjusted panel splits when the workspace design stabilizes. Keep
[MCP service design](../../plans/mcp/README.md) separate from the local tests.

## Step 1 — play a patch

D1.1 renders a selected instrument to PCM without a device or arrangement.
See [the CLI](../../crates/studio/README.md#preview-an-instrument) and [D1 checks](audition-plan.md).
D1.2 connects the keyboard to a document-owned background renderer. Verify
Hold, Panic, release and cancellation in [Connection Lab](../../crates/studio/README.md#preview-an-instrument).
The footer reports signal and refusal.

D1.3 applies eligible filter cutoff edits to the held voice and its release
tail, including undo, redo and MCP edits. Other project changes stop preview.
D1.4 adds Linux ALSA playback with the workspace cpal and ringbuf dependencies.
Check the [device tests](audition-plan.md#d14--connect-a-device-after-the-headless-checks)
and listen to a held saw patch with a cutoff sweep and envelope release before
accepting the demonstration. Other backends still need a shutdown review.

D1.5 previews Cutoff while dragging. Listen before releasing the dial,
cancel with Escape, then check one-step undo after a completed drag. On
2026-12-25 the completed drag changed the held voice as one undo step, and
removing the cable stopped it. Listening and Escape remain.

## Step 2 — edit with confidence

Run `cargo test -p pertylizer-studio edit_with_confidence` for the device-free
Connection Lab demonstration. It drives a multi-move Cutoff drag, keyboard
undo and redo, cable removal and restoration, then File → Save and Open.
It compares the entire native document and the first 4096 rendered A4 samples
before and after reopening. The new session starts clean with empty history
and rejects a write from the previous session. The separate
`native_edits_reload_exactly_and_stale_or_invalid_writes_do_not_publish`
test covers a competing save from another document.

For the [listening check](../../crates/studio/README.md#commands-and-history), use the same
audio device and sample rate across both runs. Physical playback remains
a manual check.

## Step 3 — write a phrase

[Phrase Lab](../../crates/studio/README.md#write-a-phrase) opens with a playable saw. The Patterns
tab edits one native bar through project operations. Run
`cargo test -p pertylizer-studio piano_roll` for pointer edits, history, file
reopen, loop replacement and rendered pitch and gate checks. Listen through
a physical device before accepting the demonstration.

## Step 4 — arrange a song

[Arrangement Lab](../../crates/studio/README.md#arrange-a-song) uses two instrument tracks and a
shared Piano Roll. Run `cargo test -p pertylizer-studio arrange_two` to place
links and an independent copy, check undo and redo, edit the original, compare
the first note of each rendered bar and reopen the saved song.

D4.1 adds arrangement playback. The same test compares every stereo sample
against the WAV payload. Run `cargo test -p pertylizer-studio arrangement_transport`
to check empty input, position wrap, natural completion, Stop, Panic and
undo during playback. Listen on Linux and compare the loop boundary with
the end of the exported audio before accepting device playback.

## Step 5 — mix and export

[Mix and export](../../crates/studio/README.md#mix-and-export) covers track volume, pan, mute,
solo and master gain. Run `cargo test -p pertylizer-studio --bin pertylizer-studio audition_ui::mixer`
for gestures, history, track changes, master peaks and WAV output. Listen
to both parts together and compare with the export before accepting D5.
On 2026-12-25 volume, pan, mute, solo and master gain changed the master peaks as
expected. See [Mixer backlog](#mixer-backlog) for the track meters.

Keep the listening checks above open alongside view development.

## Mixer backlog

[Mixer 2.0](mixer-2.md) is completed since 2026-12-28. M1 adds arrangement strip
meters. The
[paired performance trials](mixer-2.md#paired-performance-trials--2026-12-28)
passed on 2026-12-28 through a virtual output. The
[faults found in review](mixer-2.md#faults-found-in-review-and-repaired--2026-12-28)
are repaired.

Still to be checked by ear on hardware, with a song playing:

- Edit, mute and undo during playback. The sound must match the project after each.
- Compare the strip and master meters with what is heard, also on a loud passage.
- Mute a track while a Mod Grid LFO moves another. The LFO must not start over.
- Change the effects of a track, a return and the master from the inspector.

M2 adds send knobs and a Master inspector page. M3 shares the controls
with [Mini Mixer](../../crates/studio/README.md#mini-mixer-in-arrangement).
Run the Studio binary test filter `mixer` for gestures, interruption,
file reopening, reordered meter identities and raw PCM comparisons.
See the [walkthrough](mixer-2.md#verification-record) for window checks.

Since 2026-12-28 the inspector edits the effects of a return, a track's
instrument and the master, and a strip lists the Mod Grids that target it. Run the
test filters `mixer::chain`, `audition_ui::mixer` and `grids::picker`. Still open are
a bypass switch, which needs a format change, an external sidechain on returns and
the master, chain presets, and live preview of a send level.

## UI foundation

[Stage A](ui-foundation.md) organizes the document session and editor area.
B and C add project navigation, detached focus, panel recovery and compact
layout checks. See [verification](workspace-spec.md#verification-and-release-limits).
D starts with the [audible patch demonstration](audition-plan.md).

## Workspace integration — 2026-12-21

Studio uses the root workspace and pert-ui, extras and test-only Noto 0.3.212 at `68b0c497`. Run the checks
below from this crate's directory. Check the [integration inventory](pert-ui-integration.md)
and the pinned public API before introducing any generic widget.

Sharing the lockfile with pert-ui updates dependencies used by V1, including
Unicode segmentation 1.14, ICU 2.4 and yoke 0.8.4. The standalone sample map
editor probe tracks the same unicode-segmentation, yoke and yoke-derive
versions because `crate_boundary` compares its resolved packages with the
workspace. Studio adds no V1 application dependency on pert-ui.

Studio uses these pert-ui primitives: rounded card
header/footer fills with `clip_children_shape`, `Painter::fill_line` for
pixel-snapped dividers and graph grid lines, `Painter::focus_ring` and
`Painter::field_frame` on custom controls, `Shadow::POPUP` on the cable
drag hint, read-only parameter semantics on `ProgressiveKnob`, live
`MetricRole::ControlHeight` row heights on control trees, and an 18-point
caption row so `port-links` clears advisory `SmallHitArea` at default canvas
zoom. See the [README](../../crates/studio/README.md) for running, MCP use and the interaction
walkthrough, and the [parameter consistency plan](parameter-consistency-plan.md)
for the field register and its playback evidence.

## Current state

Every module card and tree row is built from the V2 field register by
`src/views/module`, through one edit path. The register's `default_value`
column is filled and tested against the creation presets and the catalogue
constructors. Control Lab is gone; its Script and canvas tests run on project
documents.

The tables under `synth_project_v2::authoring::presentation` describe all 73
registered types and Script: name, category, groups, labels, captions and
descriptions. Each registered field has exactly one text. Limits, units and
defaults stay in the register. Cards take their headings, category colors and
footer from there, and an advanced group opens when a field differs from its
default. Texts describe what V2 does. Where the renderer accepts a single value,
such as an envelope curve of zero, they make no claim about other values.

`presentation::ports` names and describes the 202 sockets of the 53 types that
have any. A test holds the table to the V1 catalogue, the voice metadata and the
owned-patch renderer's port map; an input that modulates a field names it.
Insert effects without sockets run in chain order, and Script binds its sources
in its text, so neither has entries. Cards draw every declared socket with its
short name, and keep a socket for a cable whose name the type does not declare.
Each socket has a tree row with its cables beneath it. Selecting either traces
the cables on the canvas, and a field with a connected modulation input links
to that socket, as Cutoff and Amplifier Level do on the Stockholm bass.

`src/views/module/editor` registers editors that show several fields as one
picture: waveform buttons for Oscillator, LFO and Sub oscillator, an ADSR graph
for Envelope, faders for Mixer and a segment graph for MSEG. An editor reads the
same bound parameters as the dials, so either moves the other. Mixer strips
use extras Fader with the remote binding shared by the tree. A graph gesture
previews locally and sends every field it changed as one atomic document edit,
which is refused if the document changed after the gesture began; the axis
holds still during a drag so a handle stays under the pointer. Between updates
and through a drag an editor holds the document's own types, such as
`AuthoredSeconds`, `UnitValue`, `CurveShape` and `MsegSegmentSlot`; it converts
at the dials' plain pert-ui numbers and reports a value outside a type rather
than replacing it. Waveform buttons replace the card's list and faders replace
the level table; every field keeps its tree row. The ADSR graph draws Attack,
Decay and Release with V2's ADR-0105 power-curve law, offers hollow bend handles
for their curves, and reflects `time_scale` in its total duration readout. MSEG
draws the same segment power curves used by its native playback kernel.

Card sections are pert-ui `Grid::equal` grids whose columns touch, with 4 points
between rows. The column minimum follows control height with room for
captions. Dials use the extras sizes of 32, 40 and 48 points by density. A whole number with at most 128
values is a stepped `Knob`; registers, masks and seeds keep the stepper. A
card's tooltip gives the field's description and travel; the Parameters row
keeps the native range and playback evidence. Card width follows from the cells
and the socket names; no module has needed a width of its own. The MCP endpoint
receives requests through a `Runtime::mailbox`, so a request wakes the
application even with every window hidden.

A Mod Matrix card lists its routes (`views/module/routes.rs`): the slots that
hold a route and the first free one, each with source and destination
dropdowns over its graph (pert-ui grouped choices: a heading per module, plus
Macros, in the card and the tree rows alike), an amount dial, an On switch, a remove button and a status that
says whether the owned-patch path plays the route. The slot fields keep their
tree rows. Cable drags and **Connections** create direct cables only. Use
the card to assign a matrix route explicitly. Routes
mark their source sockets and destination dials through a signal that the
matrices' slot fields update, so the marks follow every edit. A route's eye
button selects its matrix and outlines the cards it joins.

The Script editor (`views/module/script_editor.rs`, `src/script.rs`) is a tool
window that **Edit source** on a root Script's card opens. It compiles the
draft as it is typed and lists one binding row per module reference, with
a grouped dropdown over the graph's outputs and dial fields and a name-based
proposal for an unbound one, offered only when the dropdown holds the same
target. A draft whose parameter range is not finite or does not hold its
default is refused, as the document refuses it. **Apply** writes `SetScriptSource` (reserving
newly declared names) and the new `SetScriptBindings` as one edit, then reads
the Script again; **Revert** only reads it again. **Add module** offers a
control Script with a starter source.

LFO Rate has Studio's own progressive dial (`components/progressive.rs`): a
fixed logarithmic scale from 0.01 Hz to 1 kHz with a track that widens along the
turn and turns to the warning colour from 20 Hz. A typed rate outside the scale
keeps its value; the pointer rests at the nearer end with a dot beyond it. The
`PROGRESSIVE` list in `field.rs` names each such field with its scale and warm
value. The native format accepts every finite rate; a hard upper limit would be
a format change and needs approval.

## Open work

- **Mod Matrix follow-ups.** Under ADR-0104 Stage 8, direct LFO → Filter
  `cutoff_cv`/`res_cv` cables and all Stage 8 Mod Matrix sources (executable
  control signals, all six macros, physical parameter layers, and hosted Control
  Scripts) and destinations (filter, oscillator, amplifier, LFO, envelope,
  sampler, and Script parameters on active nodes) are now reflected as playable
  in Studio. A hosted Script in a slot still shows as a route that only its
  Script removes.
- **Script editor follow-ups.** A Script hosted in a Mod Matrix slot has no
  editor. Bindings offer native outputs and dial fields only: not another
  Script's parameters, constants or audio-signal targets, and a parameter is
  bound at its normalized base value. The menus show the graph as the editor
  opened it; **Revert** reads it again. Studio does not yet show what a
  compiled Script computes. `SetScriptBindings` checks only that a target node
  is in the Script's graph, not that its port or field exists; a stricter check
  must use the converter's key scheme (`seg3_time`, `slot_1_amount`) and a port
  table for every type.
- **Envelope curves and time scale.** Completed in ADR-0104 Stage 4 (ADR-0105):
  V2's voice envelope plays `attack_curve`, `decay_curve`, `release_curve`, and
  `time_scale`, and Studio's ADSR graph draws and edits the power curves
  directly with hollow bend handles and shows the scaled duration. The remaining
  general task is marking fields whose values the owned-patch path still refuses
  (such as `sampler/direction = PingPong`).
- **Optional dial work.** Other open-ended times (envelope and MSEG times,
  glide, delay) could join `PROGRESSIVE`.
- **Real-time structural live reload.** Arrangement playback streams live
  parameter, drag-preview, and mixer edits on the audio thread (`ed21933c`,
  `8c29b7a6`), while topology, module, cable, and note edits still require
  recompiling/restarting playback. Wiring state-preserving plan replacement
  with crossfaded reload into Studio remains open.
- **Render budgets.** [Settings → Audio](settings-plan.md) controls Linux
  output device, sample rate and period. Exposing Core V2
  admission budgets (such as voice and `max_observation_taps` limits) remains
  open alongside the existing adaptive render-ahead and CPU advisory.
- **Note Inspector follow-ups.** Every note expression and ornament is editable in Note
  Inspector, and Note Grids are bound there. Pattern loops play expression, ornaments,
  automatic lengths and Note Grids as the arrangement does. Record still needs plain notes. See the
  [T6–T7 delivery](tracker-plan.md#t6t7-delivery). `Make unique` for existing
  placements remains open. See
  [inspector-plan.md](inspector-plan.md).
- **Not connected.** Help → About and
  the module kebab menu's settings. The [workspace plan](workspace-plan.md)
  distinguishes layout previews from connected workflows.
- **Per-field acceptance.** Steps 4 and 5 of the parameter consistency plan
  close fields one at a time; no field is recorded as closed.

## Deferred ideas

- **2D audio visualization API** (unscheduled). Explore a small drawing API
  after [Analyze](../ROADMAP.md#view-priorities) works with real
  audio. Look for shared time, frequency and dB scales, overlays and drawing
  routines that module and instrument views could reuse.

## User's chosen UI direction

- Follow the [workspace specification](workspace-spec.md) for the Studio trial.
  Patterns hosts the Piano Roll. The specialist tab list remains experimental.
- The first row contains File, Edit, View, Settings and Help without branding.
- Second row: inline Play, Stop and Record buttons, navigation history, inline BPM,
  time signature, song position and audio status. Keep those extra readouts.
- Third row: the view tabs.
- Modules have a title bar with the name and room for status/actions, a kebab
  menu at the far right of the title bar, and a separate bottom status row.
- Module dragging starts on the title area, excluding its actions. Content and
  menu interaction must not move the module.

## Checks

`cargo test --locked` runs Studio's tests. `cargo test --locked contact_sheet --
--ignored` with `STUDIO_SHEET` set to a directory writes the legacy card sheets except the sampler;
set `STUDIO_LIGHT` for the light theme. Regenerate the preview with
`cargo run --locked -- --capture preview.png`. Follow the [Studio handoff rules](../../crates/studio/CLAUDE.md#pert-ui-wishlist)
for pert-ui findings, including the UI tooling plan exception.

## Automation

Track and pattern lanes have a curve editor in Arrangement and Patterns. See
[Automate a parameter](../../crates/studio/README.md#automate-a-parameter) for use and
limits. What the other crates lack is explained in the panel. Module lanes of patterns use
the node slots of [ADR-0113](../../docs/decisions/ADR-0113-node-slots-of-patterns.md).

- [Agreement tests](../../crates/studio/src/app/curves/targets/tests.rs) compare every
  offered or refused target with a compiled song, for tracks and for patterns.
- [Panel tests](../../crates/studio/src/app/tests/audition_ui/interval_grid/automation.rs)
  draw lanes by pointer and keyboard and compare exported audio.

Still to try by hand: listening during playback, physical input, and save and reopen.

Needs work outside Studio, each to be discussed first:

1. Public native units for a normalized value, so a cutoff can read in Hz.
2. Loop preview of patterns with lanes.
3. Pitch automation in the renderer.
4. Operations that create and remove automation clips.

Within Studio: lanes of the project for returns and the master, automation tracks, the
lanes of existing automation clips, selecting several points, and one zoom for the
timeline and the curve.

## Sample Map and Instrument Map

[Play a map](../../crates/studio/README.md#play-a-map) covers Key Map and
the first 4 × 4 Drum Pads view. Both use a shared key, velocity and audition
target. On 2026-12-26 UI MCP selected all 128 keys in the eight banks
without changing the project revision. In a lab copy of Echoing all nine
bound instruments produced audio on C4 through a virtual 48 kHz PipeWire
output. Playback reported no missing frames or slow blocks. For spliffclap2,
velocities 1 and 0.4 gave different instrument peaks and identical source
peaks. After halving zone gain, Analyze measured a 6.02 dB drop. Undo,
redo and save/reopen preserved the expected values. Check physical playback
and shared maps by hand. Still to explore are moving slices by drag and drop
and simultaneous pad hits.

Explore an Instrument Map that targets whole patches for keyboard splits,
velocity layers and drum kits. Review playback routing and project storage
before implementation. Sample Map zones currently reference samples only.

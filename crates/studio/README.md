# Pertylizer Studio

Studio is the workspace application for developing V2 musical workflows.
Run it separately from the shipping Pertylizer executable.
The [Studio workflow order](../../plans/ROADMAP.md#view-priorities)
defines the milestones and the product decision after the first exported song.
See [NEXT.md](../../plans/studio/NEXT.md) for the keyboard and editing workflows and current implementation notes.

## MIDI input

On Linux, open **Settings → Audio** and choose an input under **MIDI input**.
The list shows the ALSA ports by address and name. It is read when the tab opens
and by **Refresh inputs**. The choice applies at once. Enable audio
and play the keyboard target or the instrument of a running pattern loop.
The input follows the instrument's channel selection. Check the activity
line for filtering or disabled output. Choose **None** to disconnect and release
MIDI keys. Connections last until then, device loss or exit.
Outside Record, sustain holds released keys on their input channel. Reset
Controllers lifts the pedal. All Notes Off respects sustain. All Sound Off
releases even sustained keys, with the instrument’s normal release tail.
Pitch bend spans two semitones each way. In a script, use `mod_wheel`,
`aftertouch` and `pitch_bend` for instrument-wide control, or `poly_at` for
pressure on one key and channel. Connect a **MIDI CC** module in a
[Mod Grid](#note-grid-and-mod-grid) to give another knob something to move. It follows a MIDI
keyboard, also in a pattern loop. A key held on the screen does not hear it.
**Reset MIDI** reconnects the current port and clears its keys and controls. Release keys and
pedal first.
Record captures notes and velocity on the instrument channels selected at
arming. A pedal press, wheel movement or other controller data during
recording blocks Apply. Stop recording before changing ports. If the device
disappears, review the incomplete take before applying or discarding it.

## UI foundation

The [UI foundation](../../plans/studio/ui-foundation.md) describes the shell, editor
registry, project replacement and audition selection.

## UI review

From the repository root, run the local review with Python 3.9+ and Pillow.

```sh
python3 -B scripts/ui/check_ui.py
```

Open the printed `index.html`. Keep its whole directory when moving it.
The report links the gallery, test log, parameter inventory, layout measurements,
revision, lockfile and obstruction evidence. A failed test or comparison exits
nonzero. For changed images, inspect the reference, actual and difference
links. See [visual review](#visual-regression-check) for the update procedure.
Run the report and comparator unit tests with
`python3 -B -m unittest discover -s scripts/ui -p 'test_check_*.py'`.

The report uses a synthetic Connection Lab. For a focused replay run
`cargo test --locked -p pertylizer-studio ui_pilot::replay:: -- --nocapture`.
The [gesture sequences](src/app/tests/ui_pilot/replay.rs) require the primary
window and resolve targets from the mounted controls before each action.
The [input helpers](src/app/tests/ui_pilot/input.rs) reject stale geometry
and a blocking command palette. Each of three workflows runs twice. The
report links the planned and executed steps, target geometry and a snapshot
for each interruption. The blocked edit and interrupted drag must stop
before the next step. A separate edit must then reach 512.5 Hz. Replay
uses built-in actions and values only.

[Layout checks](src/app/tests/ui_pilot/layout.rs) cover both themes, three sizes
and two zoom levels. Each view checks the oscillator dial row, selected
controls and framework validation. Reported text shortening appears as a note.
These layout checks do not measure every wrapped label.

### Parameter coverage

Choose **Field results** and filter by module, label or path. The checkbox
shows failed or skipped checks, fixed values and controls present on only
one surface. The links to Parameters and Interaction data separate the
descriptor inventory from this run's observations. The inventory's
`pilot_scope` refers to the oscillator in the full workspace.

Run the [isolated field tests](src/views/module/tests/sweep.rs) directly with
`cargo test --locked -p pertylizer-studio tests::sweep:: -- --nocapture`.
Set `STUDIO_UI_EVIDENCE` to an existing directory to keep the result JSON.
Each test fixture mounts a module card and its outline rows. Each editable
field gets a change through the row and through the card.
Both edits start at the initial value. The controls may choose different
valid values, for example stepping a waveform versus choosing from a list.
The test checks the native value, both presentations, sibling parameters
and the project after undo, redo and a final undo. It explicitly refreshes
the isolated controls after history changes.

Script results cover two
editable root declarations and one fixed declaration. Hosted scripts,
exhaustive combinations, physical pointer reachability and application
history shortcuts across every module remain outside this check. The
oscillator pilot separately tests application history shortcuts.

## Component gallery

Browse isolated module cards and compare Connection Lab captures without a
running Studio process. Generate the offline gallery from the workspace root.

```sh
mkdir -p target
STUDIO_GALLERY="$PWD/target" cargo test --locked -p pertylizer-studio --bin pertylizer-studio tests::gallery::export -- --ignored --nocapture
```

Open `index.html` in the printed directory. Keep the PNG files beside it.
Search by module, label or field path, filter by category and choose Compare
for light and dark screenshots. Use Workspace to compare 100% and 125% zoom.
Open a capture at its original size to judge pixels. The adjacent
`gallery.json` contains the synthetic fixture values and image dimensions.
No project files, audio device, MCP connection or web server are needed.

The controls in the pictures are static. Isolated cards use illustrative
socket indicators. Their native values and defaults can differ. The fixture
for the sampler includes a generated asset. The modulation matrix has two
authored routes, and the Script card shows two declared parameters. See
[UI tooling](../../plans/ui-tooling/README.md) for coverage and limitations.

## Visual regression check

Run from the repository root with Python 3.9+ and Pillow. This local check
uses pert-ui's CPU renderer, bundled fonts and display scale 1.
Review the [references](visual/) on Linux x86-64.

```sh
python3 -B scripts/ui/check_visual.py
python3 -B -m unittest discover -s scripts/ui -p test_check_visual.py
```

The first command runs the gallery tests and exports a new gallery under
`target/studio-visual-*`. It compares the oscillator, sampler, modulation
matrix and Script cards and all six window configurations in both themes.
A failed capture, missing reference, size change or single changed RGBA
channel fails the run. The ordinary Rust suite checks scroll geometry
without Pillow. The second command tests the comparison itself.

Read `capture.log` for render failures or `report.txt` for differences.
Open the generated gallery and compare the affected image with its
`expected-*.png`. For equal sizes, white in `diff-*.png` marks changed
pixels. Bounds exclude the right and bottom edges. The run also saves
the lockfile and Git revision. For local changes to Rust sources, Cargo
manifests, Studio sources, reference images and the checker, it records
paths and SHA-256 digests or deletion markers. Keep the worktree stable
during the run.

For an intended change, inspect both themes at original size, explain
the change in review, copy only the affected PNGs into `visual/` and
rerun the check. The checker never updates references. Matching images
can preserve known defects. The current window references include
joined tabs, the patch toolbar and a bottom tool stripe above the
status and zoom controls. Card and window references use Pertylizer Font
1.430 and the current pert-ui control spacing.

Every editor tab except Start and Project parameters has its own toolbar.
The selected object comes first, then edits and display switches, with links
to related views at the far end. Hover over any control to see what it does.
Controls that do not fit move to **…**. The line below the editor shows the
latest message, or what you can do in the view.

**Instrument** in the transport chooses the active instrument from any view.
Patch Editor opens it, and the keys, **Loop pattern** and **Add track** use it.
Choosing an instrument in Patch Editor or under **Instruments** in Arrangement and
Patterns changes it too. The pin beside it keeps that instrument playing while you
edit another. **Instrument** then changes only what plays, and the other lists change
what Patch Editor shows. Release the pin to play the edited instrument again.

In Patch Editor the toolbar shows the instrument being edited. The sidebar
button before the name hides Instruments and Modules together when
both are docked there in their default groups. Otherwise it restores both
to the left. The reset icon opens a parameter picker
when a module is selected.

**Modules** lists one row per module, followed by the channel inserts in
signal order. Click a row to bring the card to the front, center the view
on it and open Inspector. Arrow keys move the selection. Press Enter or click
the same row again to return to the card after panning. Navigation preserves
zoom, saved module positions and any pinned Inspector selection.

## Patch navigation

The view buttons and the map below also work in Note Grid and Mod Grid.

Right-click empty canvas space and choose **New → category → module**.
The card appears at the pointer. **Add module** still searches all categories.

In **Add module**, search for “Analysis” to see each meter's destination
in its description. The right-click menu shows only module names and icons.
Wire **Signal monitor** into the voice patch with audio cables. **Oscilloscope**,
**Spectrum analyzer** and **Level meter** each go at the end of the channel's
insert chain. They receive the channel signal in order without manual wiring.

The toolbar's magnifiers zoom around the center of the view. **Fit**, between them,
shows all modules beside the map, at 100% or smaller. **1:1** returns to 100%.
**Home** also resets the pan.
The status bar controls the scale of the whole application independently.

The lower-right map shows the modules, cables and visible region. Click
outside the highlighted rectangle to center the view there, or drag to
pan. Escape cancels a drag. The map hides when the canvas is too short
to fit both overlays. Pan and zoom leave project history unchanged.

**Auto arrange** places the modules in columns from source to destination and
shows them all, like **Fit**. Modules without cables come after or below the others.
It uses measured card sizes and preserves the insert order. Use Undo once to
restore the previous positions. Save the project to keep the arrangement.

Cards snap to the painted grid and keep at least one cell between them. A card dropped
too close to another goes to the closest free place. When a card is larger than its
place allows, for example with a section unfolded, the cards after and below it move
aside and return when it shrinks. The project keeps their saved positions until you
move a card or use **Auto arrange**.

A module added without choosing a point takes the first free place in the view. If
there is none, it goes to the right of all modules and the view moves to it.

## Patch Inspector

Open **Inspector** with the information icon on the right of Patch Editor.
Select a module on the canvas or in Modules to inspect it. With no module
selected the panel shows the instrument. Click the canvas background to
return to it. The icon in the Inspector
header shows the current mode. Hover for an explanation or click to choose
one of three modes for this document session.

- **Follow selection** is the default. The open panel tracks the selection.
- **Auto-open on selection** also reopens the panel when another module or instrument is selected.
- **Pin this selection** holds the displayed module or instrument while you select others.
  Edits still apply to it. Choose either following mode to release it.

Inspector and Script share the right edge. Use the pencil to return to Script.
An instrument has four tabs.

- **General** holds its name, category, color and description. **Patch info**
  holds the credit and notes that travel with the patch.
- **Voice** holds allocation, voice count, stealing and glide. Unison settings
  appear in Unison. An own glide replaces the project's glide.
- **Play** holds transpose, key range, tuning, velocity response, MIDI channel
  and preview octave. Drag a handle to move one limit or drag the band
  to transpose the range. Shift-drag moves both ends even when they overlap.
  Space switches handles and arrow keys move one semitone. Escape cancels a
  drag. The two number fields accept exact MIDI notes.
- **Output** holds volume, pan, mute, trims and oversampling. Per-effect
  bypass and external sidechain detector routing live on each effect in the
  Mixer's Effects page (including returns and master).

Hover over a dial or numeric field for its exact value. The tooltip updates
while open. When you drag an ADSR or MSEG handle, the readout stays anchored
to the graph. Press Escape to cancel the drag.

Hold **Shift** before or during a drag for one tenth of the usual movement. Release it to
return to normal sensitivity. Once you reach a limit, reversing direction moves the handle
back immediately. This works on ADSR and MSEG nodes, automation points and bends, tempo
points, velocity bars, Step LFO levels and the selection handles in Samples and Analyze.
Time still snaps to the editor's grid and switches still have two positions.
On a velocity bar or Step LFO level, start with Shift to adjust the existing value from
where you grabbed it.

Drag a number or type a value. A drag is one undo step. A text field saves
on Enter or when you leave it. While a text field has focus, Undo belongs to
that field. Imported values outside a control's usual travel are kept.
Settings that playback does not use fully yet say so below the control.
The color is saved, but no other view shows it yet.

A module has four tabs.

- **Parameters** edits the same base values as the card.
  Drag a number horizontally, hold Shift for finer decimal steps, or click
  the value to type. To extend a control's current range, type the value on
  the card.
- **Routing** shows socket usage and connected cables. Expand **Port details**
  for socket descriptions.
- **Metadata** edits the module's description and shows its instrument, type,
  category and tags. Expand **Project details** for IDs and saved coordinates
  or **Native node** for the underlying data.
- **Fields** expands each parameter's path, authored value, native token,
  reset value and available range and playback notes. A dot marks a value
  that differs from its reset value.

## Workspace trial

The [workspace plan](../../plans/studio/workspace-plan.md) maps the V1 inventory to Studio
workflows. The [workspace specification](../../plans/studio/workspace-spec.md) describes the
acceptance cases and outstanding host checks.

Use **View → Workspace previews** or the tab strip. In Arrangement, drag the
divider above **Piano Roll**. Click the piano icon along the bottom of the
editor to give the timeline the full height. Click again to restore the roll.
The global keyboard has its own button on the bottom tool stripe.

Arrangement and Patterns start with **Patterns** open at the upper left.
The folder icon hides or restores it. Choose a pattern to change the source
in both editors while staying in the current tab. Each entry shows its length
and placement count. Open **Instruments** with the sliders icon at the lower
left. Clicking an instrument makes it active, also in Patch Editor. If another
instrument is pinned in the transport, unpin it to hear the new choice.
Each tab keeps its panel state and grid zoom. Scroll compact editors vertically
and wide control rows horizontally to reach the remaining controls.

### Start

Studio opens on **Start** with a new project, unless it is given a project or a lab. **Start** links
to the editors where a song is made. **New project** replaces the open project with one that has a
playable instrument, its track and an empty pattern. **Open example** opens a copy of a song or
demonstration that comes with Studio. Neither has a file until it is saved. Both are in the File
menu too.

When an earlier session ended with work that was not saved, Start offers it above the links, one
project at a time. **Recover** opens it in place of the open project, as a copy without a file if
its own file has changed since. **Keep for later** leaves it until the next start, and
**Discard…** removes it after a question. **File → Recovery** has the same choices and more.
This works on Linux x86_64.

**Recent projects** at the left lists the
20 projects opened or saved latest. Click one to read about it in **Details** at the right, and
choose **Open** there. **Remove from list** leaves the project's file alone. Before another
project takes the place of the open one, Studio asks if that would discard unsaved changes or
Script text that is not applied. A new project or an example without changes is left without a
question.

**Instruments** below lists the instruments of the open project, with those chosen latest in
this session first. The order is set each time Start is opened. Clicking an instrument makes it
active, as in the other lists. **Details** then shows its category, its number of modules and the
tracks that use it, with a link to Patch Editor, followed by the project's name, author, contents and
description. Double-click the name to rename the song.

Studio keeps the list in `recent.json` beside [`appearance.json`](#appearance-and-panels). It
holds each project's path, when it was last opened or saved, and a summary from then, so Studio
reads no archives to show it. Running Studios share the file, and each reads it again when Start
is opened. The empty file `recent.lock` keeps them from writing at the same time. Labs keep
their list in memory. A file that cannot be read is left untouched, and the list then lasts for
the session.

### Note Grid and Mod Grid

Try the three detached playback labs from the workspace root. They reuse the
bundled arrangements with project seed 73. The original archives stay unchanged.

- `cargo run --locked -- --note-grid-lab` opens Chrome & Graph Teaching Demo
  without its Mod Grids. In Patterns choose **03 Ratchet pulse** (bar 5), follow the Note Grid
  link and change Ratchet count from 4 to 2.
- `cargo run --locked -- --mod-grid-lab` opens the same demo with its three Mod Grids.
  In **Mod Grid**, browse them with **Previous** and **Next**. They change the volume in
  bars 3 and 4, the pan in bar 5 and the volume in bar 6. Change **Depth** on a
  Target and play again to compare.
- `cargo run --locked -- --note-fx-lab` opens Expression & Note-Processor Demo.
  Try **11. Chord + Arpeggiator**
  (bar 16). Disconnect Chord from Arpeggiator and compare the result.

Click the tempo in the top toolbar to type another one. It is the tempo that the song starts
with; Arrangement can [change it later](#change-the-tempo-in-the-song). Undo restores it. A song that
plays goes on from the same beat, and a pattern loop stops.

Use **Play arrangement** in the top toolbar. Stop and restart to compare
edits. Patterns shows the source notes. Its **Loop** button plays them through their
Note Grids, and follows as you edit, bind or unbind a grid. If a module cannot
play, the status bar names it with the reason, and the loop goes on as before.
A clip bounds its processed notes: an echo that would start at or after the
clip's end is not played.

Choose **New grid** or browse the project's graphs with **Previous** and
**Next**. Use **Add module**, drag a title to move its card and drag between
two sockets to connect them. Select a module in the left panel to locate it
and open the Inspector. **Remove module** above that panel removes the selected
module with its cables. A Note Grid whose output it was then passes the original
notes through. Right-click empty space to insert a module at the pointer. The
Inspector can follow, open automatically or pin a module. Its Parameters
page offers **Reset parameter** for changed fields. Changes to a shared
graph affect every binding.

In Note Grid, connect **Notes** to **Notes**. Choose **Output** to select
the last processor. **Source** passes the original notes through unchanged.
Use **Patterns** to bind an unassigned pattern or unbind the current grid.
The Inspector in Patterns and Arrangement also has **Note Grid**, on **General** for
a pattern and on **Expression** for the selected notes. Choose a grid that exists,
or **None**, and use **Open** to edit it. The grid of a note comes before the grid of
its pattern, which may also make notes without regard to those it is given.
A value output can drive a control input. Enable **Gate cables** for a new
gate connection. The [module inventory](../../plans/studio/note-grid.md) describes the editors
and playback limits.

In **Scale Quantize**, choose a scale or toggle individual semitones above
the root. **Chord** presets set the active prefix and retain later offsets.
**Arpeggiator** presets switch to Custom mode. Double-click an individual
offset to edit it or enter the entire list separated by commas.

Drag across the **Step LFO** plot to set several levels in one undo step.
Use **+** and **−** to append a zero or remove the last value. The text
field accepts the full sequence, including an empty list. Tables longer
than 64 steps stay editable as text.

**Script** shares a draft between the card and Inspector. Choose **Apply**
to write it to the project or **Reload** to discard it. Unapplied changes
survive rebuilding the grid in this session. Apply them before saving or
closing the document. The editor shows the first compiler
error or warning for the saved note source, including its line and column.

A new Mod Grid is global and runs once. Open **Scope** in its toolbar and check
one or more tracks to run it once for each of them instead. Choose **Global** to
clear the tracks.

Click the name on a **Target** to choose what it changes: **This track**, the
master, a track, an instrument or a return, and then the volume or a parameter
of one of its modules. **This track** follows each track in **Scope**. An
**Audio Tap** offers the points it can listen at in the same way. A choice that
cannot play is listed last under its reason, and the card then says
**Does not play**. Rest the pointer there to read why. A long name is shortened on the
button, and its help has the whole name. Parameters that a Mod Grid
can never move are left out. The Mixer button under the name opens the strip that
the target is heard on, and the names beside it say which tracks that is. A
return opens its own strip. A new tap reads the master after its effects and a
new target is the master volume.

**Add module** offers **LFO**, **Euclidean sequencer**, **Random gates**,
**Turing machine**, **Kinetic modulator** and **Envelope follower** as moving sources, next to a macro,
the transport and a MIDI controller. Kinetic makes one move each time its **Trigger** input rises, so
connect a gate to it, for example from Euclidean. The others start by themselves,
except **Envelope follower**.

An **Audio Tap** gives the level of what it listens to, with a fixed response. Connect
it to **In** on an **Envelope follower** to set **Attack**, **Release** and
**Sensitivity** yourself. The follower then hears the audio behind the tap. It cannot
follow any other module.

Mod Grids play in **Play arrangement**, in WAV export and in **Render note** in Analyze.
Pattern loops and single keys play what the grids do to the instrument and the master. What they
do to other tracks and returns is left out there, and so is an **Audio Tap** on one. The mix of
the track moves as the grid says, but from full volume in the middle, because a key is not heard
through the track's own fader. If several tracks share the instrument, this goes for the first one
whose mix a grid moves. Clocks and LFOs count from the start of the sound, and not from a seek or
the start of the loop.

A module that cannot play is left out, and the status bar names it and the reason. Common reasons
are:

- The target or audio tap belongs to a track without notes in the arrangement.
- The target is track pitch, or a parameter that cannot be modulated.
- **MIDI CC** listens to a single channel.

Patterns opens a Note FX binding when available. Mixer checks for track
modulation in the same way. Follow the links back to the pattern or track.
Open **Analyze** and play a key to monitor its channel. Release to hold the last note.
Use **Freeze** to retain the current interval, **Live** to resume and **Pin A**
to compare against another note. Use **B − A** for spectral differences.
Open Analyze before starting a pattern or arrangement. **Sources** lists what the
current or last playback can be heard at: the master, instruments, returns, Mod Grid
signals and monitors. Click a row, or press Enter on it, to listen there. The headphones
mark the current source. An instrument is its channel after the fader, with every voice
in it. A channel that several tracks share lists those tracks. Unfold the instrument to
hear one voice alone. Detach Scope, Spectrum or Levels to keep monitoring while editing.
Right-click a connected voice audio output or cable in Patch Editor to
add a parallel Signal monitor. Choose **Live** and play a note. **Freeze**
holds the same clip in both views. **Open in Analyze** on an existing
monitor or the voice output leaves the document unchanged. The patch card
uses voice 1. Choose another voice under the monitor in **Sources**. A voice is a
fixed slot that can be reassigned to a new note. One live source
is shared by all cards and Analyze. Select the source again after rewiring.
In **Render**, select the MIDI key, velocity, hold and tail for the current patch.
**Render note** replaces B on success. Use **Pin A** before changing the patch.
In a project with a Mod Grid the note is played through the arrangement: with the grids,
the track mix, returns and master, but without other notes and automation. The song and
its grids start with the note, so the same note always gives the same capture. The
instrument needs a track, and a muted track is silent.
Play either capture over the same millisecond interval. Export writes the full
capture to a new float WAV or JSON metrics file. **Live** resumes monitoring.
**Analyze sample** in Samples reads up to 20 seconds of original PCM, before crop,
gain or looping. **Analyze zone** follows the selected zone and audition key
even when another zone would win a map lookup. Crossfaded loops require sampler
playback. **Samples** in Analyze returns to the source by ID.

Use **Inspect B range** in Render to freeze a millisecond interval. Time,
Spectrum, Spectrogram and Stereo & Levels inspect a held or frozen interval
on a separate worker. Waveform, RMS, RMS rise and spectrogram share a time window in seconds.
Pitch uses the strongest 100 ms block. THD estimates H2–10 around a confident
pitch and is unavailable for unresolved harmonics. Overview compares individual
FFT windows. Spectrum averages power across the interval and shows peak hold.

In **Time**, move over the waveform to read the frame number and the selected
channel's value. Drag in either direction to select audio, pull either edge to
adjust the range, or click away from the handles to clear it. **Zoom to selection**
fills the view with that range. Measurements still cover the inspected interval.

**Time** and **Spectrogram** share a selection, window and cursor. The level
and balance plots use the same window and cursor. The minimap shows the whole
inspected interval, including the selection and cursor outside the current view.
Drag the frame to pan or click outside it to center the view there. Drag the
bottom ruler sideways to pan or up and down to zoom. You can also pan with
the middle button or wheel, and zoom around the pointer with a pinch or
Ctrl/Cmd + wheel. Escape cancels a drag. With the waveform or spectrogram
focused, Ctrl/Cmd + equals or minus zooms around the center. **Home** or
**Fit** shows the whole interval. **Reset** also clears the selection and cursor.

Amber marks show jumps in B and red marks show the start of each run of
clipped samples on either channel. The **Fault** buttons show 100 ms around
the previous or next mark, wrapping at the ends. A jump can be intentional.

**Play B** plays the selection in stereo, or the whole inspected interval if
nothing is selected. Enable **Loop** before starting to repeat it until
**Stop**. For the same rendered note or bars with matching sample rates and
frame bounds, **Show B − A** replaces the waveform with the difference.
Use **Play A**, **Play B** and **Play B − A** to audition the same range.
Each button starts at the beginning of the range. Control signals are silent.

**Render** in Analyze also renders bars of the arrangement without playing them.
Choose the first bar and the number of bars, at most 120 seconds, and press
**Render bars**. **Source** chooses the whole mix, one channel or return, or one Mod
Grid signal. A signal is shown as values instead of levels and cannot be played. To compare before and after an edit, press **Pin A**, edit, and
render the same bars again. **Time** shows the level of A behind B, the change in
level and how loud the difference between them is. **Stereo & Levels** lists
clipped samples, a constant offset and *jumps*: isolated steps in the waveform
that are heard as clicks. It also draws the balance over time: above 0 the left side
is louder, below 0 the right. The scale ends at 6, 12 or 24 dB, whichever fits, and a
silent side is drawn at 24. The curve has gaps where both sides are below −80 dBFS, and
the balance of A is drawn too when both show the same bars. The pitch comes from the
loudest tenth of a second. For a chord it can be a common lower note.

**Playback** at the right edge of Analyze shows how long each block of audio takes to
render, compared with how long it plays. *Too slow* counts blocks that took longer
than that, and *Missing* the frames that the audio device had to go without.

The [Analyze plan](../../plans/studio-analyze.md) tracks remaining sources and tools.

### Samples and Sample Map Editor

Open **Samples**. The two left panels work like the Patch Editor browsers.
Choose a sample to open **Waveform** or a map to open **Sample Map Editor**.
Switch between them with the center tabs. Click **Import** in the toolbar
to open the panel and enter a local WAV file path, or choose the file with
**File → Import WAV sample…** from any view, which then opens Samples. **Import WAV**
accepts 16-bit or 24-bit PCM and 32-bit float WAV files up to 256 MiB. Each
import creates a project sample and a separate one-zone map. **Add test tone**
creates a one-second A4 without a file. Neither action changes the instrument.

Search either list by name. Sample searches also accept a rate in Hz,
a channel count or terms such as `loop` and `unmapped`. Sorting changes only
the browser order.

#### Waveform

Drag across the waveform to select audio. Drag either edge to adjust it,
including across the other edge. **Escape** restores the pre-drag selection.
The shaded rectangle marks the selection even over silence. The dashed lines
and **Loop** label mark loop bounds. The readout and ruler use milliseconds.
The minimap at the top shows the whole sample. Drag its frame to pan, or
click outside the frame to center the view there. Drag the bottom ruler
sideways to pan, up to zoom in or down to zoom out. Pinch or use
Ctrl/Cmd + wheel to zoom around the pointer. Middle-drag, horizontal scroll and
Shift + wheel pan. With the waveform focused, Ctrl/Cmd + equals or minus
zooms around the center. **Home** and **Fit** show the whole sample.
These gestures leave the selection unchanged. Escape cancels a drag.

A playhead follows sample audition in the waveform and overview. It tracks
the source frames consumed by the device, including pitch changes and loop
wraps. The overview keeps showing the playhead outside the zoomed window.

Loop boundaries appear in the overview, waveform and time ruler. During
sample preview the markers follow the loop being played, even for an unsaved
selection. Stop restores the loop shown in the fields.

The on-screen keyboard keeps playing the active or pinned patch. Click the
waveform to focus it, then play the same patch from C4 with the Tracker
keys (Z, S, X, D, C, V, G, B, H, N, J, M, comma, L, period). The playhead
appears when the patch plays the displayed sample. With several voices of
one sample the first active voice supplies its position. Waveform's audition
buttons play the sample, selection or loop directly. In the map plot the
same typing keys use the map's audition target and velocity.

The controls sit along the bottom. The waveform expands into the remaining
space. Drag the divider below the ruler to resize it. In a narrow window
scroll the controls below it horizontally or vertically.

- **Selection** uses source frames with an exclusive end. The fields update
  during a drag. **Select all** also fits the whole sample. Use **Audition range**
  or the play button above the waveform for one pass. The adjacent repeat
  button loops the selection. Zoom centers on the selection and **Fit**
  restores the complete time axis. **Snap range to zero** is an explicit action.
- **Process** creates a new one-shot sample and map from the selection in
  one undo step. Crop copies the range. Normalize sets the shared peak to
  −1 dBFS. Trim removes outer frames below −60 dBFS. Reverse keeps channels
  together. Fades span the range. **Invert** changes the sign of each
  channel and Mono averages the channels. **Zero DC** subtracts each channel's
  mean. **De-click** fades both edges over up to 2 ms. **Left only** and
  **Right only** extract one stereo channel as mono.
- **Loop** accepts start, exclusive end and crossfade in frames. **Find loop**
  suggests bounds. **Audition loop** previews the proposed loop
  at source pitch and unity gain. Crossfade may cover at most half the loop.
  It has no effect on ping-pong playback. Apply the root with or without a loop.
- **Defaults** shows format, duration, MIDI root and links to the zones using
  the sample. Applying defaults affects sample audition and new zones.
  Existing zones retain their playback settings.

The PCM edits and the Auto gain calculation live in
[`samples/process.rs`](src/app/samples/process.rs). The sample library wraps
the result in an undoable import. Run the processing and archive round-trip
tests without opening Studio with
`cargo test -p pertylizer-studio --bin pertylizer-studio app::samples::tests::processing::`.

#### Sample Map Editor

Choose a sample, then a map in **Sample Maps**. **Add zone**
appends a full-range zone. Select a zone to edit its inclusive MIDI key range,
root, normalized velocity range, playback bounds, fine tuning, gain and loop.
**Slice at transients** replaces the selected saved zone with one-shot zones
on successive keys starting at the audition key. Apply zone edits first.
It looks for sharp attacks at least 35 ms apart and keeps the leading silence
with the first hit. Slices share the original PCM and retain gain, tuning and
velocity range. Overlapping assignments and keys above 127 stop the edit.
Undo restores the original zone in one step.

**Auto gain** computes a −1 dBFS peak gain for the entered range.
Scroll down to **Apply zone**. For multiple zones, **Spread by root key**
assigns each key to its nearest root. **One key per zone** assigns successive
keys and roots starting at the audition key. Both keep velocity ranges.
**Use** replaces the source while preserving the zone settings and refuses
a source that is too short. **Move to first** gives a zone priority in overlaps.
**Open zone waveform** returns to the source. Apply edits before changing selection.

#### Play a map

Enable audio output. In **Sample Map Editor**, choose **Key Map** or
**Drum Pads** above the plot. Each map remembers its view, audition target,
MIDI key and normalized velocity for this session. Try **spliffclap2** in
`assets/examples/native-projects/echoing.ptz.zip`.

- **Source** plays the first saved zone matching the key and velocity.
  Use **Stop** to end a loop. Waveform's **Audition** plays the sample at
  its root. Both support mono and stereo with forward loop crossfades.
- **Instrument** sends the note through the complete patch, including any
  other active samplers, for one second before release. Instrument key range
  and transpose apply. Velocity is rounded to a MIDI byte, with positive
  values at least 1. Zero is silent. Other modules may sound even if this
  map has no matching zone.
- A single instrument using a map is selected on first open. Shared maps
  start on **Source**. Choose the instrument by name and ID in the toolbar.
  Editing a shared map changes it for every user. Unbound maps have only
  **Source**.

Click **Key Map** to set key and velocity, then press **Audition map**.
In **Drum Pads**, the lowest key sits at bottom left. Click a pad to select
and audition it. With the plot focused, press Space to audition, use arrows
to move within a bank and Page Up or Page Down to switch banks. The eight
banks span MIDI 0–127. Apply or revert edited fields before selecting another
zone. A pad shows the saved match. On taller plots the lower waveform shows
the zone being edited. The global keyboard still plays its own instrument.

## Appearance and panels

Use the magnifiers at the right end of the status bar to zoom the entire
interface in or out. The percentage is relative to the system scale.
**1:1** returns to 100%.

Click **Settings** in the menu bar or press Ctrl+, (Cmd+, on macOS) to open
one dialog inside Studio. Choose the **Appearance** or **Audio** tab.
Studio remembers the last tab for the session.

**Appearance** contains zoom, Light and Dark themes, control density and fonts.
Each choice applies and is saved at once. After a failed save, **Retry save**
appears and writes the settings again. Bundled labs and automated windows keep their
preferences in memory.

Choose **Audio** to select Linux playback output. Here a choice waits for **Apply**,
or **OK**, which also closes the dialog. Apply or discard edits before changing tabs. The first line shows the output in use. **Stop playback**
stops playback and any active audio test. **Panic** also releases Hold.
**System default** follows ALSA on each open. **PipeWire** requires a unique
`alsa:pipewire` device. Studio reads what the devices offer when the tab opens, if
audio output is on and nothing plays. **Refresh devices** reads them again. The lists
mark values that the device does not offer together with the other choices. **Test
sound** plays a quiet half-second tone and leaves the draft unchanged. The same button
stops the test.
**Apply** runs an independent silent check before saving the request in
`audio.json` beside `appearance.json`. The next Play uses that choice.
A fixed period must match the reported size. Use Auto if it differs.

**Run performance test** silently renders the same two seconds of the bundled
arrangement on the selected output for each supported pair of 48 or 44.1 kHz
and 128, 256 or 512 frames. It repeats the best passing pair and tries the
runner-up if confirmation fails. Allow up to 16 seconds of audio plus setup.
A modal shows the current trial, sample rate and buffer size. **Stop test**
cancels the run. Studio unlocks when the worker finishes.
The percentages compare DSP rendering time with
the duration of a render block. The test rejects a trial with missing frames,
a late block, or a 99th percentile above 70%. It suggests the shortest confirmed
period, preferring 48 kHz at equal frame counts. Actual projects and background
load can change these results. **Use recommendation** appears with a result and only
edits the draft.
Review the choice and click **Apply** to validate and save it.

An unreadable or malformed audio file blocks device playback until you recover it or
choose session settings. **Problem** then appears first on the tab, as it does when a
save fails. **Use for session** validates without writing, and **Apply** can still save
that choice. **Retry reading** after repair. Replacing readable invalid preferences
requires confirmation and creates a separate backup. Stop or Panic cancels
a test. A driver that has not released output can delay quit or project open.

In **Appearance**, click either font name to
search installed families. **Restore defaults** resets the whole tab at once,
including both font roles. Icon glyphs always use Pertylizer Font.

Studio saves these choices, theme, density and zoom in
`pertylizer-studio/appearance.json` under the user configuration directory
(on Linux, `$XDG_CONFIG_HOME` or `~/.config`). No project edit is created.
A missing font falls back to the system default and reports the problem
in Console. Studio keeps the saved family name for the next launch.
An unreadable or invalid preferences file is left untouched. In that case,
changes to appearance last only for the current session.
The picker supports regular faces in standalone TTF and OTF files.
Collections are excluded. Font changes outside Studio require a restart.

The bottom tool stripe toggles Keyboard, Note history and Console.
Hold sits beside the keys. The keyboard header names the instrument and has an icon for
opening a separate window. Hover over header icons for their actions.
While a pattern loops, the keys of its instrument can be played from the
on-screen keyboard, the keys beside Piano Roll and the computer keyboard in
Tracker. Both editors draw them in green over the pattern, the previous pass
fainter. Unless Record is on, they are only shown: the pattern is unchanged and they
disappear when the loop stops. Step entry in Tracker hides them.
Note history shows the latest keys played on the keyboard, in Piano Roll and
in Tracker. A key played over a pattern loop also shows its bar.beat.tick, and
the footer adds the pass and how long it was held. Use the trash icon to clear the plot.
Drag the divider between Keyboard and Note history, pin an instrument in the transport
and switch tabs. Drag an editor tab out
to move the whole editor to another window. Local panels can float inside
their editor. Patch panels can also open in separate windows. Press F10
to reach View before any control has focus. View → Layout returns windows
to the workspace and resets panels and splits through separate actions.
Panel preferences carry across document changes within the running app.
Window positions and project selections do not carry across.

Script, Piano Roll in Arrangement, Automation, Scope, Spectrum and Console have a
button in their header that lets the panel fill its editor. Console fills everything
between the transport and the status bar. Click the button again to return the panel to its place.

## Console

You can also select and copy messages directly in the bottom status bar.
Click the text and press Ctrl/Cmd+A, then Ctrl/Cmd+C to copy the full
message, including any part clipped by the window.

An icon before the text tells what kind of message it is: information, a warning or
an error. The lines below the editors have the same icons, before a hint as well.
With several messages at once, the icon is that of the most serious one.

Click the terminal icon beside Note history or choose **View → Dock console**.
Console shares the right bottom panel with Note history. Keyboard can stay open.
Editor and file status, recovery notices, undo/redo outcomes and playback
messages appear newest first, even if the console was hidden. An editor records
each message with its own severity before a later message replaces it on screen.
Hints and empty lines stay out of the log. The session
keeps up to 100 lines or 8 KiB across projects.
Playback warnings appear separately in Console and together in the status bar.
Individual entries are shortened at 4 KiB. Repeated background warnings are
shown once until they change or clear.

Hover over the Console header icons for tooltips. Drag to select text and
press Ctrl/Cmd+C. Use Ctrl/Cmd+A to select everything
or **Copy all** to copy the displayed output. **Pause** freezes the display
while messages keep arriving. **Resume** shows the latest messages. **Clear**
empties the history and resumes updates.

### Activity Log

Console marks each message with an information icon, warning icon or
error icon. The marker stays beside the first line when text wraps and is
excluded from copied text. Each entry starts with the UTC time of day.
Click the magnifying glass to also show elapsed time since the session started,
severity labels and filters. Press Play with an empty
arrangement, then choose **Audio** and **Error** to see why playback could
not start.

Combine **Search activity** with the source and level menus. Search matches
the source or message without regard to case. **Copy all** copies the visible
results. **Reset activity filters** shows all entries. Click the magnifying
glass again to return to compact, unfiltered output. Your filters return
when you reopen them. You can also filter the paused history.

## Preview an instrument

Start at low volume. Run `cargo run --locked -- --connection-lab` and press
A4 on the keyboard. **Audio** enables the default Linux ALSA stereo output.
Turn it off for device-free rendering. Switching modes stops the current note.
The footer explains the missing connection. Connect oscillator 42 out to
filter 43 in, then press A4 again. **Rendering** confirms a nonzero signal.
The footer shows the selected sample rate when playing. Studio requests
float32 stereo at 48, 44.1 or 96 kHz. If the device is unavailable or stops,
check the footer and press again after correcting the problem. Studio does
not retry automatically. Audio defaults to off on other platforms.
Release anywhere or enable **Hold** before pressing and turn it off to release.
With A4 held, drag **Cutoff** on filter 43. Listen while moving the dial.
The footer shows the frequency confirmed by the renderer. Press **Escape**
during the drag to restore the current project value, or release to commit
the entire gesture as one undo step. Undo and redo follow the held voice too. Cutoff must
stay below half the output sample rate (24 kHz at 48 kHz). If an edit cannot be played,
the project keeps it, the held note goes on as before it, and the status bar tells why.
**Panic** stops preview immediately. Hiding or detaching the keyboard or replacing
the project also cancels the gesture. Settings of the instrument change under the held
note, also a choice such as the waveform. A change of modules or cables, and the few
settings that need new memory, such as the table of a wavetable, start it again while
the effects ring on.

From the repository root, render a single MIDI key from a native archive
without an audio device. For example, for instrument ID 23 and A4 run

```bash
cargo run --locked -- --audition song.ptz.zip 23 69 note.wav
```

Use the instrument ID from your project. The command creates a new 48 kHz
stereo float WAV, holds the key at full velocity for one second and records
one more second for release. Later tails are cut. Existing files are preserved.
The instrument can have no track or placement. The preview skips track mix
and keeps instrument, channel and master processing.

This first preview requires a tuned polyphonic patch with voice stealing
disabled and at least two voices. It uses up to eight preview voices and
leaves the project unchanged. A disconnected Connection Lab oscillator needs
a cable from oscillator output to filter input. Try MIDI 69 (A4) with Connection Lab’s reference
tuning. See the [D1 plan](../../plans/studio/audition-plan.md) for the automated cutoff test.

## Navigate Patterns and Arrangement

The **Overview** above each ruler shows the whole pattern or arrangement.
Each row represents a pitch or a track. The frame marks the visible time
range. Drag the frame from any point or click outside it to center the view
without seeking. Escape restores the previous window during a drag.
Selected intervals also have a stripe under the scale. The red line shows
the playback position even when the main grid has scrolled past it.

Use Ctrl/Cmd + wheel or pinch to zoom around the pointer. Ctrl/Cmd with
the equals or minus key zooms around the center. Click **Fit** for the
whole time range or press Home for the initial zoom. Pan with the middle
button, Shift + wheel or horizontal scroll. Scroll vertically when the rows
do not fit. Each editor keeps its own view.

In Piano Roll, **Map** shows the entire pattern in the lower right. Time
runs from left to right and high pitches are at the top. The blue rectangle
marks the visible notes. Click outside it to jump or drag it to pan both
axes without changing zoom. Escape restores the previous view during a drag.
Selected notes are highlighted and the vertical line follows playback.
Toggle **Map** to edit notes underneath. The top overview still controls time.

During a drag, the floating readout shows the proposed start, exclusive
end and duration. The ruler counts bars and beats, 1.2 for the second beat of
bar 1. Positions use bar.beat.tick with bars and beats starting
at one. A note shows pitch and velocity. A clip shows the pattern, target
track and playback mode. Release to commit or press Escape to cancel.

## Write a phrase

Run `cargo run --locked -- --phrase-lab` for a chromatic saw patch. The
bundled Stockholm instruments require voice policies outside the preview
renderer. Start at low volume and check **Audio** for Linux ALSA playback.

1. Open **Patterns → New bar**. Click A4 under beat 1 and C4 under beat 3.
2. Click **Loop**. Drag the first note up or down and move it one cell right.
   Drag either edge to resize it. Listen on the next pass. The footer
   shows the playing pattern ID and rendered revision. Edits can reach the current
   pass until the worker renders the attack. The footer reports missed attacks.
3. Press Escape during a drag to cancel. Right-click a note to remove it.
   Use Undo and Redo, then **Stop** or **Panic**. Save and reopen the project
   and select the pattern in the Project row to play it again.

Drag across empty cells to draw a longer note in either direction. The note
keeps the pitch where the drag began. Click an existing note to select it,
then press Delete to remove it or Escape to clear the selection. A completed
edit takes one undo step. The embedded piano roll uses the same controls.

Shift-click to toggle notes, Shift-drag from empty space to add a rectangle
or press Ctrl/Cmd+A to select all. Drag a selection or nudge it with the
arrow keys. Left and right move by the current snap, up and down by a
semitone. **Snap** includes triplets and **Off** uses single ticks. Click
the piano keys to audition the active instrument. **All keys** opens
the full MIDI range, which opens automatically for notes outside C4–C5.

Select one note to edit MIDI pitch, start and length in ticks and velocity
on the MIDI scale. **Note** shows or hides these fields. They start hidden
in Arrangement, where the editor has less height. Drag a value or type
the number. Changing another field preserves the original velocity precision.

**Poly** is on by default for drawing chords. Notes of the same pitch cannot overlap.
**Velocity** opens the lane below the grid. Select a chord member first
to edit its velocity separately. Drag vertically beneath the note.
By default **Ghosts** shows up to 8192 reference notes from other tracks aligned to
the selected placement. These read-only notes are absent for an unplaced
pattern. Use **+ bar** and **− bar** to change the source length. A shorter
length must still contain every note.

Loop starts with the active instrument and project tempo from song tick zero.
The grid edits patterns up to 4096 bars, also those with automation.
Editing and independent copies preserve per-note performance values. A pattern
with automation, node slots or Note Grids, its own or those of its notes, cannot be
copied independently. With node slots it
cannot be placed from the list either, only as a linked copy of a clip that is
already in the song.
Loop plays note expression, ornaments, automatic lengths, Note Grids and the
pattern's automation. Track mix starts at unity with pan centered. A module lane
needs the clips on the active instrument to agree on a module. The loop reports
missing or conflicting bindings and skips those lanes. A held dial takes precedence
until released.
A note with an automatic length lasts to the end of the loop.
If a change cannot be played, the loop goes on as before it, and
the status bar tells why. Velocity zero is silent. Notes may overlap at one
pitch. A note that lasts past the end of the pattern is cut there. An empty
pattern loops in silence, unless its Note Grid makes notes of its own.
The worker preserves gate timing across repeated keys and reports short
retrigger gaps. Changing pattern length requires restarting playback. Stop the loop before starting another preview. Replacing
the project or changing the tempo stops the loop. Settings of the instrument and the
master change while it plays. A change of modules or cables starts the sounding notes
again, in a loop and for a held key.
Patterns are reusable project objects. Edits affect all placements of that
pattern. New bar creates an unplaced pattern.

## Patterns and Arrangement Inspector

Open **Inspector** with the information icon on the right. Each workspace
has its own panel. Use the header menu to follow selection, open on
selection or pin the current object. A pin keeps edits on that object
until you switch back to a following mode.

- Click a pattern in the browser to edit its name, description and length.
  **Notes** lists authored notes, including notes the grid cannot show.
  **Usage** lists linked placements. Click a row to inspect it.
- Select a note in either piano roll. Enter a pitch as C4, F#3 or a MIDI
  number in the corresponding field. Enter a position
  such as 1.2.000, counted in 4/4, or use ticks. Length accepts ticks or a fraction of a
  whole note such as 1/8. A quarter note is 960 ticks. Shift-select notes
  to set a common value in one undo step. A dash indicates mixed values.
- **Note Grid** on a pattern's **General** page and on **Expression** for notes
  [chooses, opens or removes a grid](#note-grid-and-mod-grid).
- **Expression** sets how one or several notes are played, in one undo step.
  Loop and arrangement playback let you hear it. A switch marked as mixed is on
  for some of the notes. Turn it on to give the others the usual value.
  - **Legato** joins the note to the one before. **Glide** slides into it, and
    **Vibrato** varies its pitch.
  - **Accent** and **Ghost** multiply the velocity, up to the highest one. A
    ghost note has 40 %, so an accent of 200 % on it gives 80 %.
  - **Gate** makes the note sound for a part of its length. It does not change
    legato notes and automatic lengths.
  - **Probability** plays the note in some passes only. The choice is the same
    each time you play. A loop chooses in another way than the arrangement.
- **Ornament** repeats the note with quick grace notes. **Hits** counts the note
  itself, up to 64. 0 and 1 give the plain note. **Spacing** is the ticks between two
  hits, **Pitch offset** moves the grace notes in whole semitones and **Grace length**
  is their part of the time to the next hit. **Timing** and **Dynamics** make the hits
  faster or slower, and louder or softer. **Placement** puts the grace notes before or
  after the note. The Piano Roll draws them as outlines. Hits that come before the
  pattern starts are not heard, and have a mark at its left edge.
- If a pattern cannot be represented in the grid, its General note fields are
  read-only.
- Click a clip to inspect its source, track, timing, repeat, transpose,
  gain and references. Enter a positive length in ticks or Auto to follow
  the source pattern. **Make unique** is unavailable for existing placements.
  Use **Independent copy** when creating a separate placement.
- Click a track name to edit its name, description, color, instrument,
  mix and existing sends. Volume and send levels run from 0 to 1.
  Pan runs from −1 to 1.

On small displays, scroll the workspace horizontally to reach the side
panels and vertically to move the lowest notes clear of the scrollbar.

## Tracker

Run `cargo run --locked -- --tracker-lab` for **Afterglow**, a one-bar
exercise with a free first beat. Click the first row and enter a chord.
The answer on beat two includes a note seven ticks after its displayed row.

In **Patterns**, create or select a pattern. In **Arrangement**, select a
pattern clip and open the bottom Piano Roll. Choose **Piano Roll** or **Tracker**
in the toolbar of either editor. The notes, selection, Inspector, undo history and playback stay in
that editor. Edits to a linked source affect all its placements.

1. Click a pitch cell. Play Z S X D C V G B H N J M for the chromatic octave
   starting at **Base**. The comma starts the next octave. With **Step
   Record** off these keys only audition. Hold several keys to hear a chord,
   with or without Loop. If an instrument runs out of voices, its voice
   stealing setting decides which keys sound. Playing the arrangement turns this preview off.
2. Enable **Poly** and **Step Record**. These, **Follow** and **Map** are icon
   buttons in the toolbar. Hover over one to see its name. Hold Z, C and B together, then
   release all three. The chord commits in one undo step. It goes to the voice of
   the cursor and the ones after it, past voices where a note already starts on the row.
   **Length** and **Advance** are independent. Choose **Stay** to enter more notes at
   the same tick. Escape, losing focus or Panic cancels an unfinished chord.
3. Use arrows to move between rows and fields, Tab or Shift+Tab between
   occupied voices, and the wheel to scroll. Tab leaves the grid after the last
   occupied voice. Use Shift+wheel or drag the bottom scrollbar to move between columns.
   The scrollbar appears when columns extend beyond the view. Vertical scrolling and
   Follow move smoothly between rows.
   **Rows** changes display spacing. **Compact** shows pitch only.
   Click a voice header to collapse or expand just that voice when Compact is off.
   Each row groups starts by the preceding grid tick. Offset shows the
   remaining ticks. Simultaneous or colliding starts get distinct voices.
   The gutter shows the number of attacks on a shared row. A plus means some
   voices are outside the viewport. Press `\` to cycle through them.
   Shift-click or hold Shift while navigating to select a rectangle. Edits
   apply to the active field of each note in the rectangle in one undo step.
   Offsets are relative to each note's own row.
4. **Hex** starts on. Row numbers, velocities, lengths and offsets use
   hexadecimal. Beat labels and the shared Inspector remain decimal.
   Type digits or A–F in a numeric cell, then press Enter to commit one edit.
   Backspace corrects a digit and Escape cancels. For example, enter 6C
   for velocity 108 or 00AD for a length of 173 ticks. Offsets start at the
   row anchor and must fit within that row.
5. Use minus, and plus or equals, to decrease or increase pitch, velocity,
   length or offset. They follow the character on the key, wherever your
   keyboard layout has it. Delete removes a pitch, resets velocity to 127, restores the
   chosen step length or aligns a start to the row. Enter opens **Note**
   for exact values. Use Inspector and Note List for additional fields.
   Other notes stay in their voices when a note gets another length or offset.
   The bracket keys move an existing note to the voice beside it, including during Loop.
   A note that starts there on the same row changes places with it, and other notes stay in
   their voices. Voices do not route audio. Notes in one voice can sound together. A line
   at the right edge of the note column means that a note sounds on under a later one. If **Rows** puts
   two starts of one voice on the same row, one is shown in another voice.
   **Cmd**, the last column of a voice, shows how the note is played. Compact hides it.

   | Letter | Command | Value |
   |---|---|---|
   | A | Accent | Percent, 125 at first |
   | G | Gate | Percent, 50 at first |
   | P | Probability | Percent, 50 at first |
   | H | Ghost | |
   | L | Legato | |
   | S | Slide (glide) | |
   | V | Vibrato | |
   | O | Ornament | |

   For A, G and P, type the letter, a decimal percentage and Enter. Enter without a
   number uses the first value, or keeps the one the note has. H, L, S, V and O switch at
   once: off when every selected note has the command, otherwise on. A cell shows one
   command and how many more there are, such as `A125+2`. Left and Right go
   through them. Minus and plus change a level by 1 %, and Delete clears only the
   command shown. Enter opens the command's page in the Inspector.

   Ctrl+C copies the active column of the selected notes and Ctrl+V pastes it in the
   same column of other notes, in one undo step. One copied value goes to every selected
   note. Several keep their distances in rows and voices from the first selected
   cell. **Cmd** copies every command of a note. The rest of each note
   stays as it is.

   In the note column whole notes are copied. Where a row is empty they become new notes, in
   the voice and row where you paste, and where there is a note only its pitch changes. So
   to double voice 1 in voice 2, select its notes, press Ctrl+C, go to the first row of voice 2 and
   press Ctrl+V. This also works where the voice is still sounding, and the notes that are there
   stay in their voices.
6. The pattern's automation lanes are columns left of the first voice. Go there with Left,
   or click. Time runs down the graph and values increase to the right. Numbers mark points.
   Column headings show the units. Values in Tracker show up to two decimal places.
   Hover over the graph to read the curve between points. The cursor also shows the value at
   the start of an empty row after the first point. Turn off **Automation** to hide the lanes
   while keeping all note fields. **Compact** temporarily hides the lanes and shows only pitches.
   Double-click in the graph to add a point snapped to **Rows**. Drag a dot sideways to
   change its value or up and down to move it in time. Hold Shift at any time during a drag
   for one tenth of the usual sensitivity. Release Shift to resume normal movement.
   Drag a hollow circle sideways to bend a linear or exponential segment.
   Right-click a dot to delete it. Escape cancels a drag. Ctrl+Z undoes it in one step.
   Type a decimal number on the scale of the Automation panel, and Enter. It changes the
   row's point, or adds one at the start of the row. Plus and minus move a point by 1% of the
   range. Where values can be negative, as in Pan, the first minus is a sign and more of them move
   the point. A switch takes 0 or 1 at once.
   With Shift, these and Delete work on several rows of one lane.
   Ctrl+C and Ctrl+V copy rows of a lane to others. Every row that is pasted over is
   replaced, also by an empty one.
   A row with several points shows how many. Drag individual dots or choose shorter **Rows**
   to type values. Enter opens the lane in the Automation panel in Patterns.
   A point at the pattern end appears at the bottom of the graph and has no row of its own.
7. Drag the right scrollbar or click and drag the highlighted viewport in
   the lower-right **Map** to navigate the pattern without moving the edit
   cursor. The map shows lanes and voices across and time down. The view
   scrolls so that the map does not cover the column with the cursor, if there is room. Toggle **Map** to
   uncover other cells. Manual scrolling turns off Follow.
8. Use **Loop** for supported patterns and **Follow** to scroll with
   playback. Cursor navigation turns Follow off. Step entry uses the edit
   cursor even while looping. To keep what you play in time, see the next section.

### Every track at once

In **Arrangement**, open Tracker and turn on **All tracks**. The rows are song time, and each
instrument track has a column with its clips and then its voices. Clips on a track that
overlap get columns of their own. A clip shows its name where it starts, and its
transpose, and ↻ with a number where it repeats. Notes are shown as they are written, before
the transpose. A clip that is cut short or repeats in part shows only what is heard.

Go between columns with Left and Right, and to the next column with clips with Tab. Enter selects
the clip at the cursor, as a click in the timeline does. A cell such as `2×` has several notes
in one row, and `17+` is a very short pattern that repeats many times in it. Choose shorter
**Rows** to see them. `?` marks a pattern that is too long to show. **Follow** scrolls with the arrangement.
In **All tracks**, track curves use song time. Pattern curves appear inside each
clip and repeat with it. Dragging a point changes the source pattern in every
linked clip in one undo step. **Automation** toggles both kinds of curve. Turn off **All tracks**
to return to the selected pattern. **Map** is available in the single-pattern view.

Notes are changed with the same keys as in one pattern: type in a column, `+`/`-`, Delete,
`[`/`]` for the voice, and Ctrl+C and Ctrl+V for a column. Hold Shift with the arrows or a click
to select a block over rows and tracks. All its patterns change together, as one undo.

- A clip plays the notes of its pattern, so a change is heard in every clip that shares it, and a
  selected note is marked in all of them.
- A row and an offset are times in the song. When two clips in the block would give the same note
  different times, nothing changes and Studio says so. Select the note in one of them.
- A cell with several notes is not changed. Choose shorter **Rows** first.
- **Inspector** and **Transform** work with notes of one pattern at a time.
  Notes selected in **Note List** are marked here too. Move the cursor to select with the keys again.
- With **Step record**, played keys write only when the cursor is in the one selected clip. Press
  Enter to select the one at the cursor. Elsewhere the keys only sound.

### Record over a loop

1. Choose a pattern and an instrument in Patterns. Click **Record** in the transport.
   The loop starts if needed, and the Record panel opens. The pattern may be empty.
   Its notes need explicit lengths, without expression, ornaments or Note Grids, so that a take
   sounds the same before and after **Apply**.
2. Play when **Count-in** ends, at the next start of the loop after at least three
   beats. The count-in always clicks. **Metronome** clicks on every beat of any
   pattern loop. Turn off Count-in to record at once.
3. Recorded keys are red in Piano Roll and Tracker. You can switch between them while
   recording. Step entry writes nothing meanwhile.
4. Click Record again to end the take. The loop plays on. Stop and Panic also end it and
   keep the take.
5. Choose passes. The panel says how many notes Apply adds, removes and trims, and
   what is missing when a note was held between passes. **Listen to chosen passes**
   plays them with the loop.
6. **Apply** adds them as one undo step and removes the passes you did not choose. **Discard** removes the take. A take is only in
   memory, so Studio asks for one of the two before it quits or opens another project.

Choose **Mode** and **Snap** before recording. Overdub adds notes. Replace also removes
the notes that start in the loop. Snap moves starts and keeps lengths.
Times follow the audio the device has taken, not when the sound leaves the speaker.

## Note List and references

Open **Note List** from the list icon near the bottom of the right stripe in
**Patterns** or **Arrangement**. It shares the lower group with **Occurrences**
and **Ghost Notes**. Keep Inspector or Transform open above it. Drag the divider
to resize the groups. For a wider table, drag the list icon to the bottom edge.
In Arrangement, use the far end of the bottom stripe to keep Piano Roll open.

- Each row represents one note. Selecting notes in either the table or the
  piano roll updates the other view. Inspector follows unless pinned.
  Click a header to sort, drag its edge to resize it, or turn on **Filter** to
  search the table. Filtering changes which rows are shown. Selected notes
  outside the filter can still be part of a Transform.
- Double-click an editable cell or press F2. Type a value or turn the wheel
  over the active editor. Position and Length step by the Piano Roll's Snap
  interval. Hold Shift for finer steps. Pitch steps by semitones, Velocity
  and Tick by one. Use Enter to save, Escape to cancel and Tab to move between
  editable cells. Outside an editor the wheel scrolls the table.
  Position uses bar.beat.tick.
  Tick uses the zero-based start. Pitch accepts C4, F#3 or a MIDI number.
  Length accepts ticks or a fraction such as 1/8. Velocity runs from 0 to 127.
  Legato and glide are read-only. Patterns unsupported by the roll are also
  read-only in the list.
- **Occurrences** lists placements of the current pattern in time order.
  Click a row to open Arrangement at that clip. This turns off Follow and
  Follow clips so the timeline stays at the chosen placement.
- **Ghost Notes** controls the Ghosts switch in the toolbar. Choose **Other
  tracks** for arrangement timing or a pattern to align its first tick with
  the current pattern's first tick. Adjust the reference color and opacity
  independently in each workspace. Use **All keys** to see a wider pitch range.

## Transform selected notes

In **Patterns** or **Arrangement**, select notes in the Piano Roll (Ctrl+A
selects all) and open **Transform** with the sliders icon on the right.
Choose an operation, edit the numbers and press **Preview**. The piano roll
shows the proposed notes. Playback still uses the saved edits. Changing a
setting clears the preview. Use **Cancel** or Escape to discard it.

- **Quantize** moves starts towards the nearest grid line by the selected
  strength. Swing delays every other line by up to half a grid interval.
- **Humanize** varies timing and length in ticks and velocity in MIDI steps.
  A different seed gives a new variation.
- **Transpose** adds semitones and octaves.
- **Reverse** mirrors intervals between the first start and the last end.
- **Time stretch** scales starts and ends relative to the first start.
- **Velocity** scales levels, adds an offset and ramps from zero additional
  offset at the first start to the chosen amount at the last. Notes starting
  together share the same ramp value. Velocity saturates at 0 and 127.

**Apply** updates the source pattern in every linked placement. Undo reverses
the entire edit in one step. If any change would exceed the pattern or MIDI
range, produce an empty note or create a forbidden overlap, adjust the settings
and preview again.

## Arrange a song

Run `cargo run --locked -- --arrangement-lab` and open **Arrangement**.
The example contains two instruments (Saw and Sine), one track for each
and two unplaced patterns (Rise and Answer).

Click a row in either browser to select it. Pattern rows show the length
and placement count (×0 means unused). Hover for the full name and details
when space is tight. In Arrangement, drag from anywhere on the row,
including **≡**.
Drag a pattern onto an empty bar to link it, or enable **Independent copy**
first to make a separate pattern. Drag an instrument onto a track header to
change the instrument for the entire track. Its name appears beside the
track name when they differ. The outline shows the proposed destination.
Escape cancels a drag. Each successful drop is one undo step.
Undo any trial drops before following the steps below.

1. Click bars 1 and 2 on Saw. Both show the same pattern ID and **linked**.
2. Enable **Independent copy** and click bar 3 on Saw. The copy has its own
   pattern and note IDs. One Undo removes both the placement and new pattern.
   Redo brings them back.
3. Turn off **Independent copy**, choose **Next pattern** and click bar 4 on
   Sine. Choose a clip by clicking it. The lower Piano Roll edits that source.
4. Click bar 1 and move the first note. Bars 1 and 2 change together.
   Bars 3 and 4 retain their notes.
5. Start at low volume with **Audio** enabled on Linux. Click **▶ Play
   arrangement** in the top toolbar. Watch the line cross the timeline
   and the bar and beat advance. Turn on **Loop song** to repeat the whole
   arrangement. Turn it off to finish the current pass or press **Stop**. To repeat a few bars,
   see [Loop a part of the song](#loop-a-part-of-the-song).
6. Compare with **File → Export arrangement as WAV (48 kHz)…**.

Play streams the arrangement from bar 1, or from a loop that is on, through the end of the last
placement. Try [live Mixer edits](#mix-and-export) during playback.
Settings change without a break in notes and tails.
Studio compiles structural changes in the background and can keep playing
the last valid arrangement if an update fails. With Audio off, the playhead
runs at a simulated 48 kHz. Playback supports the same songs as export. **Loop
song** is local to this session. Stop the pattern loop or
release a held key first. Switching Audio, pressing Panic or opening another
document stops playback. Removing the last pattern from the arrangement also
stops playback.

**Next pattern** changes the source for subsequent clicks. Placing a copy
keeps the original as source until you click the copy. **Remove clip**
removes the selected visible clip and keeps its pattern. Double-click a clip
or press Enter on the selected clip to open Patterns. **Earlier** and **Later** move four whole notes at a time, which is four bars of 4/4.
**More tracks** cycles through bound tracks. **Add track** uses the active
instrument. Click **M** to mute a track or click its level strip to set
the track volume. Click a track name to mark the track and select its clips. **Remove track** then
removes that track. The timeline extends beyond the last placement.

Drag a clip between bars or tracks. Shift-click to toggle group membership.
Delete removes the visible selection in one edit. Ctrl/Cmd-drag creates a
linked copy. Add Shift for an independent copy. After a successful drag,
selection follows the copied clip. The right edge changes
the placement length. **Natural length** clears that override. **Clip /
Repeat**, **Pitch** and **Gain** affect the current placement. The embedded
editor always shows the source before placement processing.

Placement starts at a bar line. The editor refuses occupied destinations
and independent copies of patterns with automation, node slots, editor lane
assignments or Note Grids, bound to the pattern or to notes. Use a linked placement to share the original
pattern and its graphs explicitly.
The Project row can navigate placements independently of the source.

During playback click or drag on the time ruler to seek in that editor's transport.
**Follow** scrolls continuously once the playhead reaches 70% of the width
in Arrangement or the middle of the piano roll. Automation lanes use the
same position as their editor. Scrolling stops at the end of the grid.
Manual panning or zooming disables following. Reduced motion suppresses automatic
scrolling. **Follow clips** selects the active clip on the selected track.
Clicking a clip manually disables automatic selection. Playback navigation
does not add project history.

### Loop a part of the song

The **Loop** strip under the bar numbers chooses bars to play over and over.

- Drag over one or more bars in the strip to loop them. A new loop takes the place of the old one.
- Drag the loop to move it, or one of its edges to change its length. Escape cancels the drag.
- Click the loop to turn it off or on. It is gray when it is off. Right-click it for the same choice
  and for **Remove loop**.
- Right-click a section and choose **Loop section** to loop it.

Play starts at the beginning of the loop. A change is heard at once: what plays after the end of
the loop goes to its beginning, and what plays before it goes on into it. Seek to a place after
the loop to hear the rest of the song. When the loop is turned off, the song plays on from where
it is.

A loop can lie after the last clip, and is silent there. One of a few milliseconds is not used.
While a loop is on, it goes before **Loop song**. Export plays the whole song.

The loop is saved in the project, and each change is one undo step.

### Name parts of the song

The **Sections** strip between the bar numbers and the tracks names parts of the song, such
as Intro, Verse and Chorus. A section only marks a part. Its clips stay when it is moved, and
nothing changes in what is heard.

- Drag over one or more bars in the strip to make a section. It stops at the next one, since
  sections do not overlap. **Add section** in the toolbar puts one of four bars after the last.
- Drag a section to move it, or one of its edges to change its length. Escape cancels the drag.
- Click a section to see it in the Inspector, with its name, type, color, first bar and length.
  Without a name it shows its type. Another type brings its own color, unless you chose one.
- Double-click a section, or press Enter, to scroll to its start. A playing arrangement goes on
  from there.
- Right-click it for **Go to**, **Rename…**, **Type**, **Loop section** and **Remove section**. F2 also goes to the
  name, and Delete removes the chosen section.
- **Sections** at the lower left edge lists them all, with color, first bar and length. Click one to
  choose it and scroll there; what plays goes on, and **Follow** is turned off. The button in the
  header removes the chosen section. **Instruments** opens in the same place, so one of the two
  is open at a time.

Each change is one undo step.

### Change the tempo in the song

The stopwatch in the toolbar of Arrangement, which is behind **…** in a narrow window, shows the
**Tempo** row above the tracks. It is hidden at first, and open from the start in a song that
changes tempo. The line has a point for each tempo, with its number.

- Click the row to add a point. It lands on the nearest beat with the tempo that is heard there,
  so nothing changes yet.
- Drag a point up or down for its tempo, one BPM per pixel or 0.1 with Shift. Drag sideways
  to another beat between its neighbours. A new point can be dragged in the same go. Escape cancels.
- Right-click a point to choose how it goes **To the next tempo**: **Step** keeps the tempo until
  there, and **Ramp** glides to it.
- Double-click a point, or press Enter or F2, to type its tempo in Inspector. Its place in bars
  can be typed there too.
- Delete removes the chosen point. The first one is the tempo in the top toolbar, and stays at the
  start of the song.

While the song plays, the left end of the row shows the tempo at the playhead. A change is heard
at once, and the song goes on from the same beat. Each change is one undo step. Delays,
LFOs, Scripts and Mod Grid modules that count beats follow the tempo.

### Change the meter in the song

The time signature in the toolbar of Arrangement, which is behind **…** in a narrow window, shows
the **Meter** row above the tracks. It is hidden at first, and open from the start in a song that
changes meter. Bars are as wide as they are long, so one of 3/4 is narrower than one of 4/4.

- Click a bar in the row to begin a new meter there. It is the same as before until you change it.
- Right-click a meter to choose a common one, or press Enter or F2, or double-click it, to type
  another in Inspector, such as 7/8.
- Drag it to another bar line between its neighbours, or type any other bar in Inspector.
  Escape cancels the drag.
- Delete removes the chosen one. The first stays at the start of the song.

Each change is one undo step. Clips, sections, tempos and later meters keep their time. A new
meter always begins a bar, so the bar before it can become shorter than the others.

Clips and sections are placed by these bars. The curves of Arrangement, Tracker over the song, the
position in the top toolbar, bars in Analyze and Mod Grid modules that follow the bar use them
too. A pattern counts in 4/4. To fill bars of 3/4, set its **Length** in Inspector, where a bar of
3/4 is 2880 ticks, or drag the right edge of its clip.

### Add an instrument

**Add instrument** in the toolbar of Patch Editor and beside **Add track** in Arrangement
adds one that plays a saw wave, as in a new project, with a track of its own. It becomes
the active instrument unless another is pinned, and one undo removes both. Change its name in Inspector and its
modules in Patch Editor.

### Remove parts of a project

A list has its bin in the panel's header. It removes the selected row, as one undo step.
The Arrangement has no list of tracks, so its button is in the toolbar.

| Button | Removes | Stays while |
|---|---|---|
| **Remove track or return** above **Tracks** in Mixer, **Remove track** in the toolbar of Arrangement | The track, its clips and its place in Mod Grids. The patterns stay. | Automation outside the track or a Mod Grid module points at it |
| **Remove pattern** above **Patterns** in Patterns and Arrangement | The pattern and its notes. Its Note Grids stay. | A clip plays it |
| **Remove instrument** above **Instruments** in Patch Editor, Patterns and Arrangement | The instrument that Patch Editor shows | A track plays it, automation, a Mod Grid module or a sidechain points at it, or the Script editor holds text for it that is not applied |
| **Remove module** above **Modules** in Patch Editor, Note Grid and Mod Grid | The module and its cables | Automation, a clip or another module points at it, or the Script editor holds text for it that is not applied |
| **Remove sample** above **Samples** | The sample | A zone in a sample map plays it |
| **Remove sample map** above **Sample Maps** | The map and its zones. The samples stay. | An instrument has a Sampler that plays it |

When something has to stay, the line below the editor names the first three
things that use it. Tracks, clips, instruments, returns, Mod Grids and sample maps are
links that open them. **Back** returns to the editor you came from. To take an
instrument from a track instead, drag another instrument onto the track's name.

## Automate a parameter

Open **Automation** in the stripe below the timeline or below the notes in
Patterns. In Arrangement the panel follows the track whose header you clicked,
or else the track of the selected clip. In Patterns it follows the pattern, and
its curve comes back wherever the pattern is placed.

1. Choose a parameter under **Add lane**. A track offers its own mix, and the mix,
   trims, modules and effects of its instrument. Only parameters that can change
   during playback are listed. A pattern offers the mix of the track that it lies on,
   and the mix, trims, modules and effects of every instrument that plays it.
   **Lane** switches between lanes.
2. Click the curve to add a point and drag it to its place. Drag a hollow handle
   to bend the line. Right-click removes a point. A drag stops at the points beside
   it. It is one undo step, and Escape cancels it. **Snap** applies to time only.
   Shift-click a point or Shift-drag from empty space to [select several points](#several-points).
3. **Time (ticks)** and **Value** show a single selected point, and take an exact number.
   Module lanes use the dial's units and curve, including logarithmic frequency.
   Trims run from 0 to 200% of unity. Scripts use their declared ranges. Bindings with different scales
   show the normalized percentage. Copying points keeps their normalized values.
   A quarter note is 960 ticks. A typed time can pass other points, but two points
   cannot share a time. Pan goes from -100 to 100. A switch, such as Mute, has a
   list of its two states instead. **Shape** chooses Hold, Line, Bend or Smooth
   until the next point. New points on a switch hold. A lane from elsewhere
   keeps its shapes, and a switch can then change between two points.
   Zooming and scrolling time in the curve also moves its timeline or Piano Roll.
   The embedded Piano Roll in Arrangement keeps its own pattern view.
4. In Arrangement, choose **Master & returns** under **Scope** to draw project lanes.
   Master volume goes from silence to twice unity. Each return has Volume, Pan and Mute.
   Once a lane exists, change scope in **Add lane** with **Track lanes** or **Master & returns**.
5. Play the arrangement to hear the lane. It ends with the last clip, also when
   there are points after that.

**Points** copies all points of the lane, and replaces those of another lane with them,
also between Arrangement and Patterns. Times, values and shapes stay as they are. A
switch only takes points from another switch, and a pattern refuses points after its
end. **Remove all points** keeps the lane. A lane that gets other points is one undo step.
Copying does not change the project.

### Several points

Shift-click adds a point to the selection or takes it away. Shift-drag a point or bend
for fine adjustment. Shift-drag from empty space to add the points in a rectangle.
Ctrl/Cmd+A selects all. Drag one of the selected points to move them all.
They keep their distances in time and value, and stop together where one of them meets a
point that is not selected, the end of a pattern, or the highest or lowest value. A click
on one of them selects it alone, and Escape clears the selection. **Shape** and removal
apply to every selected point. Each change is one undo step.

Ctrl/Cmd+C copies the selected points. Ctrl/Cmd+V puts them where the pointer is over the
curve, in this lane or another. They replace the points in the time that they cover.

With the curve in focus, Left and Right move the selected points to the previous or
next snap position, as far as the points beside them allow. Up and Down change their values
by 1% of the range, or 10% with Shift, and turn a switch on or off. Ctrl/Cmd with Left
or Right selects the previous or next point. Delete removes the selected points.

The line below the curve says what is worth knowing about the lane:

- The arrangement plays without a lane whose target it cannot reach, such as a module
  that the output does not hear. The line gives the reason, and for a pattern the placement.
- Lanes that change the same parameter do not add up. The latest change is heard.
- A lane for an instrument changes every track that plays it.
- New points in a pattern stay within its length. Points that end up after a shortened
  pattern's end are kept, but are not reached.

A pattern reaches a module through a slot, and each clip binds the slot to a module of
its own instrument. The first lane for a module makes the slot, and it goes with the last
one. A new or moved clip takes the module that the pattern's other clips with the same
instrument have. Without one, or if they differ, the arrangement cannot play, and the status bar names the
clip. Choose a module on the clip's **Automation** page in the Inspector. **Unbound** leaves
the slot open. A clip that is moved without finding a module keeps the old one, so moving it back
restores it.

A parameter keeps its last value after a lane or clip ends. A module with a lane
cannot be deleted before the lane.

Not available yet:

- Module values show how far they are through their range, not Hz or seconds.
- Track pitch cannot be automated. The menu says so.
- Patterns, their automation, the metronome and recording count in 4/4 also in a song with
  [another meter](#change-the-meter-in-the-song).
- Automation tracks and automation clips play but cannot be edited.

A song plays even if a part of it cannot. The instrument, clip, automation lane, sidechain,
Mod Matrix row or Mod Grid module is left out, and the status bar says **Plays without** it and
why. The same goes for WAV export. **Loop pattern** and single keys play one instrument alone:
they omit song lanes, sidechains from other channels and what Mod Grids do elsewhere.

## Mix and export

In [Arrangement Lab](#arrange-a-song), place a pattern on Saw and another
on Sine in the same bar. Turn on **Loop song**, press **Play**, then open
**Mixer**. Each instrument track has its own strip, even when two tracks
use the same instrument. Automation tracks have no audio strip.

**Tracks** on the left lists the same tracks with their instruments. Click a
row, a strip or one of its controls to select the track. The selected strip has
a highlighted border and scrolls into view. Open **Inspector** on the right to
edit the track's name, instrument, color, exact volume and pan, and existing
sends. It is the same track inspector as in Arrangement.

Select **Master** to inspect stereo peaks and change the same gain as on
the master strip. Its **Effects** page edits the effects that every track and
return passes before that gain. Unpin the inspector to follow the selected strip.

### Mini Mixer in Arrangement

Open **Mini Mixer** in the bottom stripe beside Piano Roll and Automation.
If the stripe is below the window, scroll down over the edge of Arrangement
or collapse Keyboard and Note history. Scroll sideways inside the panel
to reach returns and Master. Scroll down inside a strip for additional sends.

The two mixers share selection, controls and playback meters. Selecting a
track here scrolls the timeline to it and keeps your clip selection. **Patch**
opens the instrument on that track. Use **M** to mute and **S** to solo.
Drag a send knob to change its level or press Escape to cancel. Open the full
Mixer for routing changes and the Master inspector.

### Returns and sends

**Add return** creates a return with a reverb, a delay or no effect. It gets a
strip between the tracks and the master, with mute, pan and volume but no solo.
Its first effect starts with only the wet sound, if it has a **Mix**. To send a track to it, select the track and
choose **Inspector → Routing → Add send**. A send starts at half level.
Drag **Level** and release to commit one edit. Escape cancels it. Any
intervening document edit also cancels the drag. **Enabled** switches the send
on or off and the bin removes it. **Pre-fader** takes
the sound before the fader of the instrument's channel. The volume, pan and mute
of the track always come first, so the notes of a
muted track are not sent either way.
A return can send to another return unless that would lead back to itself.
**Remove track or return** above the **Tracks** panel removes the selected track, or the selected
return and every send to it, as one undo step. A track's own automation goes
with it. Removal is refused while other automation, a Mod Grid module or, for a
return, a sidechain still points at it.

Tracks that play the same instrument share its voices and effects, but each has
its own volume, pan, mute and sends. What a track sends passes its own copy of
the effects, so only that track is heard in the return.

### Effects and Mod Grids of a strip

**Inspector → Effects** shows the effects of the selected return or the master, or
of the instrument that the selected track plays, in the order the sound passes
them. Tracks with the same instrument share its effects. **Add effect** puts a new
one last. The arrows move an effect and the bin removes it. Each is one undo step.
Click an effect to see its controls, which are the same as on a module card. The
page says which of them can be heard while you drag, if the effect uses them. Other
settings that it uses are heard after you release the control. An effect stays while automation, a Mod Grid or a clip still
points at it.

**Inspector → Mix** lists the Mod Grids that target the selected strip. Click a name
to open the grid at that track, or else at the first track it is assigned to.

### Balance and export

- Drag **Volume**, **Pan** or master **Gain** during playback. Escape cancels
  the preview. Release to commit the drag as one undo step.
- **Mute** changes the same setting as the arrangement's M button.
  **Solo** unmutes that track and mutes the others in one project edit.
  Switch solo tracks, or click the lit **S** again to return to the original mutes.
  Editing mutes separately or changing the track list ends this restore mode.
  Saving or exporting while soloed includes the current mutes. The restore
  state belongs to this session.
- The master shows left and right arrangement peaks in dBFS before device
  gain. The bars span −60 to 0 dBFS. They clear on Stop.

Choose **File → Export arrangement as WAV (48 kHz)…**. Compare the balance
and stereo placement with playback using the same output level.

## Commands and history

Open **Edit → Command palette** with Ctrl/Cmd+Shift+P and search for Analyze.
Use the arrows and history list in the transport to return to Patch Editor.
Ctrl/Cmd+Z undoes a project edit. Ctrl/Cmd+Shift+Z redoes it. Focused text
editors handle their own shortcuts first.

For D2, start with the connected [Connection Lab patch](#preview-an-instrument).
Hold A4, drag Cutoff through several values and release the dial. Undo once
to return to 1200 Hz, then redo and note the new value. Under **Connections**,
disconnect Oscillator 1 from Filter 1. Playback stops. Undo to restore the
cable, redo to remove it and undo once more. Play A4 again, then press Panic.
Save to a new `.ptz.zip` file and reopen it through **File → Open**. Check
the cable, Cutoff value and tone of A4 against the restored patch.

The [integration inventory](../../plans/studio/pert-ui-integration.md)
lists the available controls, limits and remaining local actions.

## Run

From the repository root, run the workspace package with the shared lockfile.

```bash
cargo run --locked
```

The remaining commands assume this crate's directory. Studio builds against the
pert-ui checkout in `../pert-ui`, beside this repository, with whatever it holds.
When its version changes, build once without `--locked` to update `Cargo.lock`.
Studio starts with system fonts unless the user has chosen others.
Headless `--capture` uses system defaults and ignores user preferences.
The test gallery uses Noto Sans from pert-ui-noto and
[Noto Sans Mono 2.015](tests/fonts/README.md) for stable comparisons.
The [embedded icon font](assets/pertylizer-font/README.md) is the same in
all three environments. The default renderer is GPU-backed. Linux native
windows require Wayland; other platforms retain pert-ui's experimental native
support.

For a headless CPU image of the actual mounted interface:

```bash
cargo run --locked -- --capture preview.png
```

Open an existing native archive with `--project FILE.ptz.zip`. The File menu opens
and saves native archives. On Linux x86_64 [Start](#start) and the File menu also offer
surviving autosaves after a restart. Module positions
are saved with the project and can be undone. Small pointer movements during
a title click leave the card in place. Pan and zoom remain local to Studio.

### Let an MCP client operate a lab window on Linux

`--mcp-ui` opens a Studio window that an MCP client can inspect, operate and
photograph. Use it to try the interface or to check a change in the real
window. It needs one lab flag, or `--project FILE.ptz.zip`, and refuses every other flag. The client
starts Studio itself:

```json
{"mcpServers": {"studio-ui": {
  "command": "/absolute/path/to/pertylizer-studio",
  "args": ["--mcp-ui", "--tracker-lab"]
}}}
```

The tools that start with `ui_` come from pert-ui, and those that start with
`studio_` tell what the interface does not show. Call `ui_info` first.

| Tool | Use |
|---|---|
| `ui_info` | Tells the windows, the tools and the project's `revision`. |
| `ui_inspect` | Finds components by `key`, `role`, `name` and more, and gives their `id`, value and place. `name_contains` also finds tabs, menu rows and tool window buttons by their text. Set `items` to get the rows of a menu or list, at most 100 and fewer when they are long (`item_count` counts all), and `properties` for what Studio reports. The key `note-editor` gives the Tracker's cursor, voices, automation lanes, held chord and visible notes, `song-tracker` the rows of every track, and `timeline` the Arrangement's visible tracks and clips. |
| `ui_input` | Clicks, drags, scrolls, presses keys, types, sets exact numbers and reveals, in up to 20 steps. The pointer is refused when something covers its target. |
| `ui_wait`, `ui_diff` | Wait for a component or a value, and compare with an earlier inspection. |
| `ui_hit_test`, `ui_check` | Tell what a press would reach, and list overlaps and other layout mistakes. `ui_check` needs a debug build. |
| `ui_capture` | Saves a PNG and returns its path. With `marks` the controls are framed and numbered with their ids. |
| `studio_activity` | Reads live Console history, newest first, even when hidden, paused or filtered. Pass `{}` to start a snapshot and `{"offset": N}` with the returned `next_offset` to continue. |
| `studio_measure` | Measures the audio that Analyze shows: levels, clipped samples, jumps, offset, stereo, loudness, onsets, pitch, octave bands, spectrum peaks and a level curve. Set `compare` to get the change from pinned capture A, and `save` to get a WAV file. A Mod Grid signal gives values instead of levels. |
| `studio_playback` | Tells how long the latest playback took to render, how many blocks were too slow and how many frames the audio device lacked. |
| `studio_layout_check` | Lists controls that are cut off for good and texts that are shortened. |

An error has the form `{"error": {"code": …, "message": …}}`. Those that Studio adds
have the code `application` and a `reason`, such as `no_audio` or `file_limit`. Opening
another project replaces every component, and ids from before answer `gone`.

To set a slider, a dial or a number field, use the step
`{"do": "set_value", "id": …, "value": …}`. It sets the exact number, as one
edit, or refuses it.

Each `studio_activity` entry contains `elapsed_ms` from session start, `source`,
`level` (Info, Warning or Error), `message` and `continued`. When `continued`
is true, append the following entry’s message, even across a page boundary.
A fresh request replaces the snapshot. It can include paths and messages
from earlier projects in the same Studio session.

Keys are named by what they type, such as `+`, `Primary+Z` or `ArrowDown`.

With `--project` the lab opens a copy in a temporary folder. **Save** changes the copy,
which is removed when you close the window. To keep your work, save it under another
name or in another folder. If other files lie beside the copy, the whole folder stays.

**Start UI MCP only with a trusted client.** The client can use the same
file controls as a person at the window, including opening and saving projects,
importing WAV files and exporting audio. Changes to files can outlive the lab.
The clipboard stays private to the process. Disconnecting stops playback
and leaves the window open.

[scripts/ui/studio_lab.py](../../scripts/ui/studio_lab.py) is a small client for
trials. It runs the lab on an invisible desktop with audio output off, and has
helpers for menus, text, drags, the status bar and pictures. From the repository
root, `python3 -B scripts/ui/studio_lab.py note-grid-lab --view "Note Grid"` lists
what the view shows. It needs `mutter` and `dbus-run-session`.

Analyze works there without audio output. Start **Play arrangement**, choose
**Freeze** and capture its tabs to see the last four seconds of the master. Call
`studio_measure`, or `lab.measure()` in the script, to get them as numbers.

`python3 -B scripts/ui/studio_lab.py song.ptz.zip --check` opens every view of a copy
of your project and lists what is wrong with the layout.

To measure what an edit does to the sound, render the same bars before and after:

```python
with Lab("mod-grid-lab") as lab:
    lab.render(first=1, bars=4)
    lab.pin()
    ...  # Edit the project.
    lab.render(first=1, bars=4)
    print(lab.measure(compare=True)["change_from_reference"])
```

Two renders of an unchanged project are identical, so any difference comes from
the edit.

The window tests need a desktop session:
`cargo test -p pertylizer-studio --test ui_mcp -- --ignored`

### Read a V2 archive over MCP on Linux

Build with `cargo build --locked -p pertylizer-studio`. Configure a trusted
local client to launch the binary with distinct anonymous stdin and stdout
pipes. For example, from the repository root use this server entry.

```json
{
  "command": "target/debug/pertylizer-studio",
  "args": [
    "--mcp-read", "--project", "corpus/v2-reference/native-projects/subtractive-voice.ptz.zip",
    "--allow-project", "--allow-analysis"
  ]
}
```

This process reads one immutable snapshot without opening a GUI or audio
device. Use absolute paths if the client starts elsewhere. No tools are
granted by default. Keep the arguments in the order shown. Use only
`--allow-project` for the overview. Adding `--allow-analysis` also grants
authored note analysis. Close the pipes or stop the process to revoke all
access. Relaunch to change grants or load later file edits. No write, UI,
audio, job or network capability is available in this mode.

1. Call `v2_project` with `{}`. Its counts cover tracks, instruments and
   patterns. The first page contains up to 32 pattern IDs. Pass the returned
   `next` object as `after` until `next` is null.
2. Call `v2_analyze_pattern` with `revision` from the overview and one
   `pattern` string from that page. The example's pattern `"11"` has four
   authored notes and an A minor candidate. The MIDI range, pitch class
   counts (C = 0) and chord candidates describe the written notes before
   arrangement or playback transformations. The limit is 4,096 notes.
3. On `invalid_cursor` or `invalid_selection`, restart with a fresh overview.
   `analysis_unavailable` means the pattern is absent or cannot be analyzed
   under the limit. Unknown or unauthorized tools are absent from discovery
   and fail direct calls.

The read-only process has its own tool catalog. In the existing graphical
`--mcp` session, `v2_project` still describes parameter nodes.

### Connect to a visible Studio window

To connect an MCP client to the same document as the visible Studio window,
build Studio and configure a stdio server whose command is the
`pertylizer-studio` executable and whose arguments include `--mcp`. Add
`--project FILE.ptz.zip` to select an archive at startup. Call `v2_project`
for the open document token, revision and stable node IDs, then `v2_parameters`
and `v2_read_parameter` for field paths, native values and display metadata.
`v2_write_parameter` accepts an expected revision and one JSON token in native
units as a string in `native_json`. For example, writing `"0.125"` to
`envelope /attack` requests 0.125 seconds. Opening another archive issues a
fresh document token. Tools remain available while tabs are detached or Studio
windows are minimized. After an edit is restored because its view could not
be updated, read the current revision before retrying. The V1 server retains
its own endpoint.

For MCP `2026-07-28`, use `server/discover` and attach the protocol version,
client info and capabilities to each request. An `initialize` request for
that version negotiates `2025-11-25` without catalog cache hints. Clients
using that handshake must honor the returned version. On Linux, pass the
desktop display environment to the Studio subprocess so its window can open.

For a static numeric field, `native_bounds` and its inclusion flags describe the
serialized domain in `native_unit`. `minimum`, `maximum`, `scale` and
`display_unit` describe the editor gesture. The field reports its current
`native_value` and `display_value`. Read `playback_class`, `playback_route`,
`core_check`, `adapter_check` and `effective_behavior` for the documented preparation
conditions and limits. Open the **Project parameters** tab to edit master
effects, return effects and modulation grid nodes. Instrument patch and channel
insert nodes appear in the Patch Editor. A script's active declaration supplies
its parameter names, units and limits.

## Try it

- Choose **Open example → Escape from Stockholm** on Start. Patch Editor then shows
  **Carpenter Pulse Bass**. The bundled song opens from its checked-in native archive. Both browsers and the canvas
  use its validated document. Select **Pad → Carpenter Strings** to see nine
  voice modules and three ordered channel inserts.
- Every card draws all the sockets its type declares, each with its short name:
  audio in blue, control in purple and gates in yellow. A connected socket is
  filled and a free one is a ring. Hover a socket or its name for what it
  carries and how many cables it has.
- On the bass, click the link count beside Cutoff or Amplifier Level on
  the card to highlight incoming cables and open **Routing** in an unpinned
  Inspector. Click a cable link to highlight it and reveal the other card.
  Under **Parameters**, click the Cutoff number to
  edit it. Enter applies the frequency and Escape cancels. The filter's seven
  dials and its model and mode selectors write to the selected V2 filter.
  In **Modules**, select **Oscillator 2 · Sine**. Its waveform, frequency
  (Hz) and pulse width (%) can be edited in Inspector or on the card. The
  row follows the selected waveform.
- Every module's card and Parameters rows are built from the V2 field register:
  dials, steppers, dropdowns and switches follow each field's type, travel, unit
  and default. A whole number with at most 128 values, such as Oscillator unison
  voices or MSEG segments, turns on a stepped dial; a register, mask or seed keeps
  a stepper for typing any value. Enter Envelope attack, decay and release in seconds on either. For
  a long attack, type 12 and press Enter. Arrays such as MSEG segments and SID
  steps are tables. Those with more than eight rows start closed.
- Some types draw their fields as one picture. Click a waveform button on an
  Oscillator, LFO or Sub oscillator, or use the arrow keys. Drag the A, D, S and
  R handles of an Envelope, or a hollow bend handle to curve Attack, Decay or
  Release using V2's ADR-0105 power-curve law. Drag a Mixer fader, or an MSEG
  node or its hollow bend handle. A drag writes all the fields it changed as one
  edit when you let go, and the dials and Inspector follow.
- Cards are grouped. Advanced groups start closed unless a field differs from its
  default. Click the info button to open the module's description. Hover over a card
  control to see what it does and where its dial travels. A Parameters row's help
  adds the native range and what V2 playback does with the field. The footer tells the category, and whether the type has a
  playback route.
- Drag module titles to move them, middle-drag or scroll to pan, and use
  Ctrl/Cmd+wheel to zoom. Fold either left panel independently. Drag a view tab
  out for a separate window and close it to redock.
- Save the native project from the File menu to retain filter edits. To hear a
  supported arrangement, choose **Export arrangement as WAV (48 kHz)…**. To
  render from the command line, specify the native archive, a new output path,
  sample rate and exclusive end tick. From the Studio directory:

  ```bash
  cargo run --locked -- --render-wav ../../corpus/v2-reference/native-projects/subtractive-voice.ptz.zip voice.wav 48000 960
  ```

- Run `cargo run --locked -- --conversion-report report.json` for the converter's
  full field-level report, including normalization, omissions and unqualified
  execution behavior.

## Workspace and components

Studio shares the root workspace's lockfile, build profiles, lints and CI.
Studio uses the project model (`perty-project`), the engine, the script compiler, the render
crate and the native file handling (`perty-files`) of this workspace.

Put reusable Studio controls in [src/components](src/components.rs).
The progressive knob takes a parameter and a logarithmic scale. The module
view chooses the scale and binds the parameter to the document. Keep generic
framework primitives in pert-ui and view-specific composition in `src/views`.

`src/app.rs` coordinates document mounting and `src/app/shell.rs` builds the frame.
`src/components/panels` supplies shared tool windows and Inspector pages.
`src/views/graph.rs` owns the canvas. Its submodules handle geometry, gestures,
painting and saved positions. Each editor supplies a scene and an adapter for
typed connections, validation hints and related nodes. The instrument adapter
lives in `src/views/patch.rs`.
`src/views/module_frame.rs` renders the card around editor content.
`src/views/style.rs` keeps the metrics used by cards, sockets and hit testing together.

`src/views/module/spec.rs` projects V2 metadata into Studio. `ModuleType` supplies
names, categories, declared ports and the continuous parameters offered by
Script and Mod Matrix. `ModuleSpec` reads the current node and any hosted Scripts.
Each group carries its own node ID. Slot numbers qualify labels and UI keys only.
`sockets` builds the card and browser presentations of each port. The graph
adapter resolves connected endpoints and decides how to handle undeclared ports.

`field` reads values, defaults, units and ranges from the register or Script
declarations. `plan` places the fields. `build/controls.rs` binds them through
`binding` for both cards and outline rows. `build/layout.rs` arranges the controls.
`inspector` projects field details from the same specification on each refresh.
Future V2 adapters should use the existing typed
Application operations rather than recreate save, history or musical authority.
Studio uses the V2 archive codec for native I/O.

## Local pert-ui development

To try an API-compatible checkout alongside the repository, run this from
the repository root in a disposable worktree. Cargo updates the lockfile
for the path override. Keep that local resolution out of commits.

```bash
cargo --config 'patch."https://github.com/pertyjons/pert-ui.git".pert-ui.path="../pert-ui/crates/ui"' \
  --config 'patch."https://github.com/pertyjons/pert-ui.git".pert-ui-extras.path="../pert-ui/crates/extras"' \
  --config 'patch."https://github.com/pertyjons/pert-ui.git".pert-ui-noto.path="../pert-ui/crates/noto"' run -p pertylizer-studio
```

`pert-ui-checkpoint.json` records the original prototype checkout for historical reference.

## Trying the Filter and LFO pilot

Open an instrument and choose **Add module**. Search for “modulation” to see
the LFO description and create one. Its card and the **Parameters** tab share the
same project values. Click a numeric readout to type a value, press Enter to
apply it, or Escape to cancel. Rate starts at 1 Hz. Try 0, 0.125 and 128 Hz.
LFO Rate has a progressive dial: each decade from 0.01 Hz to 1 kHz takes an
equal share of its turn, its track widens along the turn, and from 20 Hz, where
modulation is heard as sidebands, it is drawn in the warning colour. Its
scale never changes, so the same drag moves the rate by the same amount before
and after typing 128 Hz. A typed rate outside the scale keeps its value, and a
dot beyond the nearer end shows it. On other dials, typing outside the initial travel extends that
dial for the current view. On a continuous dial with extended travel, an
inner arc marks the usual range and a tick marks the reset value.
Double-click a Filter or LFO knob, or focus it and press Backspace, to restore
its exact creation-preset value. The register holds a default for every field except
the Sampler's map, so this works on all modules. **Reset parameter** lists the
selected module's fields that differ from their defaults. In an open filter mode or filter model list, or a waveform list in Inspector,
move the highlight to read the description for that option. Filter percentages accept display units, so entering 24 sets the stored
ratio to 0.24.

On the Stockholm bass, follow the number beside Cutoff to inspect its incoming
cables. Selecting a cable row highlights the cable and the card at its other
end. The **Connections** picker lists removable voice cables. Studio edits this song through its V2 document owner.

In a song instrument, use **Add module** to create an Oscillator and a Filter.
Drag the Oscillator output to the Filter audio input, then drag the Filter
output to the Amplifier audio input. An input plays the sum of its cables, and a
cable may lead back to an earlier module: the cable that closes the circle is
heard 64 samples later. The **Connections** menu lists
available routes with the module and port names shown on the patch for keyboard selection. Hover over an input
during a drag to see whether the cable can be added. Escape cancels.

**Add module** also offers a Mod matrix. Its card lists its routes, each with a
source, an amount dial, an On switch and a destination, followed by one
**New route**. The From and To dropdowns list None, then the macros and each
module's outputs or parameters under a heading of their own; a chosen one reads
as "LFO 1 › Out". Choose a source and a destination there to add a route. The
status beside each route says whether the owned-patch path plays it, and its
tooltip says why not. Run `cargo run --locked -- --connection-lab`, add an LFO
and drag its output onto the Filter's **Cutoff CV** to connect a direct control
cable. The Amplifier's **Pan CV** refuses a direct cable. A drag never creates
a modulation route. Use the matrix card to assign one explicitly. A route marks its
source socket with a square and its destination dial with a small grid. The
eye button on a route selects the matrix and outlines the cards the route
joins.

**Add module** also offers a Script, which has four outputs. A route in a Mod Matrix can also
have one: the pen on the route puts a Script in place of its source, and the amount of the
route scales what it computes. **Edit source** on a Script card or a route opens the
**Script** panel on the right. The line under the source reports compilation
errors as you type. The card has a socket for each input and output of the Script.

Type a name or press **Ctrl+Space** for YAMS suggestions. Use **↑** and **↓**
to select, **Enter** to accept and **Esc** to dismiss. In a `src` declaration,
type a dot after a module name such as `flt-1` to see its available outputs
and dial parameters. The editor shows the active argument inside a function
call. Scripts with unsupported text such as CRLF line endings open in plain
text mode without completion to preserve their source.

A module reference such as `lfo-1.out` or
`flt-1.cutoff` reads the node its binding names, and the **Bindings** table lists
one row per reference with a dropdown of the graph's outputs and settings under a
heading per module, the parameters of other Scripts and a constant. An audio Script can also
read audio outputs. An unbound reference is marked, and **Use …** offers the module of that
name and number for you to confirm. Nothing is written until **Apply**, which
stores the source and its bindings as one edit; a source that does not compile
may be applied, and the panel says the Script will not run until it does.
**Revert** reads the Script from the project again.

Run `cargo run --locked -- --connection-lab` from this directory
for a smaller starting patch. Use File → Save to write a native project archive.

File → Export arrangement as WAV renders the current revision at 48 kHz. The
command line also accepts the sample rate and exclusive end tick. For example,
from this directory run:

```bash
cargo run --locked -- --render-wav ../../corpus/v2-reference/native-projects/subtractive-voice.ptz.zip voice.wav 44100 960
```

Choose a new output file. A project with unsupported arrangement features
remains available for editing and Studio reports the render refusal. **File →
WAV export** shows how far the export is and cancels it. The status bar says
when the file is ready, and the next export can then start. An export never
replaces a file, and one that fails or is cancelled leaves no file behind.

## Verification

From this directory:

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Headless interaction tests exercise real pointer input, cancellation, tab changes
and retained module layout across simulated detach/redock. The capture command
uses the same mounted tree as the native application.

### Arrangement meters

Open Mixer during arrangement playback. L and R show post-fader sample
peaks in dBFS. OVER means the peak exceeded unity. Shared lists the IDs
of tracks heard through one instrument channel. A missing rendered channel
has no reading, while a silent channel shows −∞. While an edit is swapped
in, only master has a reading. **Meter gap** means that frames are missing
from the reading. Analyze uses its own
capture queue and can remain frozen while Mixer follows playback.

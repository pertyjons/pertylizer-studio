# Roadmap

This file sets the order of Studio work and lists the engine obligations that
are still open. Active task state belongs in [Studio work](studio/NEXT.md).
It continues the Core V2 roadmap from the repository this workspace was split
from (`pertylizer@3363410e:plans/v2/ROADMAP.md`). The phase history, exit
reviews and evidence stay there.

References written as `pertylizer@3363410e:<path>` name a file in that
repository at that commit.

## Selected Studio work

[Tracker](studio/tracker-plan.md) T1–T5 are done, including live Record. Listening on
hardware remains, see [Studio work](studio/NEXT.md#tracker). Note Grid's first
interaction works, and all twelve module types are checked in arrangement playback.
Saving and reopening in an ordinary window and listening remain, see
[Studio work](studio/NEXT.md#note-grid). [Mod Grid](studio/NEXT.md#mod-grid)
has a first version with the same checks remaining.

## View priorities

Give each missing or illustrative view a working first version before polishing
individual editors. Follow this order across Studio, including views embedded
in existing editors.

| Priority | View | First working interaction |
|---|---|---|
| 1, done | [Tracker](studio/tracker-plan.md) | Enter and edit notes, then switch to Piano Roll and see the same pattern changes. |
| 2, first version | Note Grid | Open a pattern's Note FX graph, connect nodes, edit a processor parameter and return to the pattern. |
| 3, first version | Mod Grid | Connect a modulation source to a target and inspect the assignment in its project or track scope. |
| 4, first version | Samples | Browse project samples, view the waveform, audition a sample and edit its loop. |
| 5, first version | Sample Map Editor | Assign samples to key and velocity ranges and audition the mapping. |
| 6, first version | [Analyze](studio-analyze.md) | Inspect a real render in an oscilloscope and spectrum view and compare A/B references. |
| 7, first version | [Automation](studio/NEXT.md#automation) | Edit an automation curve in Arrangement and hear the result during playback. |
| 8, first version | Settings | Inspect and change audio device, MIDI and application settings. [MIDI input](studio/midi-plan.md) monitors notes on Linux. |
| 9, first version | Activity Log | Inspect and filter actual events, warnings and errors. |

[Tracker](studio/tracker-plan.md) is built (T1–T9): the shared editor and step entry, loop
playback and live recording, note expression and commands, automation lanes, and every
track of the arrangement at once.

For each view, exercise the interaction from its Studio entry point with real
project data or live application state. Add missing Application operations
as part of each view. Verify undo, redo and save/reopen for project edits.
An example display alone leaves the view open. Defer advanced controls until the views are usable.

[Mixer 2.0](studio/mixer-2.md) is completed: channel meters, send editing and
the Arrangement Mini Mixer. The [Mixer backlog](studio/NEXT.md#mixer-backlog)
holds the listening checks and further mixer work.
A first version does not close the outstanding checks of its view.

## Musical demonstrations

Keep the five demonstrations as end-to-end checks. Outstanding listening
checks remain open while work on the views proceeds.

1. **Play a patch.** Connect oscillator → filter → amplifier, hold a note and
   change cutoff. The step passes when the player hears the timbre change and the
   note release, and Studio explains a patch it cannot play.
2. **Edit with confidence.** Undo a whole knob drag in one action, restore a
   removed cable, then save, reopen and play the patch with the same connections
   and settings.
3. **Write a phrase.** Place, move and resize notes for one instrument in Piano
   Roll. Loop a bar and hear pitch and duration edits on its next pass.
4. **Arrange a song.** Place phrases for two instruments on a timeline and reuse a
   pattern. Edit the pattern and verify which placements change.
5. **Mix and export.** Balance the two parts in Mixer and export the song. Listen
   back to verify the arrangement and relative levels.

## Open engine obligations

Carried over from `pertylizer@3363410e:plans/v2/NOW.md`, where the full record
is. Their status was not reassessed at the split. Each blocks the first consumer
that depends on it.

| ID | Obligation |
|---|---|
| P03-R004 | Note-index and generation widths are checked and fail closed, but are not endurance-qualified against a real live workload. |
| P07-R001 | Verify saved Note Grid and note-processor rack playback path by path: ordering, timing, identity and source bounds. Every module type has one checked arrangement path; [the inventory](studio/note-grid.md#verification-and-first-playable-slice) lists what is still open. Check editing and playback separately in the [Note Grid walkthrough](studio/NEXT.md#note-grid). |
| P08-R002 | Saved multiple terminals, module-input fan-in, implicit cyclic feedback and additional distortion modes are refused by name. Define each route's law and graph representation before lifting its refusal. |
| ADR-0022 | How the clock of a device relates to engine time is not decided. Physical timing and native input need checks on real hardware. |

## Settings that every source can move

The goal is that almost every numeric setting can be moved by its knob, automation, an LFO, a Mod Grid
and YAMS while it plays. A setting joins with a `moved_range` in the
[parameter table](../crates/project/src/authoring/parameter_domains/v2-parameter-domains.csv), and
[SOUND-INV-023](../docs/specs/spec-sound-core-render-contract.md) says how it moves. Today 40 of the
384 numeric settings that play have one, in nine modules. What remains:

- **Delay lengths.** They change once per quantum, in steps that would probably be heard as a buzz.
  They need a smooth transition first.
- **Linear frequencies**, such as the shift of Frequency Shifter. They need their own law for how far
  a source moves them.
- **Modules with their own controls, or with settings kept in their state:** the oscillators,
  Multimode Filter, Modal Resonator, Spatial Panner and Vocal Tract.
- **Filters with feedback.** Test that each one is stable while it is moved before it gets a range.
- **The other settings**, module by module, when their kernel reads them from the prepared record.

Two simplifications to make along the way:

- **Let each module kind say how it takes new settings.** `same_tables`, `NodeState::serves` and
  `follows_slots` are three hand-written lists of node kinds. As part of `NodeDeclaration`, a new kind
  has to answer them. Do this before more modules join.
- **Read the automation lanes in one place.** `declare` and `collect_events` in
  [automation.rs](../crates/render/src/owned_patch/automation.rs) walk the same lanes separately. One
  iterator can serve both.

## Open questions for the owner

The audit of December 2026 is closed. Its faults are fixed, and the [rules](../docs/specs/README.md)
describe what is built. These questions remain:

- Should scripts be able to read `beat`, `age`, `gate` and similar names while playing, and write
  `out2` to `out4`? The bundled project "YAMS Script Lab" uses `out2` and does not play today.
- A pattern loop starts a held note again after a seek or an edit. An arrangement leaves it silent
  until its next start. Should both do the same?
- **Apply** in the Record panel removes the whole take, also the passes that were not chosen. Should
  they be kept?
- Should Studio remember the keyboard octave?
- One MCP interface: [postponed](mcp/single-interface.md).

## Known limits

- When recording stops, a key that is still held ends where the worker last read the clock. That can
  be one audio block too early, or later when a render is slow.
- If the render worker panics while it records, the take is lost.
- A pattern loop has 128 places for events within 64 frames. When very many notes start and end
  together, one can be left out, with a message. An edit or a seek at such a moment can affect a
  note for about a millisecond.
- A MIDI expression message that cannot fit for the entire chord is refused. Playback continues
  with the previous value and keeps room for key releases.
- A knob that is held can lose one block of 256 frames when another edit arrives at the same time.
- Nothing has been run on Windows or macOS.

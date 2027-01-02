# Host I/O

How Studio opens, runs and closes an output device, and how a playing song receives commands and
edits. The code is in `crates/studio/src/app/playback/` and `crates/engine/src/host/`.

## The device

- **IO-INV-001** — One owner opens, runs and closes the device outside the audio callback. Each
  stream has its own number, which is not used again. What belongs to an earlier stream does
  nothing to a later one.
- **IO-INV-002** — Closing ends the callback first and frees memory afterwards, never on the audio
  thread. Another rate, layout or block size is a new stream. A callback larger than was prepared
  is silenced and ends the stream. A failed preparation leaves the project and the playing song
  as they were.
- **IO-INV-003** — A chosen device, rate or period is never replaced by another one. A device that
  does not report its block size, or a name that fits several devices, is refused.
- **IO-INV-004** — A lost output device ends playback and shows the first cause. A recording keeps its
  notes. Nothing starts again by itself.
- **IO-INV-006** — The output shows its rate, its period, missing frames and the cause of a
  failure. The callback only writes to memory prepared for it.

A worker thread renders blocks of 256 frames into a ring of 8192 stereo frames. The callback only
copies finished frames. It never renders, allocates, locks or logs.

- **Backend.** CPAL on ALSA under Linux, with the system default or `alsa:pipewire`. Other
  platforms are refused for now.
- **Format.** Stereo `f32`. Automatic rate tries 48, 44.1 and 96 kHz. A period of zero or above
  2048 frames is refused.
- **Render ahead.** Playback starts with three periods in the ring, at least 768 frames. In an
  arrangement the target rises after missing frames or slow blocks and falls again after 64 good
  ones.
- **Output.** The gain is 0.125, and samples are limited to the range -1 to 1. Old, missing and
  non-finite frames play as silence. Missing frames are counted.
- **Failure.** A backend error, a wrong callback size or 500 ms without consumed frames ends
  playback.
- **Close.** Dropping the stream joins the ALSA worker before the ring is freed. A test pins the
  CPAL and ringbuf versions that this relies on. If the callback cannot be shown to have ended,
  its memory is kept and the output stays closed until Studio restarts.

Studio opens no audio input. It does not measure physical latency and claims no
placement against hardware time.

## Playing an arrangement

`SessionControl` and `SessionAudio` are the two halves of a compiled session. The control half
prepares commands off the audio thread. The audio half renders and applies them at quantum
boundaries, in the order they were sent. Everything that the audio half is done with goes back to
the control half to be freed.

- A stopped session keeps its position while the engine clock goes on. Play starts from that
  position. A Stop at the same time as a Play cancels it, and there is always room for a Stop.
- A command that arrives too late is refused, not applied later. A refusal changes nothing.
- A render failure silences the output and closes the session.

**Edits while playing.** An edit that does not change the sound leaves playback alone, and a change
of a value that the plan can take is sent to it. For other settings Studio compiles only the graph,
under the identity of the running plan. If the two plans differ in nothing but values, and the
state and memory of every node serve both, `SettingsUpdate` exchanges them between two quanta:
notes, tails and automation go on. A value that a voice takes when its note starts changes with the
next note. For every other edit Studio compiles the edited project and replaces the running plan
through `PreparedPlanReplacement`. The new plan starts at the same song position, and the old one fades
out over `Q` frames. Sounding notes end with the old plan. If the session is busy, the caller
tries again at a later block with the same plan. If the edit moves the end before the playhead,
playback stops or repeats as it does at every end. A refused edit leaves the running plan alone.

**What is not in a voice goes on.** Effects on channels, returns and the master, and the modules of
Mod Grids, keep their state and memory through the change, so echoes, reverb and LFOs run on. The
new plan must have the same module, and its state must fit by the same test as for new settings. An
effect of another kind, or with a memory of another size, starts afresh. So do voices and all YAMS
scripts (including Control Scripts hosted inside a Mod Grid, as an explicit exception to ADR-0111
preserving SOUND-INV-028).

**Meters and scopes.** `SessionAudio::render_observed` passes the rendered quanta on. Analyze
follows to the new plan when the fade begins, and reads the new sound before the fade gain. The
mixer meters get new readers when the fade is over; during the fade only the master is measured.

## Live keys

`LiveInputStream` plays the keys of the user interface in previews and pattern loops. It owns one
plan and one live producer, and keeps track of held keys and the pedal. A newer parameter value
replaces one that still waits. Stop and panic always have room.

A preview or a pattern loop takes new settings in the running plan, as a song does. For an edit of
modules or cables it gets a new stream. The old one fades out over `Q` frames, effects keep their
state by the same rule as in a song, and the loop goes on from the same place. Held keys and notes
start again there. Bend and controllers of a keyboard stay where they are, and sustain starts from
rest until the pedal moves again. A patch that cannot play leaves the old stream playing, with the reason shown.

- **IO-INV-007** — On Linux a user can connect one ALSA Sequencer input.
  Each connection owns its event and failure mailboxes. Loss ends its held
  notes and requires an explicit reconnect. Healthy output and a playing
  pattern continue. Neither MIDI traffic nor reconnect enables audio.

Live channel bend spans two semitones each way. Bend and polyphonic pressure
address sounding identities on the sending source and channel. Controller
nodes are instrument-wide. CC1 feeds both Mod Wheel and CC1 nodes. Channel
pressure feeds Aftertouch. The last writer owns each replacement until
reset. The host reserves CC64 for sustain. It does not feed CC64 nodes. The live stream refuses an
expression message as a whole if there is too little room for the affected
voices and controller nodes. Existing values and release reservations survive.

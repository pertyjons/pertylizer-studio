# Decisions

The choices that shape Pertylizer Studio, and why they were made. What the program does is in the
[rules](../specs/README.md). Code and comments name a decision by its number.

Write a decision here when a choice is hard to change later or when a reader would ask why: the
file format, a protocol, a new dependency, `unsafe`, or something the user has decided. A few
sentences are enough. Take the next number, **0122**. If a decision changes, change the text;
git keeps the old one. Other choices need no entry.

Until December 2026 each decision was a long document. They can be read with
`git show 964e55c:docs/decisions/INDEX.md`. The code of the former application, its measurements
and its older decisions are in `pertylizer@3363410e`.

## The engine

- **ADR-0001, ADR-0037 — A fixed quantum of 64 frames.** Everything is rendered in pieces of the
  same size, live and offline. The sound then does not depend on the block size of the device. 64
  frames keep controls quick (1.3 ms at 48 kHz) at a reasonable cost.
- **ADR-0004 — Nodes through a prepared table.** The render loop calls each node through a function
  pointer that admission has prepared. A direct call was measured as about 7 % faster, but then
  each new node would change the loop.
- **ADR-0005, ADR-0041 — Shared buffers, interleaved.** Buffers are reused as soon as nothing needs
  them. A mistake there is hard to hear, so a test compares with rendering without reuse. A stereo
  signal is one interleaved region.
- **ADR-0021 — Refuse before playback.** Limits are checked when a plan is prepared. A plan that is
  too large is refused with the reason, instead of losing something silently while it plays.
- **ADR-0038 — Queues out of the engine.** Data for display may be lost when nobody reads it, if the
  loss is counted. Results that somebody waits for may not.
- **ADR-0040, ADR-0104 — Our own DSP.** The engine has its own code for all sound and depends on
  nothing from the former application. Its behaviour is described by its own tests.
- **ADR-0119 — Shared values live in `perty-core`.** The project and the engine had their own copy of
  each module choice, and render translated between them. Now a choice is written once, with its
  saved name, its name on screen and its help. `perty-core` therefore uses `serde`.
- **ADR-0033 — A circle of cables has one late cable.** Circles used to be refused. Now the cable
  that closes one is read a quantum of 64 frames late, as modulation is, so a user can patch
  feedback in a voice. Feedback that needs a shorter time belongs inside a node or an audio script.
- **ADR-0080 — Mono only when asked.** Stereo becomes mono only through a node in the graph, so
  nothing loses a channel by accident.
- **ADR-0106 — Oversampling per instrument.** One converter after the voice sum is enough for all
  voices, and effects and mix stay at the ordinary rate.

## Time, events and notes

- **ADR-0032 — Time is a count of frames.** Engine time counts from the start of the stream. The
  position in the song is another type. Whole numbers make the placement exact.
- **ADR-0053 — Where a time comes from.** An event says if its time comes from the timeline, was
  measured by a device, was the time of arrival, or was made by a test.
- **ADR-0023 — Order at the same sample.** The order follows the producers: session, timeline, live.
  Ordering by the kind of event could release a note before it starts.
- **ADR-0043, ADR-0046, ADR-0116 — Events are never moved for room.** An earlier design moved events
  to a later quantum when one was full, which could change their order. Now each producer has a
  fixed share that is checked before playback. Only an event that arrives late is moved, to the
  first possible frame.
- **ADR-0047, ADR-0048 — Notes have identities.** A release names the note it ends, not the key. A
  release that is late can therefore never end another note. Each plan has its own table.
- **ADR-0049 — Tempo ramps are linear in the length of the beat.** That needs only the four basic
  operations and gives the same result on every machine.
- **ADR-0050, ADR-0051 — Seek.** A seek is prepared aside and adopted whole. All parameters are
  restored to what they would have been. A note that spans the new position is silent until its
  next start, so its gate is restored as closed.
- **ADR-0022 — Physical latency is open.** How the clock of a device relates to engine time is not
  decided. Until it is measured, Studio claims nothing about it.

## Sound

- **ADR-0006, ADR-0007 — Parameters are combined in one place.** Automation, controllers and modulation
  are combined in the slot of the parameter, so all modules behave alike.
- **ADR-0008 — Seeds.** Scripts get their seed from the project and their identity, and random modules
  from their identity or a saved seed. A song therefore sounds the same each time.
- **ADR-0025 — Tuning.** A note names a key. The tuning of the project turns it into a frequency when
  the plan is prepared. Another tuning needs a new plan, which is fine for something that is seldom
  changed.
- **ADR-0026 — Samplers.** An ordered list of zones, and the first that fits plays. One prepared copy
  of the audio serves all voices.
- **ADR-0042, ADR-0105 — Envelopes.** Segments have an exact length in frames and are straight unless
  a curve is set. This differs from the former application on purpose.
- **ADR-0058 — Voice stealing.** The taken voice fades before the new note starts, which avoids a
  click. The new note keeps its length. The same key can instead be struck again at once.
- **ADR-0059, ADR-0107 — Velocity.** The envelope, the voice output and the filter each have their own
  sensitivity to velocity.

## Playback

- **ADR-0009, ADR-0082, ADR-0115 — An edit while playing starts a new plan**, unless it only
  changes values that the running plan can take. The old plan fades out
  over 64 frames and its notes end. A loop and a held key do the same, and start their notes again.
  Carrying voices over was built and removed: it was a lot of code for a small gain.
- **ADR-0111 — Effects and Mod Grids run on** through such an edit, because a restart was clearly
  heard. Their state is copied, since the old plan still plays while it fades out. Hosted Mod Grid
  Control Scripts are an explicit exception: like all YAMS scripts (SOUND-INV-028), their VM state
  starts fresh on a new plan.
- **ADR-0114 — Written notes or live notes.** One stream has one kind, never both.
- **ADR-0061, ADR-0064 — Two halves.** A session has a half that prepares and a half that renders.
  Nothing is allocated, freed or locked on the audio thread.
- **ADR-0036, ADR-0063 — One owner of the device.** Studio never changes to another device or rate by
  itself, and starts nothing again after a failure. Under Linux the memory of the callback is freed
  after its thread has been joined.
- **ADR-0027, ADR-0084, ADR-0089 — Meters only listen.** They read declared points in the plan, may
  miss frames, and can never stop an edit.
- **ADR-0117 — One take in memory.** Studio records keys over a loop and applies the take as an
  ordinary edit. There is no audio recording.

## The project

- **ADR-0013, ADR-0018 — What is saved.** The music and the layout of the editor are saved. Playback,
  preferences and scroll positions are not.
- **ADR-0014, ADR-0118 — Identities.** Each thing has a number in its project. Nothing is copied
  between projects, and there are no preset files; the user decided this in December 2026.
- **ADR-0015, ADR-0019 — One undo history of whole documents.** This is simple and takes memory, which
  is why the number of steps is limited. All edits share it, whoever makes them.
- **ADR-0016, ADR-0017 — One strict file format.** A ZIP archive with a version. An unknown field or
  version is refused, so a file is never half understood. Audio is stored in the project under the
  digest of its content.
- **ADR-0121 — Project format may break during `0.0.0`.** While Pertylizer Studio is in active
  development (`0.0.0`), the `.ptz.zip` file format need not remain backwards-compatible. Breaking
  schema changes bump the archive version so older files are refused cleanly (ADR-0016, ADR-0017),
  and bundled example songs and test fixtures are updated in the same change. If an older format
  ever needs migration later, it belongs in a separate converter rather than in-app compatibility
  shims.
- **ADR-0034 — Tracks share instruments.** Several tracks can play one instrument. Volume, pan and
  sends belong to each track.
- **ADR-0035 — An edit is whole or nothing**, and names the revision it was made for.
- **ADR-0112 — Seed 1.** Every project carries a mandatory seed; fresh projects default to 1. That
  default value must not change.
- **ADR-0113 — Node slots of patterns** are made with their first lane and with a binding for each
  placement, so that nothing is left unbound without notice.

## MCP

- **ADR-0039, ADR-0109 — One local client** over standard input and output. No network and no second
  client.
- **ADR-0108 — Protocol versions.** A client that starts with `initialize` gets 2025-11-25, and one that
  uses `server/discover` can get 2026-07-28.
- **ADR-0110 — `--mcp-ui`** gives a trusted client the window of a lab or of a copy of a project.

One common interface for all of this is proposed in
[the MCP plan](../../plans/mcp/single-interface.md). The user postponed the decision.

## MIDI input

- **ADR-0120 — ALSA Sequencer on Linux.** Studio directly uses the same alsa 0.11.0
  already shipped with CPAL. Sequencer supplies framed events and reports a lost
  subscription even while idle. One worker owns a nonblocking handle and joins
  on disconnect. No foreign callback retains Studio memory. Port addresses are
  transient, so connections last only for the session.

## Numbers without a decision here

These were withdrawn, replaced, never written, or about the former application: ADR-0002, ADR-0003,
ADR-0010, ADR-0011, ADR-0012, ADR-0020, ADR-0028, ADR-0029, ADR-0030, ADR-0031, ADR-0044, ADR-0045,
ADR-0052, ADR-0056, ADR-0057, ADR-0077, ADR-0086, ADR-0101 and ADR-0102.

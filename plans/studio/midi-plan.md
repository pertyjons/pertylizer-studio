# MIDI in Studio

Proposed sequence. No backend has been chosen. The first milestone is to select
one Linux MIDI 1.0 input, play the current instrument, record a phrase over a
pattern loop and hear the notes again after reopening the project.

[Settings](settings-plan.md) deferred MIDI. This plan owns that work.
The [host rules](../../docs/specs/spec-host-io-lifecycle.md) and
[recording rules](../../docs/specs/spec-recording-takes-and-commit.md)
describe today's behaviour. Update them as each step ships.

## M1. Play an instrument

1. **Prove the path without hardware.** Feed timestamped messages from a
   test source through Studio to both audition and pattern monitoring.
   Reuse the checked values in `crates/core/src/midi.rs`. Decode Note On,
   Note Off and velocity, including zero-velocity Note On as release. Reject
   malformed messages without touching held keys. Count unsupported messages
   separately. No clock, SysEx or controller actions in this step.
2. **Choose the backend.** Check port identity, timestamps, message framing,
   unplug notification while idle and how to stop callbacks before freeing
   their state. Demonstrate these on Linux before committing to a library.
   Get owner approval before changing shipped dependencies or adding unsafe
   code. Keep device handles, enumeration and teardown in Studio.
3. **Connect explicitly.** Settings → MIDI starts Off. Offer Refresh, one
   input, Connect and Disconnect, connection status, last error and an
   activity indicator independent of the instrument filter. Keep selection
   session-only. Refuse ambiguous ports, leave a working connection intact
   on failed preparation and require explicit reconnection after loss.
   Closing Settings leaves the connection alone.
4. **Route once.** Show the destination. Follow the on-screen keyboard's
   audition target or the fixed pattern monitor target. Respect instrument
   channel, key range, transpose and velocity rules once. With no playable
   target or during arrangement playback, show why monitoring is unavailable.
   Incoming notes never start transport, enable disabled audio, edit a pattern
   or follow text focus. Use the existing audio output owner.

### Ownership and failure

Keep one producer for `LiveInputStream`. Give the input callback a bounded,
preallocated queue to the worker. Merge with UI input there in a deterministic
order, preserving each source's order and using a fixed tie break. Do not
poll through UI redraws. Keep rendering and callbacks free of allocation,
locks, logging and device management. Leave the output callback copying audio.

Give each connection a fresh generation, separate from UI keys. Track each
accepted press by source, channel, original note and onset identity. Match
repeated presses oldest first. Track filtered or refused presses too so their
releases cannot end another press. Bound this bookkeeping. Release against the
original destination even after edits. On target replacement end old notes
and consume their later releases. Drop stale events after reconnect or stream
replacement. Do not reuse a held key as a new onset.

Reserve release capacity downstream. Provide an independent signal for loss
or overflow even when the input queue is full. On lost ordering, exhausted
tracking or unplug, invalidate that generation, clear pending events, release
its voices and reset its controls. Show the cause and require reconnect.
Leave UI keys and the loop running where the output is healthy. Preserve
global Stop and Panic under load. On output loss follow the host shutdown
rules. Test simultaneous UI and MIDI unisons, repeated notes, two channels,
target changes, late callbacks, full queues, unplug while holding a chord,
and reconnect to a port with the same name.

## M2. Record notes over a loop

Use the existing Record panel, count-in and armed target. Feed the same
ordered events into capture before monitoring, including a key that cannot
sound. Capture the original performance once. Check replay for doubled
transpose or velocity processing. Show that only notes and velocity are
enabled before arming. Keep controllers disabled until M3.

- Establish a monotonic arrival time at ingress. Map it to the existing
  recording clock using consumed output frames and the stream generation.
  Document the mapping and rounding before wiring hardware. Schedule sound
  at the next available render opportunity. Never rewrite queued audio or
  use render-ahead as the player's position. Keep the existing late-event
  rules. No compensation for physical latency.
- Establish known initial key state before arming. Exclude keys held at
  the start. Close open notes on stop. On input loss or overflow stop
  capture, mark it incomplete, keep accepted notes for review and explain
  the loss. Refuse connection changes while armed or recording.
- Test with a fake clock across count-in, a loop wrap, timing ties, delayed
  delivery, different output periods and render-ahead depths. Exercise
  capture overflow, output loss and an input disconnect with keys down.
  Check pass choice, snap, Overdub, Replace, one undo, redo, save and reopen.
  Tracker and Piano Roll must show the same applied notes. MIDI step entry
  is a separate editor feature.

**Hardware check for M1 and M2.** Record the device, backend, rate, period
and render-ahead. Play soft and loud chords, release, record across a wrap,
listen back and unplug during a second take. Verify silence from released
keys, a recoverable take and explicit reconnect. Report measured input to
sound delay separately from software placement tests. Leave unmeasured
physical timing open under [ADR-0022](../../docs/decisions/README.md).

## M3. Add expression one control at a time

Start with sustain (CC64), then pitch bend, modulation wheel and other CCs,
then channel and polyphonic pressure. Verify that each control reaches its
intended voice or modulation source. Test channel isolation, pedal release,
bend centre, both extremes and reset on disconnect. Establish the bend range
before enabling it. Check interactions with UI sustain and sequenced notes.

Resolve the [pitch bend overflow issue](../ROADMAP.md#known-limits) before
enabling bend. Try replacing a pending bend for the same source and channel
only between note or pedal transitions. Test a flood across those boundaries.
If ordering cannot be kept, use M1 input recovery. A full bend queue must
never terminate playback or prevent release.

Start with monitoring outside Record. Before arming, require neutral controls
and explicitly switch to the notes-only mode of M2. Explain which controls
will be inactive. Never silently strip a captured controller to make Apply
succeed. Keep key-up as the end of a recorded note. Enable recording for
each control only after proving faithful pattern representation, pass
selection, undo, playback and archive round trip. If representation is
missing, keep that control out of Record pending a separate decision.

## Later work

- **MIDI Learn.** Bind a controller to an eligible live parameter. Show
  conflicts, allow removal and test pickup without a jump. Decide where
  bindings belong before persisting them.
- **MIDI Out and sync.** First send a phrase to one explicit destination
  and verify note cleanup on stop, seek and loss. Then decide clock ownership
  and test drift, transport and feedback prevention on hardware.
- **Standard MIDI files.** Define track, channel, tempo and controller
  conversion. Report unsupported data before import. Round-trip a phrase
  and compare musical positions and velocities.

These are independent follow-ups. No project format, saved value semantics
or MCP changes are assumed. Obtain owner approval before changing any of them.

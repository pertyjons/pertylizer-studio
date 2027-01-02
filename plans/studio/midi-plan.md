# MIDI in Studio

Linux input uses ALSA Sequencer (ADR-0120). The first milestone is to select
one Linux MIDI 1.0 input, play the current instrument, record a phrase over a
pattern loop and hear the notes again after reopening the project.

[Settings](settings-plan.md) deferred MIDI. This plan owns that work.
The [host rules](../../docs/specs/spec-host-io-lifecycle.md) and
[recording rules](../../docs/specs/spec-recording-takes-and-commit.md)
describe today's behaviour. Update them as each step ships. Throughout this
plan obtain owner approval before changing the project format, saved value
semantics or MCP. Keep MCP schemas unchanged. Exercise UI and MCP edits,
target deletion, transport and project replacement through the same cleanup
and recording guards, including refusal to replace a project with a pending take.
Keep offline renders independent of live input.

## Implementation status

- Linux input, pattern note recording and live expression are implemented.
  See [Studio MIDI input](../../crates/studio/README.md#midi-input).
  ALSA frames messages on the input worker. Audition uses UI mailboxes.
  Loop input goes directly to the playback queue. UI and MIDI events are
  ordered by queue admission. Equal timestamps retain that order.
- Capture samples consumed output frames without interpolation or latency
  compensation. Notes and velocity use the existing pattern format. A
  controller in a take still blocks Apply. CC64 is reserved for sustain.
  All Sound Off releases the channel's keys with normal envelope tails.
  MIDI and UI keys can overlap in a loop. A separate active preview blocks
  starting another one.
- Engine tests exercise controller nodes including CC74. A MIDI CC module in a Mod Grid
  hears the keyboard in previews and pattern loops, but not for a key held on the screen.
  Test a real keyboard and measure latency on hardware before closing
  ADR-0022. A virtual ALSA port covers subscription, input and loss.
  The checklist below describes the intended behaviour and remaining
  validation, including device timing and manual playback after reopening.

## M1. Play an instrument

1. **Prove the path without hardware.** Feed timestamped messages from a
   test source through Studio to both audition and pattern monitoring.
   Reuse the checked values in `crates/core/src/midi.rs`. Decode Note On,
   Note Off and velocity, including zero-velocity Note On as release. Reject
   malformed messages without touching held keys. Count unsupported messages
   separately. Count and discard clock, active
   sensing and SysEx before the queue without lighting the note indicator.
   No controller actions in this step.
2. **Choose the backend.** Check port identity, timestamps, message framing,
   unplug notification while idle and how to stop callbacks before freeing
   their state. Demonstrate these on Linux before committing to a library.
   Get owner approval before changing shipped dependencies or adding unsafe
   code. Keep device handles, enumeration and teardown in Studio. Test any
   backend version assumption. On exit or disconnect stop callbacks before
   freeing queues. If termination is uncertain retain their memory and
   block reopening until restart.
3. **Connect explicitly.** MIDI under Settings → Audio starts Off. Offer Refresh, one
   input, Connect and Disconnect, connection status, first failure cause and an
   activity indicator independent of the instrument filter. Keep selection
   session-only. Refuse ambiguous ports, leave a working connection intact
   on failed preparation and require explicit reconnection after loss.
   On other platforms explain that input requires Linux. Allow audition in Settings
   and with Arrangement stopped. Explain disabled or lost output and
   channel or key filtering alongside activity.
4. **Route once.** Show the destination. Follow the on-screen keyboard's
   audition target or the fixed pattern monitor target. Respect instrument
   channel, key range, transpose and velocity rules once. With no playable
   target or during arrangement playback, show why monitoring is unavailable.
   Incoming notes never start transport, enable disabled audio, edit a pattern
   or follow text focus. Use the existing audio output owner.

### Ownership and failure

Keep one producer for `LiveInputStream`. Give the input callback a bounded,
preallocated queue drained by a Studio input worker for the whole connection.
The playback worker waits for requests when idle. Have the input worker
request audition through the existing UI command path on the first eligible
press, keeping its matching release through startup. Cancel pending presses
on failure or destination change. With monitoring unavailable, keep tracking
key state and activity but never replay those presses. Test extended input
while idle, with output off and during an arrangement, then start a loop.
Merge routed events with UI input at the playback worker in a deterministic
order, preserving each source's order and using a fixed tie break. Do not
poll through UI redraws. Keep rendering and callbacks free of allocation,
locks, logging and device management. Leave the output callback copying audio.

Give each connection a fresh generation, separate from UI keys. Track each
accepted press by source, channel, original note and onset identity. Match
repeated presses oldest first. Ignore unselected channels before
tracking new presses. Within a selected channel track refused presses too
so their releases cannot end another press. Bound this bookkeeping. Release against the
original destination before applying any new filters. On target replacement end old notes
and consume their later releases. Drop stale events after reconnect or stream
replacement. Never retrigger on a target change or recording start.
On manual disconnect or port switch run the same cleanup as on unplug.

Reserve separate release capacity for all admitted UI and MIDI presses
independently of Stop and Panic. Provide an independent signal for loss
or overflow even when the input queue is full. On lost ordering, exhausted
tracking or unplug, invalidate that generation, seal any active
capture at the stop position before clearing pending events, release
its voices and reset its controls. Show the cause and require reconnect.
Leave UI keys and the loop running where the output is healthy. Preserve
global Stop and Panic under load. On output loss follow the host shutdown
rules. Clarify IO-INV-004 covers output loss when adding the MIDI rule.
Keep MIDI connected across output changes but clear old stream state and
require explicit audio restart after loss.
Test simultaneous UI and MIDI unisons, repeated notes, two channels,
target changes, late callbacks, full queues, unplug while holding a chord,
and reconnect to a port with the same name.

## M2. Record notes over a loop

Use the existing Record panel, count-in and armed target. Show and freeze
the input channel selection at arm. Exclude other channels before capture.
Omni accepts all channels into the same pattern. Feed the same
ordered events into capture before monitoring, including a key that cannot
sound. Use the existing pattern playback semantics as the reference.
Test a transposed instrument with a velocity curve. Apply each transform
once on each path and verify matching sound without changing old patterns.
Show that only recorded notes and velocity
play back from a pattern. Warn before arming that a pedal or controller
on an admitted channel blocks Apply. Detect these from M2 even without
monitoring support. Pass them to capture, including refused events, warn
immediately and keep the take for review under TAKE-INV-002. Test a pedal
tap and a wheel movement separately.

- Studio currently binds one source and the recorder retriggers a held
  pitch within a source. Bind UI and MIDI channels separately. Use bounded
  extra recording sources for overlapping presses of the same pitch on
  one channel. Keep the M1 pairing through capture and monitoring. Reserve
  capacity at arm and report exhaustion as incomplete capture. Verify
  independent lengths through Apply for UI and MIDI unisons, two channels
  and repeated presses. Test an excluded channel stays out of the take.

- Establish a monotonic arrival time at ingress. Map it to the existing
  recording clock using consumed output frames and the stream generation.
  Use the same clock for UI and MIDI. Sample time off the audio thread,
  pair it with consumed progress and bound interpolation to one period.
  Test monotonic placement at stalls, count-in end and Stop. Refuse
  out-of-window positions. Document rounding before wiring hardware. Schedule sound
  at the next available render opportunity. Never rewrite queued audio or
  use render-ahead as the player's position. Keep the existing late-event
  rules. Over one second late ends capture as incomplete without
  disconnecting MIDI. No compensation for physical latency.
- Track logical state from connection. Prompt for release and reset if
  unknown, since prior physical presses are invisible. Ignore unmatched
  releases. Exclude keys held at recording start, including count-in
  presses. Cancel on loss during count-in without creating an empty take.
  Close open notes on stop. On input loss or overflow stop
  capture, mark it incomplete, keep accepted notes for review and explain
  the loss. Refuse Refresh and connection changes while armed or recording.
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

The engine refuses a bend that cannot fit for the entire chord, preserving
the previous value and release capacity. Merge pending values for the same
control between key and pedal transitions before submission. Test a flood across key
and pedal boundaries. Recover the connection on lost ordering.

Handle channel modes separately from modulation. Test All Sound Off,
Reset All Controllers and All Notes Off on their own channel. Verify
ordinary wheel sweeps over chords keep the connection.

Start with monitoring outside Record. Offer a logical control reset before
arming and explain the M2 restriction on Apply. A nonzero knob alone must
not block arming. Never silently strip a captured controller to make Apply
succeed. Keep key-up as the end of a recorded note. Enable recording for
each control only after proving faithful pattern representation, pass
selection, undo, playback and archive round trip. Test a pedal across a
wrap and define controller timing under snap and Replace before enabling it.
If the pattern cannot store it, defer recording that control.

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

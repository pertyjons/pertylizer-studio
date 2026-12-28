# Mixer 2.0

**Status:** Completed 2026-12-28. M1–M3 are on `main`. The
[verification record](#verification-record) holds the measured results. Physical
listening was not done and is tracked in the [Mixer backlog](NEXT.md#mixer-backlog).

Studio feature specification against main at `231bb4f`. This is a
delivery plan under the existing contracts. It grants no approval to change
project storage, wire protocols, shipping dependencies or unsafe code.

## User outcome

Play a song, identify the channel behind a loud passage, adjust its balance
and return send from Arrangement, then open Mixer to inspect the same mix.
After saving and reopening, the same bars must sound the same.

Build on the [Mixer backlog](NEXT.md#mixer-backlog),
[Arrangement panels](workspace-plan.md#patterns-and-arrangement-panels)
and [Analyze](../../crates/studio/README.md) post-fader sources.
Deliver M1 through M3 in order. Each must work from its Studio entry point.

## M1 — See what is playing

During arrangement playback show simultaneous stereo sample peaks on
instrument channels, returns and master. Reuse the renderer's channel
membership and post-fader signal points used by Analyze. Measure final
master output before device conversion. Keep Analyze usable while metering,
including when frozen or monitoring another source. Opening a view mid-song
must attach to the current session without restarting playback.

- Show one reading per rendered source. Where several track strips share a
  channel, repeat its reading with a Shared label and list all member tracks
  on inspection. Never infer separate contributions. Keep current rendering
  refusals for conflicting mixes and show the reason.
- Accumulate continuously from the first rendered frame, independently of
  the display clock. Publish non-overlapping frame ranges with their playback
  generation. For each side of a complete range report its maximum absolute
  PCM sample, including short final blocks. Show 20 log10(peak) in dBFS to
  one decimal, silence as −∞ and an over indicator above unity.
  Any non-finite value invalidates that side for the entire range before
  sanitization. Missing frames invalidate the affected range. Show unavailable
  for either case and distinguish unmapped sources from silence. Observation
  faults alone never stop playback. Preserve fatal master output validation.
- Target 20 display refreshes per second. A slow UI may combine
  windows but must retain transients or explicitly show a gap. Stop, Panic,
  end, seek, failed start and session replacement clear stale readings by the
  next refresh. Reject late data from the previous playback or source layout.
  Outside arrangement playback leave existing audition metering intact.
- Resolve stable source identities and reserve bounded storage before rendering.
  Keep the audio path allocation-free, nonblocking and panic-free. Do no UI
  work there. A stalled reader must never stall sound. If observation capacity
  is exhausted, explain missing readings and preserve otherwise playable audio.
  Metering is transient and never edits history or marks a project dirty.

**Observation and timing.** Prepare meters for all arrangement starts, even
with Mixer closed. Mid-song attachment means showing these existing readings.
Reserve Analyze's existing capacity first. Within host limits budget one
meter per distinct output, deduplicating aliases. If the set cannot fit,
retain master output metering and mark all channel and return meters
unavailable with the capacity reason. Never rearm a running transport.
A shared raw tap has exactly one drain owner that distributes samples before
analysis or reduction. Do not let meter polling consume Analyze's samples.
Check raw Analyze capture for equality with meters on and off.

Count half-open output frame intervals within each generation and loop pass.
Align upstream taps with the output carry as in
[offline tap capture](../../crates/render/src/owned_patch/jobs/offline_export/tap.rs).
Carry pending samples across calls. Only count frames returned for playback.
Discard overshoot and padding. Finalize the last partial interval before
the end reset even if no UI tick displays it. Split at wraps. During plan
crossfades report channel and return readings unavailable for the transition
and measure the actual mixed master. Start fresh ranges after the transition.

In a deterministic renderer harness record raw taps separately for the same
score and align them by output frame. Inspect published ranges before UI
refresh. End one frame into a quantum and put a larger peak in discarded
padding. Check the last real sample wins, including on loop wrap. Inject
mixed finite and non-finite samples directly into the meter input before
decimation and test fatal master output separately. A bound track with no
compiled channel shows No rendered channel. Test it beside an unbound
track and a silent compiled channel. Follow actual aliases for clipless
tracks sharing a rendered instrument.

**Evidence.** Use two distinct instruments with disjoint notes, then overlapping
notes panned apart, one wet return and a master gain change. Compare every
channel and side with independent maxima computed from the corresponding
captured PCM over identical frame ranges. Require agreement within 0.1 dB for
nonzero peaks and exact silence for zero. Check a single-frame transient,
over-unity, invalid data, mute, solo, shared membership, reorder, late updates
and stalled collection. Compare deterministic output sample for sample with
metering disabled and enabled, including concurrent Analyze.
Test full coverage at 48 and 96 kHz.
The disabled test build path skips meter reservation and collection only.
For each rate run three paired 60-second loops of the two-instrument fixture
with both notes overlapping, the return active and Analyze on master. Use
the same idle host, release build, virtual output and 512-frame device buffer
in each pair. Warm up for five seconds before measuring. Record actual
settings. Require zero missing output frames and zero meter gaps with a
responsive reader. Require p99 render time per full block below its audio
duration in both modes. A failing baseline or unavailable configuration leaves
the check open. Report paired timing changes and refresh counts.

## M2 — Adjust sends and inspect master

In Mixer select a track or return and adjust an existing send level in the
inspector. Show its destination, level, enabled state and effective tap position.
Preserve existing add/remove operations, cycle checks and return restrictions.
Return sends remain post-fader. Use the existing project level domain. Resolve
the selected source and destination by stable identity. Capture the document
session and revision at press. Stage send drags locally until release. Cancel
on any intervening revision or session change, even removal and recreation
of an identical send. Revalidate at commit. Escape or lost capture discards
the pending level. One changed, accepted drag makes one history entry.

Refuse individual send level edits for every member of a shared channel
before mutation or live publication. Explain which tracks share the channel.
Enforce this in Mixer and exclude such targets from live availability
at its shared owner. Test every member including the lowest ID. Rejection
must leave history, project and audio unchanged.

During arrangement playback use live updates for accepted commits where
supported. Otherwise show **Updating arrangement** until the background
replacement is installed.
Distinguish successful application from a pending or failed playback update.
If playback rejects a committed change, retain the undoable document edit,
show the reason and identify whether the previous mix continues or playback
stopped. Never label that edit audible. Add a Master selection target to Mixer.
Its inspector page shows existing master gain and the M1 stereo reading.
Follow changes subject without expanding, Auto Open expands on selection
and Pinned keeps its subject. Test all three modes.

**Evidence.** With a fixed source and unity linear return path, halve a nonzero
linear send level. The isolated return must drop by 6.02 ± 0.1 dB while the
source channel stays unchanged. Check a disabled send, a return-to-return
send, exclusion of cyclic targets from Add send, shared-channel conflicts and
cancellation on
deletion, remove/re-add and pre-fader changes during a drag.
Undo and redo each edit, save and reopen in an ordinary project session and
compare send bindings, master gain and deterministic rendered PCM.

## M3 — Mix inside Arrangement

Add Mini Mixer as a bottom ToolWindow in Arrangement with the standard
edge toggle, docking and minimum size handling. Reuse Mixer bindings,
meter data and selection. Provide track volume, pan, mute, solo, sends and
a shortcut to the selected instrument in Patch Editor. Include return strips
and master with their applicable controls. Use a compact send control in the panel itself.
Share one selected strip ID across both mixer views. Explicit strip selection
in either view updates Mixer focus subject to its inspector mode. In Mini
Mixer scroll the matching track into view without changing Arrangement
track or clip selection, inspector pins or automation subject. Return and
master selection never scroll to a track. Arrangement header and clip
clicks retain their existing behavior and leave the mixer selection alone.
Switching editors preserves the strip ID. A removed selection
must clear without redirecting edits. Opening or closing the panel leaves
transport, undo history and the document untouched.

**Evidence.** Run the same mix changes through each view from an identical
baseline. Compare project values, undo depth and rendered audio after replay.
Switch views during playback, check meter identity after scrolling and reopening
a fixture with the same IDs in reversed track order (also use this for M1).
Verify Patch Editor opens the correct instrument. At 900 × 600
and 1280 × 820 all controls must remain reachable by scrolling or panel
navigation without covering transport. Check keyboard focus and Escape.
Repeat the M2 shared-channel refusal checks from Mini Mixer.

## Completion and limits

Keep targeted automated tests for signal values, session changes and mounted
editor gestures. Record a UI MCP walkthrough with the project, playback range,
window size and screenshots for both views. Verify file round trips with real
file operations. Report physical listening separately from measured results.
Update [Studio work](NEXT.md) and the Studio guide as each milestone lands.

Independent mixing for tracks sharing an instrument, new routing semantics,
insert and return effect editors, new automation targets, MIDI and device
calibration are outside this delivery. If an existing contract prevents a
milestone, document the failing case and seek a decision before changing it.

## Verification record

On 2026-12-27 the Studio UI MCP lab ran Mod Grid Lab from bar 1 into
bar 2 at 120 BPM with audio output disabled, at 1280 × 820 and 900 × 600.
Collapse Keyboard and Note history, open Mixer and play. Capture the initial
strips, scroll right and down to Master and capture again. Open Arrangement
without stopping. Scroll its outer viewport to the bottom stripe, open Mini
Mixer, capture the first strips and scroll to Master for the fourth capture.
All eight checks returned no layout errors. Local captures are in
`target/mixer-review/{mixer,master,mini,mini-master}-<size>.png`.

Mounted tests cover editing a send, Escape, interrupting a drag, undo,
redo, pinning Master, opening Patch, switching editors and restoring the
same track IDs in reversed order. File tests compare rendered samples
before and after reopening a project. Separate raw recordings match the
meter maxima for both channels of two instruments and a wet return at
48 and 96 kHz. These are digital checks.

In a separate 900 × 600 run during playback, selecting track 13 in Mini
Mixer changed the visible timeline rows from 10–11 to 12–13. Returning to
Mixer brought strip 13 fully into the horizontal viewport (scroll offset
changed from 0 to 262 logical pixels). The mounted test checks that clip
and track selection in Arrangement survive a Mini Mixer edit.

### Paired performance trials — 2026-12-28

`paired_mixer_trials` passed on `a578171`, after the repairs below. The host was
an otherwise idle i9-12900 desktop with PipeWire 1.6.12. A release build played
through `alsa:pipewire` into a virtual 48 kHz null sink with a 512-frame device
buffer. PipeWire resampled the 96 kHz stream. Each trial measured 60 seconds
after a five-second warmup. The fixture plays both instruments together,
with the reverb return active and Analyze reading master. The renderer did
its full work, but the test sends silence to the device.

p99 render time per 256-frame block:

| Rate | Block duration | Pair | Meters off | Meters on | Change |
|---|---|---|---|---|---|
| 48 kHz | 5.33 ms | 1 | 0.423 ms | 0.530 ms | +0.107 ms |
| 48 kHz | 5.33 ms | 2 | 0.441 ms | 0.463 ms | +0.023 ms |
| 48 kHz | 5.33 ms | 3 | 0.444 ms | 0.460 ms | +0.017 ms |
| 96 kHz | 2.67 ms | 1 | 0.602 ms | 0.604 ms | +0.002 ms |
| 96 kHz | 2.67 ms | 2 | 0.736 ms | 0.599 ms | −0.137 ms |
| 96 kHz | 2.67 ms | 3 | 0.425 ms | 0.429 ms | +0.005 ms |

Every trial had zero missing output frames and zero meter gaps. Each metered
trial read the levels 1200 times, or 20 times per second. The slowest p99 with
meters used 23% of its block duration, and the slowest without them 28%.
The reader ran in the render loop, so these trials do not time the UI.

The same trials on `fa1895b`, before the repairs, also passed without missing
frames or gaps. One 48 kHz trial with meters reached 1.074 ms there. Its cause
was not investigated, and no trial on `a578171` came near it.

To repeat on an idle host, taking 13 minutes:

```bash
module=$(pactl load-module module-null-sink sink_name=mixer_trials rate=48000 channels=2)
PIPEWIRE_NODE=mixer_trials cargo test --release -p pertylizer-studio \
  --bin pertylizer-studio paired_mixer_trials -- --ignored --nocapture
pactl unload-module "$module"
```

These trials cover the performance evidence only.

### Faults found in review and repaired — 2026-12-28

Codex and agy reviewed `b37b889`, `5f3f707`, `a2f51ff` and `c3128e9` by reading
the code. These faults were repaired:

- A plan crossfade discarded its master peak and the unread peaks before it.
  The window now continues through the swap, with its channels unavailable.
- The master strip in Mixer read the position reports, so an old peak could
  return after a seek. All three master displays now read the same windows.
- Meter windows that reached a stalled UI replaced each other before painting.
  They are now joined until a view has shown them. After 20 unseen windows,
  about a second, a hidden view starts over and reports **Meter gap** until it
  has been shown once.
- Readings now take the generation of a seek when the jump reaches the output.
  A jump can wait for a plan swap.
- Master now shows **Meter gap** when its window lost frames. Unavailable
  channels still leave the master reading in place.
- A confirmation of a live edit or preview no longer replaces **Updating
  arrangement** while a newer edit waits for its plan.
- The capacity message is made before rendering, and channel meters leave free
  the taps that Analyze has reserved instead of a fixed two.

A second reading of these repairs, in `d633b0b`, found more, which is also
repaired. A seek past the end showed peaks from before it. The last frames
could be missing when the UI was slow to take the window before them. A swap
hid missing capacity and gaps behind its own message, and enabling meters
twice looked like a swap.

A third reading, of `1ea2b5f`, found that three of those repairs were
incomplete. A swap still hid gaps and missing capacity in the window that the
renderer had not handed over yet. A plan installed just before the end was not
reported when the UI was slow. A failed older edit could clear **Updating
arrangement** while a newer one compiled, and an older plan could set it again
after the newest edit had failed. Failures now name their revision. An older
failure or plan no longer replaces the status or reason of a newer edit that
is compiling or has failed. A failure or confirmation that has reached the
report queue is delivered before the report that playback finished, which can
be after the sound has ended.

An older fault was repaired with them. A plan that sounded like the project
made the project count as synced while a newer plan was on its way. A live edit
could then cancel an undo, and the undone plan went on playing. The project now
stays unsynced until the newest plan plays.

Six more faults were older than Mixer 2.0 and are repaired as well:

- A project that already plays is not installed a second time.
- A live edit that is rejected after its project was reported as playing no
  longer compiles that project again. If the rejection is read first, the project
  is compiled again but not installed.
- A gesture that was confirmed before a plan was installed no longer replaces the
  revision of that plan. One that is confirmed on the new plan is shown.
- A compile that fails after the last block is reported if the worker sees it
  before it sends the end, and the reason stays in the status when the
  arrangement finishes. A failure in the same moment as the end is not reported.
- An edit and a preview of the same parameter can reach the worker together. If
  the preview is dropped before that, because it cannot be restored, the project
  is compiled so that the edit is heard. A preview that the worker has already
  taken in and that cannot be restored keeps its value. No way to reach that
  from the UI is known.
- Stopping says **Preview cancelled** only for a preview. A committed edit stays
  in the project.

Installing a plan still releases the previous one, meters included, inside the
render call. That runs on the playback worker, not in the device callback.

The tests that were missing now cover louder discarded padding across loop
wraps, separate and overlapping panned notes with a master gain change, mute,
crossfades, exhausted capacity, and silent, unrendered, unbound and shared
tracks. The level and pan controls of Mini Mixer and Mixer are stepped by
keyboard, and mute and solo clicked, from one baseline. Both views are compared
in project, history and audible output. Sends between returns are not part of
that comparison. In a running renderer a halved track send lowers only its
return, by 6.02 dB. In Studio a return send and a tap position need a new plan,
and the status follows them.

Physical listening was not part of these checks. It is tracked in the
[Mixer backlog](NEXT.md#mixer-backlog).

# Studio Analyze

**Status:** A1–A5 have implementations within the approved audio scope. Planning baseline `973d45a4`, 2026-12-23. Studio initially showed an
illustrative Analyze view. A1–A5 below describe delivery within the
[Studio view priorities](ROADMAP.md#view-priorities). The
[workspace specification](studio/workspace-spec.md)
governs session behavior.

## First session

Open Analyze from Patch Editor, play a short note and release it. Inspect the
attack after the sound ends. Pin the spectrum as A, change cutoff and play
again. Compare B against A while listening. Freeze B and zoom into the same
time interval across all plots. Return to Live without losing A.

## Workspace

Use the Patch Editor and Samples tool-window layout. Put **Sources** and
**Captures** on the left, plots in center tabs and an **Inspector** on the
right. Keep source, signal path, mode, reference and data quality visible
when side panels collapse. Allow small scopes, spectra and meters to detach.
A detached tool stays pinned unless the user enables Follow selection.
Keyboard audition, observation target and reference A are independent.

| Mode | What the plots show |
|---|---|
| Live | The selected signal aligned to estimated playback, with Hold last note available after release. |
| Freeze | One immutable interval of recent PCM shared by every plot. Playback and live history continue independently. |
| Render | A reproducible test note with explicit settings, captured off the audio thread. |

| Tab | Displays |
|---|---|
| Overview | Waveform, triggered scope, spectrum, peak and RMS |
| Time | Stereo, L, R, sum and Mid/Side, envelope, transients, pitch confidence and tuned target |
| Spectrum | Log frequency, peak hold, A/B overlay, signed B minus A in dB, harmonics, THD, octave bands and centroid |
| Spectrogram | Time and frequency heatmap with linked readouts |
| Stereo & Levels | Vectorscope, correlation, balance, width, true peak, clips and supported LUFS windows |

Hover reads a position. Selecting a range changes the analysis interval.
Show the FFT window, note-off and loop boundaries when known. Link plots in
seconds or Hz within their respective domains. Preserve gaps for unreliable
pitch and unavailable values for mono stereo metrics or short loudness windows.

## A1 — Live instrument analysis and Hold last note

Start with keyboard audition of one instrument, its channel tap and an
Overview with scope, spectrum and peak/RMS. Include Freeze, Hold last note
and a pinned spectral reference in this first working version.

### Hold last note

- Keep a bounded rolling history of raw PCM on the analysis worker. Start
  with a few seconds as a sizing experiment. Budget by rate, channel count
  and memory, and show how much of a long note remains.
- Track onset, release and the audible tail separately. After a normal end,
  retain the latest valid note interval and label it **Held** with source,
  key, duration and any truncation. Silence after playback must not erase it.
  Do not invent note boundaries on a continuous mix.
- A new note resumes Live automatically. Freeze keeps the viewed interval
  fixed across new notes. Pin A before replacing a held note to keep it for
  comparison. Releasing Freeze returns to the current live or held interval.
- A stop, interrupted take or lost source must be distinguishable from a
  completed note. Keep the original identity on retained data. Never join
  unrelated playback sessions, fill missing frames with invented audio or
  retarget by name. Clear session data on document close.

### Signal and rendering path

1. Arm [audition telemetry](../crates/render/src/owned_patch/jobs/audition.rs)
   before rendering. Transfer the consumer, matching plan and observation map
   to the analysis worker. Distinguish a reused playback plan from a new note.
2. Resolve a stable target through the [observation map](../crates/render/src/owned_patch/jobs/observation.rs).
   Use one raw reader per physical tap. Drain it once through
   [poll_target_samples](../crates/render/src/owned_patch/jobs/observation_hub/meters.rs)
   and share the block across analyzers. Read cached meter values. Prevent a
   competing meter drain or a peak-only subscription from changing the signal.
3. Track render position and queued device frames as in
   [arrangement playback](../crates/studio/src/app/playback/worker/transport.rs).
   Drain promptly even when the display is slow. Align history to estimated
   playout. Mark dropped frames and reset windowed analysis at discontinuities
   and generation changes. Distinguish lost audio data from skipped repaints.
4. Use [native analyzers](../crates/render/src/analysis.rs) and a
   shared pert-ui painter for [VizScene](../crates/render/src/viz.rs).
   Cache static geometry separately from traces. Publish the latest display
   state separately from playback control messages. Keep analysis, allocation,
   blocking and UI work off the audio callback.
5. Offer L, R, Mid and Side early so opposing channels remain inspectable.
   Store source, key, time interval, channel mode, sample rate, FFT size,
   window, smoothing, gain and floor with A. Flag changed source or pitch.
   Explain incompatible settings and offer recapture. For region averages
   combine power before converting to dB. Mask differences below the usable
   floor. Keep listening gain independent from analysis and export.

### A1 acceptance

- Play a short note, release it and wait beyond the rolling history length.
  The attack remains inspectable. Play another note during Freeze. The frozen
  interval and pinned A stay unchanged. Resume and verify the new note.
- Test long notes, fast retriggers, silence, cancellation and source removal.
  Verify truncation and loss indicators, and no stale result replacing a new one.
- Compare rendered PCM with observation off, active and stalled. Require
  bit-identical output. Force a gap and verify no FFT window crosses it.
- Check an impulse against estimated playout at low and high queue depths.
  Aim for one display frame of alignment. Measure analysis time, painting,
  dropped frames and underruns separately on a dense patch. Try 60 Hz for
  scope and meters and 30 Hz for spectrum as repaint targets.
- Check a known sine, anti-phase stereo, near-zero delta for identical steady
  signals and the expected band change after filtering. Compare painter
  geometry with the scene's SVG output at 1280 × 820, 900 × 600 and 640 × 480.

## A2 — Mixer and transport

Connect pattern and arrangement playback. Reconcile plan replacements,
removed sources and shared channel aliases. Show the real tap and voice
instance. Tracks can share one post-fader channel. The current
[FloatHeadroom route](../crates/render/src/owned_patch/route.rs)
measures master after the fader without a limiter. Test both Mixer and
Analyze subscription orders, detached source loss and channel rebinding.
Explore latency-aligned voice versus channel comparison.

## A3 — Render and compare

Capture instrument identity, revision, signal path, played and mapped key,
expected frequency from tuning, velocity, hold, tail and sample rate. Verify
velocity delivery since manual audition uses 127. Render to bounded PCM,
allow cancellation and reject late results by request identity. Support
Play A/B, range audition, WAV export and JSON metrics from the named capture.
Test reversed completion order, changed selection, unsupported patches and
silent renders against the V1 workflow (`pertylizer@3363410e:crates/pertylizer/src/gui/analyze.rs`).

Add interactive series and annotations with pert-ui-extras Plot and PlotLink
where useful. Studio currently enables only the document feature. Review the
plot feature separately. Share domain values across detached runtimes.

## A4 — Detailed analysis and Samples

Complete the remaining tabs. Check V1 metrics (`pertylizer@3363410e:crates/pertylizer/src/audio/analysis/mod.rs`)
against fixtures before adapting missing algorithms. Reuse waveform mipmaps
and measure heatmap drawing cost. Support raw sample PCM and explicit map
zone audition. [Sample preview](../crates/studio/src/app/playback/worker.rs)
bypasses engine telemetry and needs its own feed. Test Echoing, loop bounds,
source rates and links back to the selected zone.

## A5 — Cable probe feasibility

Inventory existing voice outputs, channel taps and authored monitors first.
Investigate arbitrary cable probes as a separate engine design. Verify cost,
signal identity and unchanged sound before promising support. Opening Analyze
must never silently insert a monitor into a project.

### A5 delivery · 2026-12-24

The approved scope uses existing engine audio taps and parallel branches.
Standalone windows and module resizing remain deferred.

- In Patch Editor, right-click a connected voice audio output or its cable
  and choose **Add parallel Signal monitor**. The original cable stays in
  place. Undo removes the observer and its new cable together. The edit
  checks a detached candidate against the cable contract and prepares an
  audition to check that the observer has a tap. Existing manual wiring
  remains available through **New → Analysis**.
- Choose **Live** on a monitor and play a key or start playback. The patch
  card shares the Analyze frame, modes and selected interval. Switch
  between scope and spectrum, freeze the displayed clip, or open Analyze.
  Right-click a supported output module or observer to open Analyze
  without an edit. Selecting a source does not compile a new plan.
- **Sources** lists available voice slots and authored audio observers for
  the current or most recent plan. A voice number identifies a fixed slot.
  It can play a different note when reassigned. The patch card starts on
  voice 1. Select other slots in Analyze. After rewiring, reselect the tap.
  Since 2026-12-28 **Sources** also has what **Mixer taps** listed, as one tree with
  the voices under their instrument. It does not show which voices sound: Studio has
  no reading of that, and only one source is read at a time.
- One active reader is shared across the document. The second telemetry
  slot supports switching sources. Mono taps use the same signal on both
  lanes. The tap rate controls analysis and the four-second history.
  Pin A before switching to B for sequential comparison.

The engine exposes no general temporary cable reader. Arbitrary probes,
non-audio signals, simultaneous readers and synchronized comparisons
remain separate research. A permanent branch consumes authored tap capacity.
The regression fixture checks output bits for one parallel branch at
1×, 2× and 4×. It does not measure overhead on dense projects.

Exploratory local checks at 48 kHz, 256 frames per render, test profile,
first instrument, note 69, no GUI or device: one voice subscription in
Echoing and subtractive-voice preserved output bits with prompt and stalled
reads. A parallel oscillator SignalMonitor in a separate subtractive-voice
fixture increased declared taps from 10 to 18. Median block render times
were about 90 µs without the branch and 97 µs with the branch and reader.
These temporary experiments do not establish inline equivalence, cost on
dense patches, multi-reader capacity or arbitrary probe safety.

### Gaps found with the Mod Grid lab · 2026-12-26

Analyze was used in a hidden `--mod-grid-lab` window to judge the sound without
hearing it: play the arrangement, **Freeze**, then read each tab. Level, pitch,
loudness, true peak and clipped samples were easy to follow. The following was
missing. The first group is about what the view already draws.

- [x] **Use the whole width.** All tabs fill the view, and the waveform and
  spectrogram have a time axis.
- [x] **Keep the waveform in Time.** It stays visible at 1280 × 820 with the bottom
  panels open. The plot of level rises is gone. The RMS plot in dB shows them, and
  the number of onsets is a label.
- [x] **Scale the RMS plot in dB.** A block now covers at least 20 ms, except in
  captures shorter than a second.
- [x] **Expose every reading as text.** The JSON export has the same measurements.

New capabilities:

- [x] **Compare the same bars before and after an edit.** Pin A, edit and render the
  same bars. Time shows both levels and the change.
- [x] **Show song position.** Rendered bars are marked in Time. Live captures still
  start at 0, because the capture does not know its song position.
- [x] **See more than four seconds.** Render up to 120 seconds of the arrangement.
  The whole arrangement is rendered first, so late bars take longer.
- [x] **Follow balance over time.** **Stereo & Levels** draws left over right in dB,
  with that of A where it can be compared. The stereo values below it still cover
  the whole interval.
- [x] **Read the measurements over MCP.** `studio_measure` (then `ui_measure`) in the
  [lab UI host](../docs/specs/spec-mcp-delivery.md#measurements) returns all
  readings and the comparison with A, and can save the audio as WAV.
- [x] **Point out faults.** Jumps and offset stand beside clipped samples. A click
  that is smaller than four times the steps around it is not found.
- [x] **Render one track or channel.** **Source** in Render chooses the master, a
  channel, a return or a Mod Grid signal. Tracks that share an instrument share its
  channel and cannot be separated.
- [x] **Render a note with a Mod Grid.** The note is played through the arrangement,
  where the other tracks are silent. Playing the keyboard with a Mod Grid is still
  refused, because live input reaches only a plan with one instrument.
- [x] **Read control signals.** Every Mod Grid output can be rendered or followed
  live, and is reported as values. Two cases have none: a lone Macro on the master
  volume, which is compiled as a fixed gain, and a project that has no room for them
  within the engine's limits.
- [ ] **Read control signals inside a voice.** An LFO or envelope in a patch has no tap.
  It would need one for each voice, declared by the compiler.

### Original review notes and further investigations

Investigate the port catalog and graph-dependent signal types first.
A mixer fed by control sources can produce control despite an audio label.
An existing voice output, then a mono monitor, would exercise the capture
path before work on cards. Check pitch, duration and playout at 1×, 2× and
4×, voice stealing and retriggers, and independent Freeze and Hold identity.
Distinguish a fixed voice slot from following the latest note.

Test declared tap limits separately from reader capacity. Check the same
patch in audition and transport. For an explicit edit, test compilation
failure, undo, and output bits with multiple inputs, both inline and on a
branch. Opening and freezing a view should leave the project digest unchanged.
ADR-0027 rules out compiling a different plan just to open a temporary probe.

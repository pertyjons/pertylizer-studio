# Module Lift Plan

This plan upgrades Pertylizer Studio's existing DSP, Mod Grid and Note Grid modules in place,
removes legacy schema debt enabled by [ADR-0121](../docs/decisions/README.md) (no `.ptz.zip`
backwards compatibility required during `0.0.0`), and adds a focused set of missing modules.

It incorporates two independent read-only reviews (Claude and Codex) against `main`.

## Scope principles

- **Upgrade in place, avoid duplicate modules.** Rather than keeping a legacy 3-band `eq` beside a
  new `parametric_eq`, or a mono `vocoder` beside a stereo `channel_vocoder`, upgrade the existing
  module directly and bump the archive version.
- **One placement per DSP module.** `ModulePresentation.instrument_graph` stays single-home
  (`Patch` or `Channel`), matching the engine's separation between voice graphs and insert chains.
- **No per-insert oversampling.** Keep ADR-0106 (oversampling per instrument, effects and mix at
  base rate).
- **Keep `PreparedNode` and `NodeState` compact.** Multi-stage filter histories live in
  `io.history`, and shared PCM / IR / wavetable tables live in shared immutable plan memory rather
  than per-voice history.
- **Update bundled songs and fixtures with a throwaway converter script** on each archive version
  bump so they remain valid regression evidence without hand re-authoring.

## Stage 0 — Format policy, version bump and legacy cleanup

### 0A. Format policy and tooling
- [x] Record **ADR-0121** in [docs/decisions/README.md](../docs/decisions/README.md) and update
  [CLAUDE.md](../CLAUDE.md), [spec-project-format-envelope.md](../docs/specs/spec-project-format-envelope.md),
  and [crates/project/CLAUDE.md](../crates/project/CLAUDE.md).
- [x] Update `scripts/compare_renders.py` (if needed) to accept a project directory per binary so
  render comparisons still work across archive version bumps.
- [x] Prepare a throwaway (non-shipped) converter script for the 18 bundled example songs, 10
  fixture archives and `native-project-v3.json`, and rename `EnvelopeKind::NativeV3` to `Native`
  when bumping `format::VERSION` from `3` to `4` (updating `FORMAT-INV-002` and `FORMAT-INV-008` in
  the same commit).
- [x] Verify stale recovery autosaves from an older archive version are reported as unsupported and
  can be discarded cleanly.

### 0B. Legacy schema and domain cleanup *(completed)*
Remove compatibility debt before adding new module schemas:

- **Five redundant inner versions** (all accept only `2`; archive version owns compatibility):
  `ModGridVersion`, `ModMidiCcVersion`, `NoteDelayVersion`, `ScriptDefinitionVersion`,
  `EditorLayoutVersion`.
- **Mod Matrix dual-format reader:** remove `OldGridSize`, `ModMatrixFields`, `OldRows` in
  `crates/project/src/mod_matrix.rs`; require `slots` and `next_slot`.
- **Silently clamped V1 request wrappers** (replace with checked domain types):
  `ModMidiChannelRequest`, `DelayTickRequest`, `DelayRepeatRequest`, `ArpOctaveRequest`,
  `ArpRate::Ticks(0)` / `ArpRate::MilliHertz(0)`. Update `authoring/parameter_domains/grid.rs`
  alongside storage types.
- **Project seed and MSEG slots:** make `ProjectSeed` mandatory (initialized to `1`; update
  ADR-0112 and `spec-application-operations.md`), and remove `MsegSegment.slot` (array order is the
  identity).
- **Dead / duplicate variants:** remove `StealingStrategy::{Quietest, LowestPriority}` (both play as
  `Oldest`), consolidate duplicate `TapPosition::{PostEffects, PreFader}`, remove single-variant
  `ModCombine`, and remove unused V1-only dispatch / `MixPolicy::V1Saturation` (updating
  `SOUND-INV-032` and `SOUND-INV-037`).
- **Percentages masquerading as choices/counts/physical units** in `v2-parameter-domains.csv` and
  `crates/project/src/native/`:
  - `frequency_shifter.mode` (enum instead of 0.33/0.66 split)
  - `la_synth.attack_type` (enum instead of 0.25/0.5/0.75 split)
  - `vocoder.order`, `fof.unison_voices`, `voice_synth.unison_voices` (integer counts)
  - `ring_mod.freq_ratio` (and check `am_formant.carrier_ratio`) stored as ratio
  - `delay.high_cut_position` stored in Hz
  - Harmonize authored, editor and modulation domains (e.g., remove tenths-of-Q and µs compressor
    display quirks; unify single bounded domains in the CSV).

## Stage 1 — Shared Infrastructure *(done)*

1. **`EffectChain` with `bypass`:**
   Replaced `inserts: GraphDefinition` + `insert_order` on instrument channels, return buses and
   master with one explicit ordered chain type:
   ```rust
   EffectChain { id: GraphId, effects: Vec<Effect> }
   Effect { node: GraphNode, bypassed: bool }
   ```
   Removed `insert_order`/`effect_order`, unused `edges`/`output` on effect chains, and
   `validate_order`, added `GraphEdit::SetEffectBypass` and Mixer bypass controls.
   - *Decision (1):* Structural bypass (`PreparedChain::prepare` omits bypassed effects with the
     running plan's 64-frame crossfade on toggle), giving zero CPU/memory/latency/detector overhead
     when bypassed.
2. **Effect-local generalized sidechain (`DetectorSource`):**
   Removed `InstrumentPerformance.sidechain`, `RoutingEdit::SetSidechain` and
   `compressor.sidechain_enabled`. Added `DetectorSource { Internal, External(AudioTap) }` on
   detector-capable effects (`compressor`, later `noise_gate` and `vocoder`), supporting listeners
   on instrument channels, return buses and master (never master as a source or own post-effect
   output), with per-effect cycle breaking across channels and returns and a hierarchical Studio
   detector picker.
3. **Shared immutable prepared assets and derived tables:**
   - Kept `SamplingData::asset_references()` as the single owner of archive asset closure.
   - Wired `NodeDefinition::sample_references()` into `NodeDefinition::walk` to guard sample
     deletion against non-sampler sample references.
   - Moved derived immutable tables (`Wavetable`, `GranularOsc`, `PadSynth`, `Convolver`) out of
     per-voice mutable `io.history` into deduplicated `CompiledPlan.immutable_tables` charged to
     `prepared_immutable_bytes`, preserving `SettingsRefusal::History` via `same_tables`.
4. **Fixed-array parameter infrastructure:**
   Extended `LISTS` in `scripts/generate_v2_parameter_domains.py` with `bands: 6` and `ops: 4` and
   added an explicit `<= 126` guard for `ControlIndex::driven(u8)` (128..=253).

## Stage 2 — Upgrade Existing Modules In Place

### 2A. Core Mix & Dynamics *(Implemented)*
- **`eq` → 6-band Parametric EQ** (in place; `tilt_eq` stays for quick tilt):
  - Fixed `[EqBandDefinition; 6]` (`enabled`, `shape`, `frequency`, `gain`, `q`) + `output_trim`
    (±24 dB), folding 12/24 dB/oct into `EqShape` (`LowCut12`, `LowCut24`, `LowShelf`, `Bell`,
    `Notch`, `HighShelf`, `HighCut12`, `HighCut24`) and dropping `mix`.
  - Shared double-precision Cytomic TPT SVF coefficient & response math in `crates/core/src/eq.rs`
    (stable under rapid high-Q modulation and at 20 Hz / 192 kHz), driving both `perty-engine` DSP
    and Studio's interactive EQ curve editor (`crates/studio/src/views/module/editor/eq.rs`).
- **`compressor`:**
  - Fixed detector HPF DSP bug: independent L/R 1st-order high-pass runs *before* rectification/RMS
    for both internal and external detectors whenever `sidechain_filter > 20 Hz`.
  - Added `knee` (0–24 dB soft knee), `detector` (`Peak` / `Rms` 10 ms), and mono `TapData::GainReduction`
    observation (`GAIN_REDUCTION_OUT`), plumbed through `ObservationTarget::GainReduction`,
    `MixerLevels.gain_reduction`, and live Studio mixer GR meters.
- **`audio_utility`** (Channel / Return / Master, YAMS prefix `utl`):
  `gain` (dB), `invert_left`, `invert_right`, `swap_lr`, `channel_mode` (`Stereo` / `Mono` / `Left`
  / `Right`), `dc_block` (~10 Hz).
- **`noise_gate`** (Channel / Return / Master, YAMS prefix `gat`):
  `threshold`, `range` (max attenuation dB), `attack`, `hold`, `release`, `hysteresis`,
  `detector_source: DetectorSource`, mono `TapData::GainReduction` observation + live Studio GR meter.

### 2B. Mod Grid Expansion & Core CV Utilities *(Implemented)*
- **Mod Grid hosting (pure-control modules):**
  - Added `mixer` (lowers to `CONTROL_MIXER` with control-domain sockets in Studio), `drift_generator`,
    `chaotic_osc`, and `mseg` (generalized `mod_grid::presets::registered` for fixed-length list
    fields and marked MSEG's gate/trigger requirement in the Mod Grid palette).
  - Added explicit `seed: GateSeed` fields to `LfoDefinition` and `DriftGeneratorDefinition` so all
    stochastic modulators carry deterministic seed control in both Patch and Mod Grid.
  - Derived `runs_ahead` from the single engine prepass eligibility owner
    (`perty_engine::node::runs_ahead` / `NodeDescriptor::runs_ahead`, shared by `validate.rs` and
    Mod Grid lowering).
  - Fixed cold-start warmup on `DriftGenerator` (draws initial target from seed immediately while
    starting smoothly from `0.0`) and `ChaoticOsc` (starts on the attractor at `(3.0, 0.0, 0.1)`).
- **Core CV utilities (Patch + Mod Grid):**
  - **`slew_limiter`** (YAMS prefix `slw`): `in`, `rise_cv`, `fall_cv` → `out`; `rise`, `fall`,
    `link`, `shape` (`Linear` / `Exponential`).
  - **`sample_hold`** (YAMS prefix `snh`): `in`, `trig` → `out`; `source` (`Input` / `Noise`,
    preserving SOUND-INV-011 silence on unpatched inputs), `mode` (`SampleAndHold` /
    `TrackAndHold`), `slew`, `seed`.
  - **`clock_divider`** (YAMS prefix `cdv`): `clock`, `reset` → `out`; integer `factor` (1..32,
    divide only), `phase` (0..31), `pulse_width` (0.01..0.99).
  - **`attenuverter`** (YAMS prefix `atv`): `in` → `out`; `scale` (−2..+2), `offset` (−1..+1),
    `clamp`.

### 2C. Asset-Backed Sound Modules *(Implemented)*
- **`granular_osc`** (in place): tagged `GranularSource::Waveform(GrainSource) | Sample { sample,
  region, root_key }`, plus `pitch_tracking`, `direction` (`Forward`/`Reverse`/`PingPong`), and
  independent `scan_rate` (−4×..+4×). Kernel boundary/Nyquist handling updated so PCM samples clamp
  at endpoints without wrapping and omit the 110 Hz periodic-table assumption.
- **`convolver`** (in place): tagged `IrSource::Generated(ImpulseResponse) | Sample { sample,
  region, normalize }` alongside top-level `mix`, `pre_delay`, `decay`, `brightness`, and `dynamic`,
  supporting mono and true stereo WAV IRs with a 4-second admission cap, `decay` length trimming
  with click-free fade-out, max-channel unit-energy (L2-norm) normalization, explicit `dynamic`
  dormancy reporting for sample IRs, and sample-digest-keyed immutable prepared spectra.
- **`wavetable_oscillator`** (in place):
  1. 11-level octave band-limited mip-maps for built-in 5×512 banks and custom wavetables up to
     2048 samples/cycle (reaching fundamental-only at top mip).
  2. Custom PCM wavetable asset support (`WavetableSource::Bank(WavetableSelect) | Sample { sample,
     frame_size }`, `frame_size` power of 2 in `64..=2048`, up to 256 waves, cycle-indexed without
     sample-rate resampling, refusing > 256 waves cleanly).
  3. Phase/amplitude warp modes (`None` / `Sync` / `Bend` / `Fold` / `Pwm`) with `warp_amount`,
     mip-compensated effective phase slope, Carson-bounded `Fold` drive, symmetric cosine edge
     windowing, and above-Nyquist carrier suppression.
- **Project, Render & Studio plumbing:** `NodeDefinition::sample_references()` protects samples
  referenced by `GranularOsc`, `Convolver`, and `WavetableOscillator` and validates optional
  `SampleRegion` bounds; `SamplerResourceBank::prepare_sample` and `project_graph/ir.rs` prepare,
  budget, deduplicate, and relocate samples across voice, channel, return, and master graphs; Studio
  provides unified built-in + project-sample source pickers in both card and tree views.

### 2D. Stereo Carrier/Modulator Vocoder & Audio-Dependent Mod Grid *(Implemented)*
- **`vocoder`** (in place, reusing generalized `DetectorSource`): stereo carrier synthesis (two
  independent LPC synthesis filters on L/R) with linked mono LPC analysis from external sidechain
  `DetectorSource` (self-modulate fallback when `Internal`), keeping bounded incremental
  autocorrelation work and gating the carrier smoothly to zero when the external modulator is
  silent. Formant shift and unvoiced/sibilance excitation remain a follow-up step.
- **Mod Grid audio-dependent & scripted modules:**
  - `beat_detector`, `pitch_tracker` — hosted in Mod Grid reusing the existing Audio Tap raw-audio
    path and delayed scheduling.
  - `script` (Control YAMS) — hosted in Mod Grid at `ExecutionScope::Global` with topological
    dependency resolution, `in1..in4` inputs, global transport/controller shared sources,
    multi-track identity safety, and explicit ADR-0111 vs SOUND-INV-028 documentation (scripts
    start fresh on a new renderer while sibling Mod Grid modules carry lasting state).

## Stage 3 — New Creative Modules & Note Grid *(Implemented)*

- **`fm_synth`** (Patch only, YAMS prefix `fms`):
  4-operator phase-modulation synth with internal 2-sample averaged feedback on Op 4 (ADR-0033):
  - Global: `algorithm` (8 fixed named topologies in `perty_core::oscillator::FmAlgorithm::topology()`
    shared by DSP and Studio's `FmTopologyView` card diagram), `feedback`, `index` (0–16 rad
    modulator scaling), `index_velocity`, `level`, `glide_time`.
  - Fixed `[FmOperator; 4]`: `ratio` (0.125–32×), `detune` (±100 cents), `level`, `waveform`
    (`Sine` / `Triangle`), full `attack`, `decay`, `sustain`, `release` (reusing `Segment` /
    `SegmentFrames` / `EnvelopeShaping::segment_level`); voice lifetime stays owned by the patch
    amplifier envelope.
- **`comb_filter`** (Patch only, YAMS prefix `cmb`):
  Tuned passive linear fractional-delay feedback comb with one-pole feedback damping phase-delay
  compensation, subnormal flushing, and internal sample-by-sample feedback: `in`, `pitch_cv`,
  `feedback_cv`, `damp_cv` → `out`; `frequency`, `key_tracking`, `polarity` (`Normal` = all
  harmonics, `Inverted` = odd harmonics at `frequency`), `feedback` (`0..=0.99`, strictly passive
  and bounded even under audio-rate pitch modulation), `damping`, `feedforward`, `mix`.
- **Note Grid:**
  - `transpose`: signed semitones (`-48..=48`, with `-1 Oct` / `0` / `+1 Oct` shortcuts in Studio)
    + `out_of_range` (`Clamp` / `Drop` / `Fold`).
  - `note_filter`: `min_key`, `max_key`, `min_velocity`, `max_velocity`, `invert`.
  - `velocity_mapper`: `mode` (`Scale` / `Fixed` / `Invert`), `min`, `max`, `curve` (`-1..+1`),
    `fixed`.
  - Extended existing **`Chord`** in place with `mode` (`Chromatic` / `Diatonic`), `root`, `mask`,
    `inversion` (`-3..=3`), and `out_of_range` (`Clamp` / `Drop` / `Fold`).
  - `note_length`: `Fixed` / `Scale` / `Clamp` with explicit open-note (`duration: None`) rules
    (`Fixed` sets `Some(fixed)`, `Scale`/`Clamp` preserve `None`); `Legato` / `mono_trim` remain a
    dedicated follow-up step.
  - All stages charge work and emission ledgers and preserve deterministic `EmissionStep` identities
    via `branch(...)`.
- **`sampler` beat-grid slicing & manual slice markers** (Studio authoring tool in
  `crates/studio/src/app/samples/`, producing ordinary `SampleZone`s in one atomic undo step):
  - Tempo-locked beat-grid slicing (`1/1`, `1/2`, `1/4`, `1/8`, `1/16`, `1/8T`, `1/16T`) using
    project BPM.
  - Editable `SliceMarkers` seeded from transients or beat grid, with interactive horizontal marker
    dragging on the waveform plot, ±10/±100-frame nudging, split-longest insertion, marker removal,
    and atomic commit into ordinary `SampleZone`s.

## Deferred / Explicitly Cut

- **Deferred until justified:** `disperser` (Channel/Return/Master insert with state in
  `io.history`), zero-latency ADAA `clipper` (only after verifying phase/dry-wet alignment),
  split drum synths (`drum_tonal` + `drum_noise`), `pitch_quantizer`, `cv_math`, transport clock
  multiplier.
- **Cut:** `oscillator` hard sync (already exists), `sampler` crossfade / `PingPong` / transient
  slicing (already exist), per-insert oversampling on `clipper` (conflicts with ADR-0106),
  7-mode `drum_synth` monolith, `gate_logic`, `signal_switch`, external `clock_divider`
  multiplication.

## Decisions Summary

1. **Bypass semantics *(Resolved in Stage 1)*:** structural bypass (64-frame fade on toggle, zero
   CPU/memory/latency/detector overhead when bypassed).
2. **EQ schema & state *(Resolved in Stage 2A)*:** 12/24 dB/oct folded into `EqShape` without `mix`;
   double-precision Cytomic TPT SVF state (`[f64; 48]`, 384 bytes) lives inline in `NodeState` to
   keep `f64` integrator precision without widening `io.history` from `f32`.
3. **`ladder_filter` *(Open follow-up)*:** fold into `filter` as `FilterModel::Ladder` vs keep as a
   separate module with clearer naming/description.

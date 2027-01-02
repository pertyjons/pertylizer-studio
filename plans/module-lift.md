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

## Stage 1 — Shared Infrastructure

1. **`EffectChain` with `bypass`:**
   Replace `inserts: GraphDefinition` + `insert_order` on instrument channels, return buses and
   master with one explicit ordered chain type:
   ```rust
   EffectChain { id: GraphId, effects: Vec<Effect> }
   Effect { node: GraphNode, bypassed: bool }
   ```
   This removes `insert_order`, unused `edges`/`output` on insert graphs, and `validate_order`, and
   gives `bypass` one owner across all effects.
   - *Open decision (1):* Start with structural bypass (omits bypassed node from plan with 64-frame
     crossfade) vs live latency-matched dry-path bypass (preserves timing for `limiter`, `convolver`
     and spectral effects without rebuilding the plan).
2. **Effect-local generalized sidechain (`DetectorSource`):**
   Remove `InstrumentPerformance.sidechain` and `compressor.sidechain_enabled`. Give every
   detector-capable effect (`compressor`, `noise_gate`, `vocoder`) its own:
   ```rust
   enum DetectorSource {
       Internal,
       External(AudioTap),
   }
   ```
   Support sidechain listeners on instrument channels, return buses, and (optionally) master as a
   *listener* (never as a *source*, which would form a circle). Extend `listens_outside`,
   `detector_edge_count`, `Detectors::Sends` and cycle checks across return-to-return taps.
3. **Shared immutable prepared assets and derived tables:**
   - Keep `SamplingData::asset_references()` as the single owner of archive asset closure.
   - Add `SampleId` references from non-sampler nodes in `NodeDefinition::walk` and guard sample
     deletion against dangling references.
   - Move derived immutable tables (wavetable banks, granular source tables, PADsynth tables,
     convolver IR spectra) out of per-voice mutable `io.history` into shared immutable plan storage
     (`prepared_immutable_bytes`), deduplicated by source content and preparation settings. Verify
     `same_tables` compares asset identity on plan replacement.
4. **Fixed-array parameter infrastructure:**
   Extend `LISTS` in `scripts/generate_v2_parameter_domains.py` and `driven.rs` `Quantity` impls
   for fixed-slot arrays (`bands/*/`, `ops/*/`), staying within `ControlIndex::driven(u8)`.

## Stage 2 — Upgrade Existing Modules In Place

### 2A. Core Mix & Dynamics
- **`eq` → 6-band Parametric EQ** (in place; `tilt_eq` stays for quick tilt):
  - Fixed `[EqBand; 6]` (never reordered on drag so automation stays stable), `output_trim`
    (±24 dB).
  - Bands: `enabled`, `shape`, `frequency` (20–20,000 Hz log), `gain` (±24 dB), `q` (0.1–18 log).
  - Defaults (flat initial response): LowCut 30 Hz (off), LowShelf 100 Hz, Bell 400 Hz, Bell 2 kHz,
    HighShelf 8 kHz, HighCut 18 kHz (off); all gains 0 dB, Q 0.7071.
  - Filter states in `io.history` (verify `f32` vs `f64` stability at 20 Hz / 192 kHz). Preview
    curve computed from the exact DSP coefficients. Studio: compact response preview on card +
    interactive curve editor following the Envelope/MSEG gesture architecture.
  - *Open decision (2):* Fold 12/24 dB/oct into `EqShape` (`LowCut12`, `LowCut24`, `LowShelf`,
    `Bell`, `Notch`, `HighShelf`, `HighCut12`, `HighCut24`) and drop `mix` (avoiding phase
    cancellation on dry/wet cuts) vs separate `slope` field + `mix`.
- **`compressor`:**
  - **Fix detector HPF DSP bug** (`crates/engine/src/node/kernels.rs:7522-7553`): move the high-pass
    filter *before* `abs()`/`max()` on independent L/R channels (filtering detector audio rather than
    the rectified envelope). Apply to both internal and external detectors, with an explicit off or
    genuine 20 Hz corner.
  - Add `knee` (dB, 0 = hard), `detector` (`Peak` / `Rms` with defined integration time),
    `auto_release` (optional follow-up), and gain-reduction observation via a `TapSpec` (positive
    attenuation in dB before makeup/mix; no cable port needed on effect chains).
- **`audio_utility`** (Channel / Return / Master):
  `gain` (dB), `invert_left`, `invert_right`, `swap_lr`, `channel_mode` (`Stereo` / `Mono` / `Left`
  / `Right`), `dc_block`.
- **`noise_gate`** (Channel / Return / Master):
  `threshold`, `range` (max attenuation dB), `attack`, `hold`, `release`, `hysteresis`,
  `detector_source: DetectorSource`, GR observation tap.

### 2B. Mod Grid Expansion & Core CV Utilities
- **Mod Grid hosting** (in order):
  1. `mixer` (reuses engine `CONTROL_MIXER`), `drift_generator`, `chaotic_osc` — with per-kind seed
     capability (including an explicit `seed` field on `LfoDefinition` for random LFO shapes so
     removing the generic `grid_seed` wrapper preserves deterministic seed control in both Patch
     and Mod Grid) and `runs_ahead` derived from actual prepass eligibility
     (`validate.rs:699-723`).
  2. `mseg` — generalize Mod Grid preset builder for list fields, mark trigger/gate requirement in
     palette.
  3. `beat_detector`, `pitch_tracker` — reuse existing Audio Tap raw-audio path and delayed
     scheduling.
  4. `script` (Control YAMS) — resolve ADR-0111 vs SOUND-INV-028 explicitly (recommended: preserve
     reset-on-new-renderer for scripts and document as an exception to Mod Grid carry-over).
- **Core CV utilities (Patch + Mod Grid)** — sample-accurate kernels for what quantum-rate Control
  YAMS cannot replace:
  - **`slew_limiter`**: `in`, `rise_cv`, `fall_cv` → `out`; `rise`, `fall`, `link`, `shape`
    (`Linear` / `Exponential`).
  - **`sample_hold`**: `in`, `trig` → `out`; `source` (`Input` / `Noise`, preserving SOUND-INV-011
    silence on unpatched inputs), `mode` (`SampleAndHold` / `TrackAndHold`), `slew`, `seed`.
  - **`clock_divider`**: `clock`, `reset` → `out`; integer `factor` (1..32, divide only), `phase`,
    `pulse_width`.
  - **`attenuverter`** *(or `offset` on `ControlMixer`)*: `scale` (−2..+2), `offset` (−1..+1),
    `clamp`.

### 2C. Asset-Backed Sound Modules
- **`granular_osc`** (in place): tagged `GranularSource::Waveform(GrainSource) | Sample { sample,
  region, root_key }`, plus pitch tracking, playback direction and independent position scan rate.
  Update kernel boundary/Nyquist handling (removing the 110 Hz periodic-table assumption for PCM).
- **`convolver`** (in place): tagged `IrSource::Generated { ir_type, decay, brightness, dynamic } |
  Sample { sample, region, normalize }`, supporting mono and stereo WAV IRs with explicit admission
  cap on duration/partitions and immutable prepared spectra.
- **`wavetable_oscillator`** (in place):
  1. Band-limited mip-levels for existing built-in banks (fixing 5×512 aliasing).
  2. Custom wavetable asset support with explicit cycle geometry (frame size / count).
  3. Warp modes (`Sync` / `Bend` / `Fold` / `PWM`) with aliasing verification.

### 2D. Stereo Carrier/Modulator Vocoder
- **`vocoder`** (in place, after generalized sidechain): stereo carrier with linked mono analysis
  from `DetectorSource` (self-modulate fallback when `Internal`), keeping bounded incremental
  autocorrelation work. Formant shift and unvoiced/sibilance excitation as a follow-up step.

## Stage 3 — New Creative Modules & Note Grid

- **`fm_synth`** (Patch only):
  4-operator phase-modulation synth with internal 1-sample feedback on Op 4 (ADR-0033):
  - Global: `algorithm` (8 fixed named topologies shared by DSP and card diagram), `feedback`,
    `index` (0–16 rad modulator scaling), `index_velocity`, `level`, `glide_time`.
  - Fixed `[FmOperator; 4]`: `ratio` (0.125–32×), `detune` (±100 cents), `level`, `waveform`
    (`Sine` / `Triangle` initially), full `attack`, `decay`, `sustain`, `release` (reusing
    `voice/envelope.rs` segment logic). Confirm voice lifetime/release ownership with patch
    amplifier envelope.
- **`comb_filter`** (Patch only):
  Tuned fractional-delay (allpass/cubic) feedback comb with internal sample-by-sample feedback,
  `in`, `pitch_cv`, `feedback_cv`, `damp_cv` → `out`; `frequency`, `key_tracking`, `polarity`,
  `feedback` (bounded strictly below 1.0 accounting for interpolation gain), `damping`,
  `feedforward`, `mix`.
- **Note Grid:**
  - `transpose`: signed semitones (with octave shortcuts in UI) + `out_of_range` (`Clamp` / `Drop` /
    `Fold`).
  - `note_filter`: `min_key`, `max_key`, `min_velocity`, `max_velocity`, `invert`.
  - `velocity_mapper`: `mode` (`Scale` / `Fixed` / `Invert`), `min`, `max`, `curve`, `fixed`.
  - Extend existing **`Chord`** with chromatic vs diatonic (scale-degree) mode, `inversion` and
    `out_of_range` instead of adding a second chord module.
  - `note_length`: `Fixed` / `Scale` / `Clamp` with explicit open-note (`duration: None`) rules;
    `Legato` / `mono_trim` as a dedicated follow-up step.
  - Charge work and emission ledgers and preserve deterministic `EmissionStep` identities via
    `branch(...)`.
- **`sampler` beat-grid slicing** + manual slice marker adjustment (Studio authoring tool in
  `crates/studio/src/app/samples/`, producing ordinary `SampleZone`s).

## Deferred / Explicitly Cut

- **Deferred until justified:** `disperser` (Channel/Return/Master insert with state in
  `io.history`), zero-latency ADAA `clipper` (only after verifying phase/dry-wet alignment),
  split drum synths (`drum_tonal` + `drum_noise`), `pitch_quantizer`, `cv_math`, transport clock
  multiplier.
- **Cut:** `oscillator` hard sync (already exists), `sampler` crossfade / `PingPong` / transient
  slicing (already exist), per-insert oversampling on `clipper` (conflicts with ADR-0106),
  7-mode `drum_synth` monolith, `gate_logic`, `signal_switch`, external `clock_divider`
  multiplication.

## Open Decisions Before Starting Stage 0B / Stage 1

1. **Bypass semantics:** structural bypass (simpler, 64-frame fade) vs live latency-matched bypass
   (no timing jump on `limiter`/`convolver`).
2. **EQ schema detail:** fold 12/24 dB/oct into `EqShape` without `mix` (cleaner, avoids phase
   cancellation) vs separate `slope` field with `mix`.
3. **`ladder_filter`:** fold into `filter` as `FilterModel::Ladder` vs keep as a separate module
   with clearer naming/description.

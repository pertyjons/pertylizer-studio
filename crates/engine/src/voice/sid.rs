//! Fixed-point SID waveform generator and two-stage half-band decimator.
use super::{
    PitchGlideState, SID_SEQ_STEPS, SidFrequencyRegister, SidModel, SidOscillatorSettings,
    SidPulseWidthRegister, SidQuality,
};
use crate::quantities::{Hertz, SampleRate};
const ACC_FRAC_BITS: u32 = 32;
/// Mask keeping the accumulator within its 24.32 range (wrap at 2^24 cycles).
const ACC_MASK: u64 = (1 << (24 + ACC_FRAC_BITS)) - 1;
/// One full accumulator cycle (2^24) in Q24.32.
const ACC_CYCLE: f64 = (1u64 << (24 + ACC_FRAC_BITS)) as f64;
/// Scale from fractional accumulator units to Q24.32 (2^32).
const ACC_FRAC_SCALE: f64 = (1u64 << ACC_FRAC_BITS) as f64;
/// Accumulator MSB (bit 23 of the integer part) — the sync/ring signal.
const ACC_MSB: u32 = 0x80_0000;

// --- Noise LFSR (plan §2) ----------------------------------------------------
/// 23-bit register mask.
const LFSR_MASK: u32 = 0x7F_FFFF;
/// The eight output-tap bits (22, 20, 16, 13, 11, 7, 4, 2) — also the bits the
/// NMOS bus conflict pulls low when noise is combined with another waveform.
const LFSR_TAP_MASK: u32 =
    (1 << 22) | (1 << 20) | (1 << 16) | (1 << 13) | (1 << 11) | (1 << 7) | (1 << 4) | (1 << 2);
/// The LFSR clocks on accumulator bit 19's 0→1 edge. In Q24.32 that bit has
/// period 2^52 with the rising boundary at odd multiples of 2^51.
const BIT19_EDGE_SHIFT: u32 = 19 + 1 + ACC_FRAC_BITS;
const BIT19_EDGE_OFFSET: u64 = 1 << (19 + ACC_FRAC_BITS);

// --- Waveform mask bits (SeqStep nibble; the chip's control-register order) --
const MASK_TRIANGLE: u8 = 1 << 0;
const MASK_SAWTOOTH: u8 = 1 << 1;
const MASK_PULSE: u8 = 1 << 2;
const MASK_NOISE: u8 = 1 << 3;

// --- 6581 combined-waveform pulldown fit (plan §2 option C, §11 targets) -----
/// Saw+tri run length: a bus bit needs this many set bits below it (plus one
/// above) to survive — fitted so the digital AC RMS lands ~26 dB below the
/// saw's with the fundamental killed, as measured on the chip (§11 gap 1).
const ST_PULLDOWN_RUN: u32 = 3;
/// MSB of the 12-bit waveform bus (bit 11 — distinct from the accumulator's
/// [`ACC_MSB`]).
const BUS_MSB: u32 = 0x800;

/// DC-blocker corner frequency — the C64's output coupling (§11: combined
/// 6581 waveforms carry real DC, e.g. ≈ −0.22 for tri+pulse, which eats mix
/// headroom; reSID's reference path is AC-coupled downstream too).
const DC_BLOCK_HZ: f32 = 16.0;

// --- Waveform DAC (plan §2 "DAC non-linearity", phase 3) ----------------------
/// 6581 waveform-DAC 2R/R resistor ratio. The ideal ladder uses exactly 2R;
/// the 6581's poly-silicon resistors measure ≈ 2.2R, which (together with its
/// missing termination resistor) produces the characteristic non-linear,
/// kinked DAC curve. The 8580 DAC is near-ideal and modelled as linear.
const DAC_6581_RATIO: f64 = 2.20;

/// Per-bit output weights of a 12-bit R-2R ladder with 2R = `k`·R, derived by
/// superposition with a Thevenin walk from the LSB node to the MSB (output)
/// node. `terminated` selects whether the LSB end has the classic 2R
/// termination to ground (the 6581 famously lacks it). Pure circuit analysis —
/// no copied emulator tables (plan §7 licensing).
const fn dac_6581() -> [f32; 4096] {
    let mut weights = [0.0; 12];
    let mut full = 0.0;
    let mut bit = 0;
    while bit < 12 {
        let (mut v, mut r) = (if bit == 0 { 1.0 } else { 0.0 }, DAC_6581_RATIO);
        let mut i = 1;
        while i < 12 {
            let rs = r + 1.0;
            let b = if i == bit { 1.0 } else { 0.0 };
            v = (v * DAC_6581_RATIO + b * rs) / (rs + DAC_6581_RATIO);
            r = rs * DAC_6581_RATIO / (rs + DAC_6581_RATIO);
            i += 1;
        }
        weights[bit] = v;
        full += v;
        bit += 1;
    }
    let mut result = [0.0; 4096];
    let mut i = 0;
    while i < 4096 {
        let mut sum = 0.0;
        let mut b = 0;
        while b < 12 {
            if i & (1 << b) != 0 {
                sum += weights[b];
            }
            b += 1;
        }
        result[i] = (sum / full) as f32;
        i += 1;
    }
    result
}
static DAC_6581: [f32; 4096] = dac_6581();
#[derive(Clone, Copy, PartialEq, Eq)]
enum PureWave {
    None,
    Triangle,
    Sawtooth,
    Pulse,
}

fn poly_blamp(t: f32, dt: f32) -> f32 {
    let dt = dt.max(f32::EPSILON);
    if t < dt && t > -dt {
        // Within the transition region
        let t_norm = t / dt;
        if t_norm < 0.0 {
            // Before the corner
            let x = t_norm + 1.0;
            -dt * x * x * x / 6.0
        } else {
            // After the corner
            let x = t_norm - 1.0;
            dt * x * x * x / 6.0
        }
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SidOscillatorState {
    /// Phase accumulator, Q24.32 (top 24 bits are the SID accumulator).
    acc: u64,
    /// Live played-note register while `TrackVoicePitch` is on. Kept apart from
    /// the authored `freq_reg` param so playback never mutates the value the
    /// save path serializes.
    tracked_freq_reg: Option<u32>,
    /// Per-voice pitch glide state.
    pub(crate) glide: PitchGlideState,
    /// 23-bit noise LFSR, clocked on accumulator bit 19's rising edge.
    lfsr: u32,
    /// Previous sample's sync-input value, for MSB 0→1 edge detection.
    prev_sync: f32,
    /// Half the height of a just-applied sync-reset discontinuity, consumed by
    /// the next generated sample's PolyBLEP residual (0 = no pending step).
    pending_sync_step: f32,
    /// Evaluation distance of that residual, in generated samples ∈ [0, 1]:
    /// how long before the next generated sample the output step occurred.
    pending_sync_d: f32,
    /// Oversampling factor of the previous block — a change invalidates the
    /// half-band filter state.
    last_factor: usize,
    /// Previous sample's combined TEST state (param OR gate input), for the
    /// hard-restart rising edge that reloads the LFSR.
    prev_test_active: bool,
    /// Previous sample's ring-input MSB state, for fold-flip edge detection.
    prev_ring_high: bool,
    /// DC-blocker state: previous input / output sample (host rate).
    dc_x1: f32,
    dc_y1: f32,
    /// Half the height of a just-applied ring fold-flip discontinuity, consumed
    /// by the next generated sample's PolyBLEP residual (0 = no pending step) —
    /// the triangle inverts (`tri → -tri`) at the ring source's MSB edge, a step
    /// the same one-sided BLEP that band-limits the sync reset cleans without
    /// low-passing the real HF sidebands (§11 shoulder-texture).
    pending_ring_step: f32,
    /// Evaluation distance of that residual, in generated samples ∈ [0, 1].
    pending_ring_d: f32,

    // Waveform-sequence playback state (restarted by note_on — program data,
    // not chip state)
    /// Samples into the current driver frame.
    frame_pos: f32,
    /// Driver frames elapsed since the sequence (re)started.
    frame_count: u32,

    filters: [[f32; 11]; 2],
}
impl SidOscillatorState {
    pub(crate) fn initial(settings: SidOscillatorSettings) -> Self {
        Self {
            lfsr: settings.noise_seed.as_u32(),
            last_factor: 1,
            ..Self::default()
        }
    }
    pub(crate) fn trigger(&mut self) {
        self.frame_pos = 0.0;
        self.frame_count = 0;
    }
}
pub(crate) struct Chip<'a> {
    pub(crate) s: &'a mut SidOscillatorState,
    pub(crate) settings: &'a SidOscillatorSettings,
    /// The pulse width now, which automation can move from the authored one.
    pub(crate) pulse_width: SidPulseWidthRegister,
}
impl Chip<'_> {
    pub(crate) fn pitch(&mut self, hz: Hertz) {
        if self.settings.track_pitch {
            self.s.tracked_freq_reg = Some(self.freq_to_reg(hz));
        }
    }
    pub(crate) fn freq_to_reg(&self, freq: Hertz) -> u32 {
        let reg = (f64::from(freq.as_f32()) * f64::from(1u32 << 24)
            / self.settings.clock.clock_hz())
        .round();
        (reg.max(0.0) as u32).min(SidFrequencyRegister::MAX.as_u32())
    }

    /// The frequency register the DSP runs from: the live played-note register
    /// while `TrackVoicePitch` is on, the authored `FreqReg` param (or its
    /// transient automation override) otherwise.
    fn effective_freq_reg(&self) -> u32 {
        let authored = self.settings.freq_reg.as_u32();
        if self.settings.track_pitch {
            self.s.tracked_freq_reg.unwrap_or(authored)
        } else {
            authored
        }
    }

    /// Q24.32 accumulator units per frequency-register unit per generated
    /// sample — the block-constant factor of the increment. Each SID clock adds
    /// `freq_reg` to the 24-bit accumulator, so per generated sample the
    /// advance is `freq_reg * (f_clock / rate)` accumulator units.
    fn reg_to_inc(&self, rate: f64) -> f64 {
        self.settings.clock.clock_hz() / rate * ACC_FRAC_SCALE
    }

    /// Accumulator increment (Q24.32) for a register value, given the
    /// block-constant [`reg_to_inc`](Self::reg_to_inc) factor.
    fn acc_increment(freq_reg_eff: f64, reg_to_inc: f64) -> u64 {
        ((freq_reg_eff * reg_to_inc).round() as u64) & ACC_MASK
    }

    /// Phase increment in cycles per generated sample, for the BLEP windows.
    fn inc_to_dt(inc: u64) -> f32 {
        (inc as f64 / ACC_CYCLE) as f32
    }

    /// The 4-bit waveform mask from the static waveform-bit params.
    fn static_mask(&self) -> u8 {
        (u8::from(self.settings.triangle) * MASK_TRIANGLE)
            | (u8::from(self.settings.sawtooth) * MASK_SAWTOOTH)
            | (u8::from(self.settings.pulse) * MASK_PULSE)
            | (u8::from(self.settings.noise) * MASK_NOISE)
    }

    /// The waveform mask the current driver frame selects: the sequence step
    /// while a sequence is programmed (looping when `SeqLoop` is set, holding
    /// its last step otherwise), the static bits otherwise.
    fn live_mask(&self) -> u8 {
        if self.settings.seq_len.as_u8() == 0 {
            return self.static_mask();
        }
        let rate = u32::from(self.settings.seq_rate.as_u8().max(1));
        let pos = self.s.frame_count / rate;
        let idx = if self.settings.seq_loop {
            pos % u32::from(self.settings.seq_len.as_u8())
        } else {
            pos.min(u32::from(self.settings.seq_len.as_u8() - 1))
        };
        self.settings
            .waveform_steps
            .get(idx as usize)
            .copied()
            .map(super::SidWaveformMask::as_u8)
            .unwrap_or(0)
            & 0xF
    }

    fn live_step_index(&self) -> Option<usize> {
        if self.settings.seq_len.as_u8() == 0 {
            return None;
        }
        let position = self.s.frame_count / u32::from(self.settings.seq_rate.as_u8().max(1));
        let index = if self.settings.seq_loop {
            position % u32::from(self.settings.seq_len.as_u8())
        } else {
            position.min(u32::from(self.settings.seq_len.as_u8() - 1))
        };
        Some(index as usize)
    }

    fn live_freq_reg(&self, inherited: f64) -> f64 {
        let Some(index) = self.live_step_index() else {
            return inherited;
        };
        if self.settings.seq_freq_mask.as_u32() & (1u32 << index) == 0 {
            return inherited;
        }
        self.settings
            .frequency_steps
            .get(index)
            .copied()
            .map_or(inherited, |v| f64::from(v.as_u32()))
    }

    /// Classify a mask for the band-limiting residual (recomputed only when
    /// the mask changes, not per sub-sample).
    fn pure_from_mask(mask: u8) -> PureWave {
        match mask {
            MASK_TRIANGLE => PureWave::Triangle,
            MASK_SAWTOOTH => PureWave::Sawtooth,
            MASK_PULSE => PureWave::Pulse,
            _ => PureWave::None,
        }
    }

    /// The live mask with its frame-constant derived state: the pure-waveform
    /// classification and whether NoiseLock (noise + another waveform) is
    /// active. One derivation shared by the block prologue and the
    /// frame-boundary update, so the two can't diverge.
    fn mask_state(&self) -> (u8, PureWave, bool) {
        let mask = self.live_mask();
        let locked = mask & MASK_NOISE != 0 && mask & !MASK_NOISE != 0;
        (mask, Self::pure_from_mask(mask), locked)
    }

    /// Whether any waveform this block can select needs the oversampled path:
    /// combined masks and noise, whose many small steps PolyBLEP can't clean
    /// (plan §2 hybrid strategy), and the ring-modulated triangle, whose
    /// fold flips are un-BLEPped discontinuities (§11 ring-mod brightness) —
    /// only while a ring source is actually connected (`ring_connected`,
    /// block-constant), since without one no flip can ever occur. With a
    /// sequence programmed, every reachable step is checked so the factor
    /// stays block-constant.
    fn needs_oversample(&self, ring_connected: bool) -> bool {
        let ring_live = self.settings.ring_mod && ring_connected;
        fn needs(m: u8, ring_live: bool) -> bool {
            m & MASK_NOISE != 0 || m.count_ones() > 1 || (ring_live && m & MASK_TRIANGLE != 0)
        }
        if self.settings.seq_len.as_u8() > 0 {
            let len = usize::from(self.settings.seq_len.as_u8()).min(SID_SEQ_STEPS);
            self.settings.waveform_steps[..len]
                .iter()
                .any(|&m| needs(m.as_u8() & 0xF, ring_live))
        } else {
            needs(self.static_mask(), ring_live)
        }
    }

    /// Combined-waveform bus model — the plan §2 **option C** parametric
    /// pulldown, per (mask, model), on top of the plain AND the caller already
    /// produced. 6581: the analog bus conflict pulls a line low unless enough
    /// neighbours drive it high, with a per-combination strength fitted to the
    /// §11 golden A/B measurements (independently derived — no emulator
    /// tables, plan §7):
    ///
    /// - **saw+tri (0x31):** a bit survives only inside a run of set bits
    ///   (three below + one above) — kills the fundamental and leaves narrow
    ///   spikes whose energy sits at high accumulator-bit products
    ///   (~8/16/32·f0), matching the measured chip (ref RMS ≈ −26 dB vs saw).
    /// - **pulse+saw (0x61) / all three (0x71):** the conflict collapses the
    ///   whole bus — only a full run of twelve set bits survives, i.e. the
    ///   output blips once at the very top of the ramp and otherwise reads as
    ///   near-silence, like the chip.
    /// - **pulse+tri (0x51) and noise combinations:** the mild
    ///   neighbour-support model (measured at the A/B floor — keep).
    ///
    /// 8580: modelled as the plain AND (measured at/near the floor for every
    /// combination; its small DC-offset effect is a documented deferral).
    fn combine_bus(&self, mask: u8, v: u32) -> u32 {
        const ST: u8 = MASK_TRIANGLE | MASK_SAWTOOTH;
        const PS: u8 = MASK_PULSE | MASK_SAWTOOTH;
        const PST: u8 = PS | MASK_TRIANGLE;
        match self.settings.model {
            SidModel::Mos6581 => {
                if mask & MASK_NOISE != 0 {
                    return Self::neighbour_support(v);
                }
                match mask & PST {
                    ST => Self::pulldown_run(v, ST_PULLDOWN_RUN),
                    PS | PST => Self::bus_collapse(v),
                    _ => Self::neighbour_support(v),
                }
            }
            SidModel::Mos8580 => v,
        }
    }

    /// Mild 6581 bus conflict: a cleared bit drags a lone neighbour down — a
    /// bit survives only with at least one set neighbour (the former option-B
    /// baseline; still the fitted model for pulse+tri and noise combinations).
    /// `v` is a 12-bit bus value, so the shifts cannot leak past the AND.
    fn neighbour_support(v: u32) -> u32 {
        v & ((v << 1) | (v >> 1))
    }

    /// Strong 6581 bus pulldown: bit `i` survives only when bits
    /// `i-run_below..=i+1` are all set (the bus MSB counts as externally
    /// supported). The fitted option-C form: the run length is the pulldown
    /// strength.
    fn pulldown_run(v: u32, run_below: u32) -> u32 {
        let mut r = v & ((v >> 1) | BUS_MSB);
        for d in 1..=run_below {
            r &= v << d;
        }
        r
    }

    /// Total 6581 bus collapse (pulse+saw combinations): only a full run of
    /// twelve set bits keeps the bus up — the MSB line blips once at the very
    /// top of the ramp, otherwise the output reads as near-silence, like the
    /// chip (§11 gap 2). Closed form of `pulldown_run(v, 11)` without the
    /// upper-neighbour term.
    fn bus_collapse(v: u32) -> u32 {
        if v == 0xFFF { BUS_MSB } else { 0 }
    }

    /// One LFSR shift: `new_bit0 = bit22 XOR bit17`, register shifted left,
    /// masked to 23 bits. While noise is combined with another waveform the
    /// NMOS bus conflict pulls the output-tap bits low ("NoiseLock"): the
    /// register corrupts and stays degenerate until TEST/reset (plan §2).
    fn clock_lfsr(&mut self, noise_locked: bool) {
        let bit = ((self.s.lfsr >> 22) ^ (self.s.lfsr >> 17)) & 1;
        self.s.lfsr = ((self.s.lfsr << 1) | bit) & LFSR_MASK;
        if noise_locked {
            self.s.lfsr &= !LFSR_TAP_MASK;
        }
    }

    /// The 8-bit noise value assembled from LFSR taps 22,20,16,13,11,7,4,2.
    fn noise_output8(sr: u32) -> u32 {
        ((sr >> 22) & 1) << 7
            | ((sr >> 20) & 1) << 6
            | ((sr >> 16) & 1) << 5
            | ((sr >> 13) & 1) << 4
            | ((sr >> 11) & 1) << 3
            | ((sr >> 7) & 1) << 2
            | ((sr >> 4) & 1) << 1
            | ((sr >> 2) & 1)
    }

    /// Advance the accumulator by `inc` and clock the LFSR once per
    /// accumulator-bit-19 rising edge crossed (the chip's noise clock — the
    /// LFSR free-runs regardless of waveform selection). Edge counting is done
    /// on the unwrapped Q24.32 positions, so no 1 MHz loop is needed. The
    /// count is capped: bit 19 rises 16× per full accumulator cycle, so more
    /// than a couple of cycles per generated sample (only reachable at
    /// pathologically low sample rates) carries no audible information and
    /// must not become an unbounded loop.
    fn advance_acc(&mut self, inc: u64, noise_locked: bool) {
        let old = self.s.acc;
        let new_unwrapped = old + inc;
        self.s.acc = new_unwrapped & ACC_MASK;
        let edges = (((new_unwrapped + BIT19_EDGE_OFFSET) >> BIT19_EDGE_SHIFT)
            - ((old + BIT19_EDGE_OFFSET) >> BIT19_EDGE_SHIFT))
            .min(32);
        for _ in 0..edges {
            self.clock_lfsr(noise_locked);
        }
    }

    /// The bipolar DAC sample for the current state — the one conversion used
    /// by the sync pre/post pair and the main generation loop.
    fn dac_sample(&self, mask: u8, acc24: u32, pw: u32, ring_high: bool, test_active: bool) -> f32 {
        self.waveform_12bit(mask, acc24, pw, ring_high, test_active)
            .map_or(0.0, |v| self.dac_to_bipolar(v))
    }

    /// The 12-bit digital waveform value for the current accumulator + LFSR
    /// state under `mask`. Selected waveforms meet on the shared bus: modelled
    /// as a bitwise AND, with the 6581's analog bus conflict additionally
    /// pulling bits low per combination (the parametric option-C model in
    /// [`combine_bus`](Self::combine_bus) — plan §2). Returns `None` when no
    /// waveform bit is set (the DAC input floats — treated as 0).
    fn waveform_12bit(
        &self,
        mask: u8,
        acc24: u32,
        pw: u32,
        ring_high: bool,
        test_active: bool,
    ) -> Option<u32> {
        if mask == 0 {
            return None;
        }
        let mut v = 0xFFFu32;
        if mask & MASK_TRIANGLE != 0 {
            // Saw→triangle fold: MSB selects direct or inverted accumulator;
            // the top 11 bits drive DAC bits 11..1 (LSB is 0) — half the
            // amplitude resolution of the saw. Ring mod XORs the fold
            // direction with the ring source's MSB — triangle only (plan §3).
            let fold = (acc24 & ACC_MSB != 0) ^ ring_high;
            let folded = if fold { !acc24 } else { acc24 } & 0x7F_FFFF;
            v &= (folded >> 12) << 1;
        }
        if mask & MASK_SAWTOOTH != 0 {
            v &= acc24 >> 12;
        }
        if mask & MASK_PULSE != 0 {
            // High while the top 12 accumulator bits are >= the PW register.
            // TEST forces the pulse output high (chip behaviour).
            let high = test_active || (acc24 >> 12) >= pw;
            v &= if high { 0xFFF } else { 0 };
        }
        if mask & MASK_NOISE != 0 {
            v &= Self::noise_output8(self.s.lfsr) << 4;
        }
        if mask.count_ones() > 1 {
            v = self.combine_bus(mask, v);
        }
        Some(v)
    }

    /// The parameter of the same kind as `p`, carrying this module's live
    /// value — the single field → `SidOscillatorParam` mapping shared by
    /// `get_param` and `get_params` (so the value encoding can't diverge).
    fn dac_to_bipolar(&self, v: u32) -> f32 {
        match self.settings.model {
            SidModel::Mos6581 => DAC_6581[(v & 0xFFF) as usize] * 2.0 - 1.0,
            SidModel::Mos8580 => (v as f32) * (2.0 / 4095.0) - 1.0,
        }
    }

    /// Band-limiting residual for the *pure* (single-waveform) shapes at the
    /// current phase: PolyBLEP at saw wrap / pulse edges, PolyBLAMP at the
    /// triangle corners. Combined waveforms are left to the oversample path.
    /// `ring_high` inverts the triangle fold (digital `tri_ring = -tri`), so
    /// its corners swap peak/trough and the residual flips sign with it.
    fn pure_waveform_residual(pure: PureWave, p: f32, dt: f32, pw: u32, ring_high: bool) -> f32 {
        match pure {
            PureWave::None => 0.0,
            // Rising ramp with a -2 step at the wrap.
            PureWave::Sawtooth => -crate::voice::poly_blep(p, dt),
            PureWave::Pulse => {
                let edge = (pw as f32) / 4096.0;
                if edge <= 0.0 {
                    return 0.0; // pw = 0: always high, no edges
                }
                // Low before `edge`, high after, falling at the wrap.
                let rising = crate::voice::poly_blep((p - edge).rem_euclid(1.0), dt);
                let falling = crate::voice::poly_blep(p, dt);
                rising - falling
            }
            PureWave::Triangle => {
                // Trough at p = 0 (slope -4 → +4, Δslope = +8), peak at p = 0.5 (+4 → -4, Δslope = -8);
                // exactly mirrored while the ring input holds the fold inverted.
                let d_trough = if p > 0.5 { p - 1.0 } else { p };
                let r = poly_blamp(p - 0.5, dt) * 8.0 - poly_blamp(d_trough, dt) * 8.0;
                if ring_high { -r } else { r }
            }
        }
    }

    pub(crate) fn frame(
        &mut self,
        rate: SampleRate,
        inputs: [f32; 5],
        connected: [bool; 5],
        last: bool,
    ) -> (f32, f32) {
        let ring_connected = connected[3];
        let test_connected = connected[4];
        let factor =
            if self.settings.quality == SidQuality::High || self.needs_oversample(ring_connected) {
                4
            } else {
                1
            };
        if factor != self.s.last_factor {
            self.s.filters = [[0.0; 11]; 2];
            self.s.last_factor = factor;
        }
        let inherited_freq_reg = f64::from(self.effective_freq_reg());
        let base_pw = self.pulse_width.as_u32();
        let reg_to_inc = self.reg_to_inc(f64::from(rate.as_f32()) * factor as f64);
        let seq_active = self.settings.seq_len.as_u8() > 0;
        let frame_len = rate.as_f32() / self.settings.clock.frame_rate_hz();
        if seq_active {
            self.s.frame_pos += 1.0;
            if self.s.frame_pos >= frame_len {
                self.s.frame_pos -= frame_len;
                self.s.frame_count = self.s.frame_count.wrapping_add(1);
            }
        }
        let (mask, pure, noise_locked) = self.mask_state();
        let live_base_freq = self.live_freq_reg(inherited_freq_reg);
        let mut inc = Self::acc_increment(live_base_freq, reg_to_inc);
        let mut dt = Self::inc_to_dt(inc);
        if !test_connected {
            if self.settings.test && !self.s.prev_test_active {
                self.s.lfsr = self.settings.noise_seed.as_u32();
            }
            self.s.prev_test_active = self.settings.test;
        }
        let mut samples = [0.0; 4];
        // TEST is the param OR the gate input; its rising edge is the
        // hard restart that reloads the LFSR to its deterministic seed.
        let test_active = if test_connected {
            let active = self.settings.test || inputs[4] > 0.5;
            if active && !self.s.prev_test_active {
                self.s.lfsr = self.settings.noise_seed.as_u32();
            }
            self.s.prev_test_active = active;
            active
        } else {
            self.settings.test
        };

        // Ring source: the neighbour voice's MSB gate (triangle-only XOR).
        // A fold flip inverts the triangle (`tri → -tri`) — a step the
        // PolyBLEP below band-limits (computed after `pw` is resolved).
        let ring_high = self.settings.ring_mod && ring_connected && inputs[3] > 0.5;
        let ring_flip = ring_high != self.s.prev_ring_high;
        let ring_prev = self.s.prev_ring_high;
        self.s.prev_ring_high = ring_high;

        // Additive CV in raw register units (offset-from-base — plan §3).
        if connected[0] {
            let reg = (live_base_freq + f64::from(inputs[0])).clamp(0.0, 65535.0);
            inc = Self::acc_increment(reg, reg_to_inc);
            dt = Self::inc_to_dt(inc);
        }
        let pw = if connected[1] {
            (base_pw as f32 + inputs[1]).round().clamp(0.0, 4095.0) as u32
        } else {
            base_pw
        };

        // Ring fold flip → a one-sided PolyBLEP on the triangle-inversion
        // step (post − pre fold), the same band-limiting the sync reset
        // uses. Replaces the old linear crossfade, which low-passed the
        // real HF sidebands (§11 shoulder-texture). Computed here at the
        // pre-reset accumulator so a coincident sync reset superposes; void
        // while TEST holds the output frozen.
        if ring_flip && !test_active {
            let acc24_edge = (self.s.acc >> ACC_FRAC_BITS) as u32;
            let pre = self.dac_sample(mask, acc24_edge, pw, ring_prev, test_active);
            let post = self.dac_sample(mask, acc24_edge, pw, ring_high, test_active);
            // poly_blep is normalized for a ±2 step, hence the h/2 scale.
            self.s.pending_ring_step = (post - pre) * 0.5;
            // 1x: the flip lands mid-sample (gate carries no sub-sample
            // edge). 4x: on the first generated sub-sample (distance 0),
            // matching the sync convention.
            self.s.pending_ring_d = if factor == 1 { 0.5 } else { 0.0 };
        }

        // Hard sync: the master's MSB gate rising through 0.5. For a ramp-ish
        // master the crossing fraction recovers the sub-sample edge position;
        // for a clean 0/1 gate it degrades to the sample midpoint. The edge
        // history is tracked whenever the input is connected — even with the
        // SYNC bit off — so enabling it mid-note never fires a spurious reset.
        if connected[2] {
            let sync_val = inputs[2];
            // TEST dominates: while the accumulator is held at zero a sync
            // edge must not reset it or seed a BLEP step into the frozen
            // output (the edge history still advances below).
            if self.settings.hard_sync
                && !test_active
                && (sync_val > 0.5 && self.s.prev_sync <= 0.5)
            {
                let rise = sync_val - self.s.prev_sync;
                let t = if rise > 1e-6 {
                    ((0.5 - self.s.prev_sync) / rise).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                // The edge happened `1 - t` of a host sample ago; the reset
                // accumulator has since advanced that fraction.
                let frac = (1.0 - t) * factor as f32;
                let acc24_pre = (self.s.acc >> ACC_FRAC_BITS) as u32;
                // Measure the pre/post pair at the post-flip fold (`ring_high`):
                // in the canonical SID topology one master gate feeds both
                // sync and ring, so a reset and fold flip coincide and their
                // BLEP steps superpose (ring: pre_fold→post_fold at acc_pre;
                // sync: acc_pre→acc_post at post_fold).
                let pre = self.dac_sample(mask, acc24_pre, pw, ring_high, test_active);
                {
                    self.s.acc = ((f64::from(frac) * inc as f64) as u64) & ACC_MASK;
                }
                let acc24_post = (self.s.acc >> ACC_FRAC_BITS) as u32;
                let post = self.dac_sample(mask, acc24_post, pw, ring_high, test_active);
                // One-sided PolyBLEP residual for the reset discontinuity
                // (plan §3: band-limit the hard-sync reset). poly_blep is
                // normalized for a ±2 step, hence the h/2 scale.
                self.s.pending_sync_step = (post - pre) * 0.5;
                // Residual evaluation distance: at 1x the output steps at
                // the true edge within this sample (frac ∈ [0, 1]); at 4x
                // the previous host sample already ran through the edge,
                // so the audible step lands exactly on the first
                // generated sub-sample (distance 0).
                self.s.pending_sync_d = if factor == 1 { frac.min(1.0) } else { 0.0 };
            }
            self.s.prev_sync = sync_val;
        }

        // TEST zeroes and holds the accumulator (plan §2) — applied before
        // the sample is generated, like the chip's immediate register
        // write. Any pending sync-reset / ring-flip step is void: the
        // output is frozen.
        if test_active {
            self.s.acc = 0;
            self.s.pending_sync_step = 0.0;
            self.s.pending_ring_step = 0.0;
        }

        // MSB gate output, sampled at host rate (pre-advance).
        let acc24_now = (self.s.acc >> ACC_FRAC_BITS) as u32;
        let msb = if acc24_now & ACC_MSB != 0 { 1.0 } else { 0.0 };

        for k in 0..factor {
            let acc24 = (self.s.acc >> ACC_FRAC_BITS) as u32;
            let p = (self.s.acc as f64 / ACC_CYCLE) as f32;

            let mut sample = self.dac_sample(mask, acc24, pw, ring_high, test_active);
            if !test_active {
                sample += Self::pure_waveform_residual(pure, p, dt, pw, ring_high);
            }
            if self.s.pending_sync_step != 0.0 {
                // After-side PolyBLEP polynomial r(d) = 2d − d² − 1 at the
                // stored step distance. (Evaluating poly_blep at the
                // accumulator phase breaks at 4x: the phase exceeds the
                // sub-sample window for most edge positions and the
                // correction would silently drop.)
                let d = self.s.pending_sync_d;
                sample += self.s.pending_sync_step * (2.0 * d - d * d - 1.0);
                self.s.pending_sync_step = 0.0;
            }
            if self.s.pending_ring_step != 0.0 {
                // Same after-side PolyBLEP for the fold-flip step. Applied
                // on the first generated sub-sample after the flip; a
                // coincident sync step (above) superposes.
                let d = self.s.pending_ring_d;
                sample += self.s.pending_ring_step * (2.0 * d - d * d - 1.0);
                self.s.pending_ring_step = 0.0;
            }
            samples[k] = sample;

            if !test_active {
                self.advance_acc(inc, noise_locked);
            }
        }

        let mut sample = if factor == 1 {
            samples[0]
        } else {
            let mut half = [0.0; 2];
            for k in 0..2 {
                fir(&mut self.s.filters[0], samples[k * 2]);
                half[k] = fir(&mut self.s.filters[0], samples[k * 2 + 1]);
            }
            fir(&mut self.s.filters[1], half[0]);
            fir(&mut self.s.filters[1], half[1])
        } * self.settings.level.as_f32();
        if self.settings.dc_block {
            let r = (1.0 - std::f32::consts::TAU * DC_BLOCK_HZ / rate.as_f32()).clamp(0.0, 1.0);
            let y = sample - self.s.dc_x1 + r * self.s.dc_y1;
            self.s.dc_x1 = sample;
            self.s.dc_y1 = if last && y.abs() < 1e-20 { 0.0 } else { y };
            sample = y;
        }
        (sample, msb)
    }
}

fn fir(delay: &mut [f32; 11], x: f32) -> f32 {
    delay.copy_within(0..10, 1);
    delay[0] = x;
    delay[5] * 0.5
        + (delay[0] + delay[10]) * 0.01318
        + (delay[2] + delay[8]) * (-0.06349)
        + (delay[4] + delay[6]) * 0.30031
}

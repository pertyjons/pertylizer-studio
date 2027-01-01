//! Bounded oral and nasal Kelly–Lochbaum waveguides for the native vocal tract.
use super::{PitchGlideState, VocalTractSettings};
const N_NOMINAL_SECTIONS: usize = 44;
/// Shortest tract (fewest sections → highest formants: soprano / child).
const N_MIN_SECTIONS: usize = 34;
/// Longest tract (most sections → lowest formants: bass). Also the allocated
/// waveguide capacity; the active length never exceeds it.
const N_MAX_SECTIONS: usize = 54;
/// Physical waveguide clock rate in Hz (48 kHz × 2× oversampling), held constant
/// across audio sample rates so tract geometry and formant frequencies stay invariant.
const NOMINAL_TUBE_RATE: f32 = 96_000.0;
/// Glottal open quotient (fixed in 6a).
const GLOTTAL_OQ: f32 = 0.6;
/// Relative position of the glottal flow peak within the open phase.
const GLOTTAL_TP: f32 = 0.6;
/// Drive into the waveguide, and makeup at the lips.
const GLOTTAL_DRIVE: f32 = 0.06;
const OUTPUT_GAIN: f32 = 6.0;
/// Makeup gain on glottal breath noise.
const NOISE_GAIN: f32 = 1.5;
/// Non-zero xorshift seed.
const RNG_SEED: u32 = 0x9E37_79B9;

// --- Source–tract (glottal) coupling ---
/// Glottal-end reflection during the closed phase (near-rigid wall).
const GLOTTAL_R_CLOSED: f32 = 0.97;
/// Glottal-end reflection at peak opening (lossy coupling to the subglottal
/// tract). Lower than closed → the boundary "opens" as the glottis does.
const GLOTTAL_R_OPEN: f32 = 0.65;

// --- Area-function shape (diameters, arbitrary tract units) ---
/// Rest diameter of the wide oral cavity.
const REST_BASE: f32 = 1.6;
/// Rest diameter at the glottis end of the throat taper.
const REST_THROAT: f32 = 0.7;
/// Fraction of the tract (from the glottis) over which the throat opens up.
const THROAT_FRAC: f32 = 0.18;
/// Spatial width of the tongue constriction (larger = tighter/narrower hump).
const TONGUE_WIDTH: f32 = 6.0;
/// Maximum depth the tongue constriction subtracts from the rest diameter.
const TONGUE_DEPTH: f32 = 1.3;
/// Fraction of the tract (toward the lips) that the lip aperture controls.
const LIP_REGION: f32 = 0.85;
/// Diameter scale at the lips when fully rounded (0 lips param).
const LIP_ROUND: f32 = 0.25;
/// Smallest section diameter, so the tube never closes completely.
const MIN_DIAMETER: f32 = 0.05;
/// CV depth: how far ±full-scale CV moves an articulator (in 0..1 units).
const CV_DEPTH: f32 = 0.5;
/// Articulator change below this (0..1 units) skips a profile rebuild.
const ARTIC_EPS: f32 = 0.005;

// --- Nasal branch ---
/// Number of nasal-cavity waveguide sections.
const NOSE_SECTIONS: usize = 28;
/// Main-tract junction (the velum / soft palate) where the nose taps in, at the
/// nominal tract length.
const VELUM_INDEX: usize = 24;
/// Velar tap as a fraction of the (variable) tract length, so the nose stays at
/// the soft palate as the length control changes (24/44 at the nominal length).
const VELUM_FRAC: f32 = VELUM_INDEX as f32 / N_NOMINAL_SECTIONS as f32;
/// Rest diameter of the nasal cavity at its widest (mid-cavity).
const NOSE_BASE: f32 = 1.6;
/// Nasal diameter at the velar and nostril ends (a gentle taper at both ends
/// gives the cavity its anti-resonant character).
const NOSE_END: f32 = 0.9;

/// Hermite smoothstep on `t`, clamped to [0, 1].
#[inline]
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Glottal flow over one normalized period `phase` ∈ [0, 1), open for `oq`.
/// Rosenberg-style two-piece pulse (shared shape with `VoiceSynth`).
#[inline]
fn glottal_flow(phase: f32, oq: f32) -> f32 {
    if phase >= oq {
        return 0.0;
    }
    let x = phase / oq;
    if x < GLOTTAL_TP {
        0.5 * (1.0 - (std::f32::consts::PI * x / GLOTTAL_TP).cos())
    } else {
        (0.5 * std::f32::consts::PI * (x - GLOTTAL_TP) / (1.0 - GLOTTAL_TP)).cos()
    }
}

const MIN_AREA: f32 = 1e-4;
/// Below this magnitude the wave state is flushed to zero, so a ringing-out
/// ladder can't linger in subnormal floats and stall the audio thread.
const DENORMAL_FLOOR: f32 = 1e-20;

/// Flush subnormal/near-zero wave samples to zero so a decaying tail can't
/// stall the audio thread on denormal arithmetic.
#[inline]
fn flush(x: f32) -> f32 {
    if x.abs() < DENORMAL_FLOOR { 0.0 } else { x }
}

pub(crate) const HISTORY: usize = 6 * (N_MAX_SECTIONS + NOSE_SECTIONS);
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VocalTractState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) increment: f32,
    pub(crate) playing: bool,
    phase: crate::dsp::Phase,
    prev_flow: f32,
    rng_state: u32,
    tongue: f32,
    lips: f32,
    constriction: f32,
    sections: usize,
    step_accum: f32,
    prev_out: f32,
    curr_out: f32,
    aa_ic: [[f32; 2]; 2],
}
impl Default for VocalTractState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            increment: 0.0,
            playing: false,
            phase: crate::dsp::Phase::ZERO,
            prev_flow: 0.0,
            rng_state: RNG_SEED,
            tongue: -1.0,
            lips: -1.0,
            constriction: -1.0,
            sections: 0,
            step_accum: 0.0,
            prev_out: 0.0,
            curr_out: 0.0,
            aa_ic: [[0.0; 2]; 2],
        }
    }
}

/// Precompute a 4th-order Butterworth TPT SVF anti-alias lowpass (`[a1, a2, a3]` × 2)
/// clocked at the waveguide rate whenever downsampling (`rate < NOMINAL_TUBE_RATE`).
pub(crate) fn prepare_anti_alias(rate: crate::quantities::SampleRate) -> Option<[[f32; 3]; 2]> {
    let sr = rate.as_f32().max(1.0);
    let tube_step = (NOMINAL_TUBE_RATE / sr).clamp(0.0625, 16.0);
    if tube_step <= 1.0 + 1e-5 {
        return None;
    }
    let tube_rate = sr * tube_step;
    let fc = (0.42 * sr).min(0.45 * tube_rate);
    let g = (std::f32::consts::PI * fc / tube_rate).tan();
    // 4th-order Butterworth damping factors: 2*cos(pi/8) and 2*cos(3*pi/8).
    let ks = [1.847_759_1_f32, 0.765_366_9_f32];
    let mut stages = [[0.0_f32; 3]; 2];
    for (stage, k) in stages.iter_mut().zip(ks) {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        *stage = [a1, a2, a3];
    }
    Some(stages)
}
impl VocalTractState {
    pub(crate) fn start(&mut self) {
        *self = Self {
            playing: true,
            pitch: self.pitch,
            glide: self.glide,
            ..Self::default()
        };
    }
    #[inline]
    fn next_noise(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}
pub(crate) struct Tube<'a> {
    right: &'a mut [f32],
    left: &'a mut [f32],
    new_right: &'a mut [f32],
    new_left: &'a mut [f32],
    k: &'a mut [f32],
    area: &'a mut [f32],
    nose_right: &'a mut [f32],
    nose_left: &'a mut [f32],
    nose_new_right: &'a mut [f32],
    nose_new_left: &'a mut [f32],
    nose_k: &'a mut [f32],
    nose_area: &'a mut [f32],
    active: usize,
    velum_index: usize,
    glottal_reflection: f32,
    velum_opening: f32,
}
impl<'a> Tube<'a> {
    pub(crate) fn borrow(memory: &'a mut [f32], settings: VocalTractSettings) -> Option<Self> {
        if memory.len() != HISTORY {
            return None;
        }
        let (right, memory) = memory.split_at_mut(N_MAX_SECTIONS);
        let (left, memory) = memory.split_at_mut(N_MAX_SECTIONS);
        let (new_right, memory) = memory.split_at_mut(N_MAX_SECTIONS);
        let (new_left, memory) = memory.split_at_mut(N_MAX_SECTIONS);
        let (k, memory) = memory.split_at_mut(N_MAX_SECTIONS);
        let (area, memory) = memory.split_at_mut(N_MAX_SECTIONS);
        let (nose_right, memory) = memory.split_at_mut(NOSE_SECTIONS);
        let (nose_left, memory) = memory.split_at_mut(NOSE_SECTIONS);
        let (nose_new_right, memory) = memory.split_at_mut(NOSE_SECTIONS);
        let (nose_new_left, memory) = memory.split_at_mut(NOSE_SECTIONS);
        let (nose_k, memory) = memory.split_at_mut(NOSE_SECTIONS);
        let nose_area = memory;
        let active = (N_MIN_SECTIONS as f32
            + (N_MAX_SECTIONS - N_MIN_SECTIONS) as f32 * settings.length.as_f32())
        .round() as usize;
        if !(N_MIN_SECTIONS..=N_MAX_SECTIONS).contains(&active) {
            return None;
        }
        let velum_index = (active as f32 * VELUM_FRAC).round() as usize;
        Some(Self {
            right,
            left,
            new_right,
            new_left,
            k,
            area,
            nose_right,
            nose_left,
            nose_new_right,
            nose_new_left,
            nose_k,
            nose_area,
            active,
            velum_index,
            glottal_reflection: GLOTTAL_R_CLOSED,
            velum_opening: settings.nasality.as_f32(),
        })
    }
    pub(crate) fn reset(&mut self) {
        self.right.fill(0.0);
        self.left.fill(0.0);
        self.new_right.fill(0.0);
        self.new_left.fill(0.0);
        self.nose_right.fill(0.0);
        self.nose_left.fill(0.0);
        self.nose_new_right.fill(0.0);
        self.nose_new_left.fill(0.0);
    }
    fn profile(&mut self, tongue: f32, lips: f32, constriction: f32) {
        let lip_scale = LIP_ROUND + (1.0 - LIP_ROUND) * lips;
        let n = self.active;
        for i in 0..n {
            let x = i as f32 / (n - 1) as f32;

            // Rest area: narrow throat near the glottis opening into the cavity.
            let rest = REST_THROAT + (REST_BASE - REST_THROAT) * smoothstep(x / THROAT_FRAC);

            // Tongue constriction: a Gaussian dip at the tongue position.
            let dist = (x - tongue) * TONGUE_WIDTH;
            let dip = constriction * TONGUE_DEPTH * (-(dist * dist)).exp();

            // Lip aperture: scale the mouth-end sections down when rounded.
            let lip_weight = smoothstep((x - LIP_REGION) / (1.0 - LIP_REGION));
            let d = (rest - dip) * (1.0 - lip_weight * (1.0 - lip_scale));

            let diameter = d.max(MIN_DIAMETER);
            self.area[i] = (diameter * diameter).max(MIN_AREA);
        }

        self.update_reflections();
    }
    fn nose_profile(&mut self) {
        for i in 0..NOSE_SECTIONS {
            let x = i as f32 / (NOSE_SECTIONS - 1) as f32;
            // Widest mid-cavity, tapering toward the velar and nostril ends.
            let taper = 1.0 - (2.0 * x - 1.0) * (2.0 * x - 1.0);
            let d = NOSE_END + (NOSE_BASE - NOSE_END) * taper;
            self.nose_area[i] = d * d;
        }
        self.update_nose_reflections();
    }
    fn update_nose_reflections(&mut self) {
        for i in 1..NOSE_SECTIONS {
            let a0 = self.nose_area[i - 1];
            let a1 = self.nose_area[i];
            self.nose_k[i] = (a0 - a1) / (a0 + a1).max(MIN_AREA);
        }
    }

    /// Recompute junction reflection coefficients from the area profile (over
    /// the active sections).
    fn update_reflections(&mut self) {
        for i in 1..self.active {
            let a0 = self.area[i - 1];
            let a1 = self.area[i];
            self.k[i] = (a0 - a1) / (a0 + a1).max(MIN_AREA);
        }
    }

    fn step_with_nose(&mut self, glottal_input: f32) -> f32 {
        let n = self.active;
        let m = NOSE_SECTIONS;
        let v = self.velum_index;

        // Main-tract terminations.
        self.new_right[0] = self.left[0] * self.glottal_reflection + glottal_input;
        self.new_left[n - 1] = self.right[n - 1] * (-0.85);

        // Main-tract interior junctions (pressure junctions), skipping the
        // velum (handled below as a 3-port).
        for i in 1..n {
            if i == v {
                continue;
            }
            let p_j = (1.0 + self.k[i]) * self.right[i - 1] + (1.0 - self.k[i]) * self.left[i];
            self.new_right[i] = p_j - self.left[i];
            self.new_left[i - 1] = p_j - self.right[i - 1];
        }

        // Velum: a lossless 3-port pressure junction connecting the pharyngeal
        // side (right[v-1]), the oral side (left[v]) and the nasal port
        // (nose_left[0]). The velum opening `g` scales the nasal coupling area,
        // so `g=0` collapses the main tract to the same 2-port as the oral path
        // (a closed velum never colours the oral response). The nasal injection
        // is additionally scaled by `g` — strictly dissipative (it only ever
        // attenuates an outgoing wave of the lossless junction), which keeps the
        // partly-open junction passive and unconditionally stable, and silences
        // the nose entirely when the velum is shut.
        let g = self.velum_opening;
        let p_b = self.right[v - 1];
        let p_f = self.left[v];
        let p_nz = self.nose_left[0];
        let a_b = self.area[v - 1];
        let a_f = self.area[v];
        let a_nz = self.nose_area[0] * g;
        let p_j = 2.0 * (a_b * p_b + a_f * p_f + a_nz * p_nz) / (a_b + a_f + a_nz).max(MIN_AREA);
        self.new_right[v] = p_j - p_f;
        self.new_left[v - 1] = p_j - p_b;
        let nose_in = g * (p_j - p_nz);

        // Nasal ladder: inject the junction wave, reflect at the nostril, and
        // scatter through the same pressure junctions as the main tract.
        self.nose_new_right[0] = nose_in;
        self.nose_new_left[m - 1] = self.nose_right[m - 1] * (-0.85);
        for i in 1..m {
            let p_jn = (1.0 + self.nose_k[i]) * self.nose_right[i - 1]
                + (1.0 - self.nose_k[i]) * self.nose_left[i];
            self.nose_new_right[i] = p_jn - self.nose_left[i];
            self.nose_new_left[i - 1] = p_jn - self.nose_right[i - 1];
        }

        let lip_output = self.new_right[n - 1] * (1.0 + (-0.85));
        let nostril_output = self.nose_new_right[m - 1] * (1.0 + (-0.85));

        // One-sample delay + damping + denormal flush for both ladders.
        let d = 0.995;
        for i in 0..n {
            self.right[i] = flush(self.new_right[i] * d);
            self.left[i] = flush(self.new_left[i] * d);
        }
        for i in 0..m {
            self.nose_right[i] = flush(self.nose_new_right[i] * d);
            self.nose_left[i] = flush(self.nose_new_left[i] * d);
        }

        lip_output + nostril_output
    }

    pub(crate) fn sample(
        &mut self,
        s: &mut VocalTractState,
        settings: VocalTractSettings,
        rate: crate::quantities::SampleRate,
        aa_stages: Option<[[f32; 3]; 2]>,
        pitch_hz: f32,
        cv: [f32; 3],
    ) -> f32 {
        let tongue = (settings.tongue.as_f32() + CV_DEPTH * cv[0]).clamp(0.0, 1.0);
        let lips = (settings.lips.as_f32() + CV_DEPTH * cv[1]).clamp(0.0, 1.0);
        if s.sections == 0 {
            self.nose_profile();
        }
        let mut moved = s.sections != self.active;
        if moved {
            // A tract that grows is silent in its new sections.
            self.right[self.active..].fill(0.0);
            self.left[self.active..].fill(0.0);
            s.sections = self.active;
        }
        for (held, now) in [
            (&mut s.tongue, tongue),
            (&mut s.lips, lips),
            (&mut s.constriction, settings.constriction.as_f32()),
        ] {
            if (now - *held).abs() > ARTIC_EPS {
                *held = now;
                moved = true;
            }
        }
        if moved {
            self.profile(s.tongue, s.lips, s.constriction);
        }
        self.velum_opening = (settings.nasality.as_f32() + CV_DEPTH * cv[2]).clamp(0.0, 1.0);
        let sr = rate.as_f32().max(1.0);
        let tube_step = (NOMINAL_TUBE_RATE / sr).clamp(0.0625, 16.0);
        let tube_inc = (pitch_hz / (sr * tube_step)).max(1e-5);
        s.step_accum += tube_step;
        let mut steps = 0usize;
        while s.step_accum >= 1.0 && steps < 16 {
            s.step_accum -= 1.0;
            // Generate glottal excitation directly on the invariant 96 kHz tube clock so
            // downsampling at >96 kHz (e.g. 192 kHz) never drops flow differences and
            // upsampling at <=48 kHz drives every sub-step with its true glottal derivative.
            let flow = glottal_flow(s.phase.as_f32(), GLOTTAL_OQ);
            // Divide by the preceding tube-step phase increment that produced `s.phase` so an
            // abrupt pitch jump without retrigger cannot amplify the finite-difference derivative.
            let mut excitation = (flow - s.prev_flow) / s.increment.max(1e-5);
            s.prev_flow = flow;
            self.glottal_reflection =
                GLOTTAL_R_CLOSED + (GLOTTAL_R_OPEN - GLOTTAL_R_CLOSED) * flow.clamp(0.0, 1.0);
            if settings.breathiness.as_f32() > 0.0 {
                excitation += s.next_noise() * settings.breathiness.as_f32() * NOISE_GAIN;
            }
            let drive = excitation * GLOTTAL_DRIVE;
            let mut out = self.step_with_nose(drive);
            if let Some(stages) = aa_stages {
                for (st, [a1, a2, a3]) in s.aa_ic.iter_mut().zip(stages) {
                    let v3 = out - st[1];
                    let v1 = a1 * st[0] + a2 * v3;
                    let v2 = st[1] + a2 * st[0] + a3 * v3;
                    st[0] = 2.0 * v1 - st[0];
                    st[1] = 2.0 * v2 - st[1];
                    out = v2;
                }
            }
            s.prev_out = s.curr_out;
            s.curr_out = out;
            steps += 1;
            s.phase = s.phase.advance_fract(tube_inc);
            s.increment = tube_inc;
        }
        let radiated = if (tube_step - 1.0).abs() < 1e-5 {
            s.curr_out
        } else {
            s.prev_out + (s.curr_out - s.prev_out) * s.step_accum.clamp(0.0, 1.0)
        };
        radiated * OUTPUT_GAIN * settings.level.as_f32()
    }
}

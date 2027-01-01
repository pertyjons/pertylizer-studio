//! Per-subvoice filter banks and FOF grain rings run in pre-admitted history.
use super::types::formant::{FORMANT_BW, FORMANT_FREQ, FORMANT_GAIN};
use super::{FofSettings, PitchGlideState, PreparedPitchGlide, VoiceSynthSettings};

use crate::quantities::{Hertz, NormalizedValue, SampleRate};

const BANDS: usize = 4;
const GRAINS: usize = 96;
// Each subvoice owns its excitation, decorrelation and four per-band records.
const HEADER: usize = 13;
const FILTER: usize = 8;
const GRAIN: usize = 6;
const RING: usize = 5 + GRAINS * GRAIN;
pub(crate) fn history(voices: NormalizedValue, fof: bool) -> usize {
    let count = (1 + (voices.as_f32() * 15.0).round() as usize).clamp(1, 16);
    count * (HEADER + BANDS * if fof { RING } else { FILTER })
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChoirState {
    pub(crate) pitch: Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) playing: bool,
    vowel: f32,
    block_norm: f32,
}
impl Default for ChoirState {
    fn default() -> Self {
        Self {
            pitch: Hertz::A4,
            glide: PitchGlideState::default(),
            playing: false,
            vowel: 0.0,
            block_norm: 1.0,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Source {
    Filters(VoiceSynthSettings),
    Grains(FofSettings),
}
macro_rules! param {
    ($s:expr,$name:ident) => {
        match $s {
            Source::Filters(s) => s.$name.as_f32(),
            Source::Grains(s) => s.$name.as_f32(),
        }
    };
}
fn hash(voice: usize, note: f32, salt: f32) -> f32 {
    let x = voice as f32 * 0.618_034 + note * 0.019_3 + salt;
    let h = (x.sin() * 43758.547).abs();
    h - h.floor()
}
/// Per-sample inputs for [`Source::sample`].
#[derive(Clone, Copy)]
pub(crate) struct ChoirSampleInputs {
    pub(crate) glide: PreparedPitchGlide,
    pub(crate) pitch_articulation: Option<crate::articulation::VoicePitchSample>,
    pub(crate) cv: [f32; 3],
    pub(crate) block_start: bool,
    pub(crate) connected: [bool; 2],
}

impl Source {
    fn stride(self) -> usize {
        HEADER
            + BANDS
                * match self {
                    Self::Filters(_) => FILTER,
                    Self::Grains(_) => RING,
                }
    }
    pub(crate) fn start(self, state: &mut ChoirState, memory: &mut [f32], rate: SampleRate) {
        memory.fill(0.0);
        state.playing = true;
        state.vowel = param!(self, vowel);
        let note = state.pitch.as_f32();
        for (v, record) in memory.chunks_exact_mut(self.stride()).enumerate() {
            record[0] = if v == 0 {
                if matches!(self, Self::Grains(_)) {
                    1.0
                } else {
                    0.0
                }
            } else {
                hash(v, note, 6.0)
            };
            record[1] = if v == 0 { 0.0 } else { hash(v, note, 4.0) };
            record[2] = if v == 0 {
                0.0
            } else {
                (hash(v, note, 5.0) * (0.004 * rate.as_f32())) as u32 as f32
            };
            let mut seed = 0x9E37_79B9 ^ (v as u32 + 1).wrapping_mul(0x9E37_79B9);
            if matches!(self, Self::Grains(_)) {
                seed ^= note.to_bits();
            }
            write_random(record, seed.max(1));
        }
    }
    fn prepare(self, state: &ChoirState, memory: &mut [f32]) {
        let count = memory.len() / self.stride();
        let note = state.pitch.as_f32();
        for (v, record) in memory.chunks_exact_mut(self.stride()).enumerate() {
            let (detune, vib, jitter, left, right) = if count == 1 {
                (
                    0.0,
                    1.0,
                    1.0,
                    std::f32::consts::FRAC_1_SQRT_2,
                    std::f32::consts::FRAC_1_SQRT_2,
                )
            } else {
                let angle = (((v as f32 / (count - 1) as f32) * 2.0 - 1.0)
                    * param!(self, unison_spread)
                    + 1.0)
                    * 0.5
                    * std::f32::consts::FRAC_PI_2;
                (
                    (hash(v, note, 1.0) * 2.0 - 1.0) * param!(self, unison_detune),
                    1.0 + (hash(v, note, 2.0) * 2.0 - 1.0) * 0.08,
                    1.0 + (hash(v, note, 3.0) * 2.0 - 1.0) * 0.03,
                    angle.cos(),
                    angle.sin(),
                )
            };
            record[6..11].copy_from_slice(&[detune, vib, jitter, left, right]);
        }
    }
    fn coefficients(self, vowel: f32, memory: &mut [f32], rate: SampleRate) -> f32 {
        let pos = vowel.clamp(0.0, 1.0) * 4.0;
        let idx = (pos as usize).min(3);
        let f = pos - idx as f32;
        let shift = 2.0_f32.powf(2.0 * param!(self, formant_shift) - 1.0);
        let sr = rate.as_f32();
        let inv = 1.0 / sr;
        let mut sum = 0.0;
        for b in 0..BANDS {
            let gain = FORMANT_GAIN[idx][b] * (1.0 - f) + FORMANT_GAIN[idx + 1][b] * f;
            sum += gain;
            let hz = FORMANT_FREQ[idx][b] * (1.0 - f) + FORMANT_FREQ[idx + 1][b] * f;
            let bw = FORMANT_BW[idx][b] * (1.0 - f) + FORMANT_BW[idx + 1][b] * f;
            for rec in memory.chunks_exact_mut(self.stride()) {
                let freq = (hz * (shift * rec[8])).max(20.0).min(sr * 0.45);
                match self {
                    Self::Filters(_) => {
                        let offset = HEADER + b * FILTER;
                        let w = 2.0 * std::f32::consts::PI * freq / sr;
                        let alpha = (bw.max(10.0) * std::f32::consts::PI / sr).tanh();
                        let a = 1.0 / (1.0 + alpha);
                        rec[offset + 4..offset + 8].copy_from_slice(&[
                            alpha * a,
                            -2.0 * w.cos() * a,
                            (1.0 - alpha) * a,
                            gain,
                        ]);
                    }
                    Self::Grains(s) => {
                        let offset = HEADER + b * RING;
                        let beta = std::f32::consts::PI
                            * (bw * 2.0_f32.powf(2.0 * s.bandwidth.as_f32() - 1.0)).max(10.0);
                        rec[offset + 2..offset + 5].copy_from_slice(&[
                            freq * inv,
                            (-beta * inv).exp(),
                            gain,
                        ]);
                    }
                }
            }
        }
        if sum > 1e-7 { 1.0 / sum } else { 1.0 }
    }
    pub(crate) fn sample(
        self,
        state: &mut ChoirState,
        memory: &mut [f32],
        rate: SampleRate,
        inputs: ChoirSampleInputs,
    ) -> [f32; 3] {
        let ChoirSampleInputs {
            glide,
            pitch_articulation,
            cv,
            block_start,
            connected,
        } = inputs;
        let [pitch_connected, vowel_connected] = connected;
        let pitch = state
            .glide
            .next_sample_articulated(state.pitch, glide, pitch_articulation);
        if !state.playing {
            return [0.0; 3];
        }
        let base = param!(self, vowel);
        if block_start {
            if !vowel_connected {
                state.vowel = base;
            }
            self.prepare(state, memory);
            state.block_norm = self.coefficients(state.vowel, memory, rate);
        }
        let target = (base + cv[1] * 0.5).clamp(0.0, 1.0);
        if vowel_connected && (target - state.vowel).abs() > 0.001 {
            state.vowel = target;
            state.block_norm = self.coefficients(target, memory, rate);
        }
        let inv = 1.0 / rate.as_f32();
        let vibrato = param!(self, vibrato_depth);
        let vib_inc = param!(self, vibrato_rate) * inv;
        let breath = (param!(self, breathiness) + cv[2]).clamp(0.0, 1.0);
        let count = memory.len() / self.stride();
        let mut mix = [0.0; 3];
        for rec in memory.chunks_exact_mut(self.stride()) {
            if rec[2] > 0.0 {
                rec[2] -= 1.0;
                continue;
            }
            let cents = rec[6] + vibrato * crate::node::kernels::fractal_sine(rec[1]);
            let semis = cv[0].clamp(-60.0, 60.0) + cents / 100.0;
            let mut random = (rec[11] as u32) << 16 | rec[3] as u32;
            let sample = match self {
                Self::Filters(s) => {
                    let inc = (pitch.as_f32() * 2.0_f32.powf(semis / 12.0) * inv).max(1e-5);
                    // An unrepresentably large step advances whole cycles with zero fractional phase.
                    let inc = if inc.is_finite() { inc } else { f32::MAX };
                    // A cycle keeps the shape that it started with.
                    if rec[12] == 0.0 {
                        rec[12] = 0.3 + s.open_quotient.as_f32() * 0.6;
                    }
                    let oq = rec[12];
                    let t = rec[0] / oq;
                    let flow = if rec[0] >= oq {
                        0.0
                    } else if t < 0.6 {
                        0.5 * (1.0 - (std::f32::consts::PI * t / 0.6).cos())
                    } else {
                        (0.5 * std::f32::consts::PI * (t - 0.6) / (1.0 - 0.6)).cos()
                    };
                    let mut excitation = (flow - rec[4]) / inc;
                    rec[4] = flow;
                    if breath > 0.0 {
                        excitation += (crate::node::kernels::clock_random(&mut random) * 2.0 - 1.0)
                            * breath
                            * 2.0;
                    }
                    let tilt = s.tilt.as_f32();
                    if tilt > 0.0 {
                        let fc = 10000.0 * (1.0 - tilt) + 1200.0 * tilt;
                        rec[5] += (1.0 - (-2.0 * std::f32::consts::PI * fc * inv).exp())
                            * (excitation - rec[5]);
                        excitation = rec[5];
                    }
                    let mut sum = 0.0;
                    for band in rec[HEADER..].as_chunks_mut::<FILTER>().0 {
                        let y = band[4] * (excitation - band[1])
                            - band[5] * band[2]
                            - band[6] * band[3];
                        band[1] = band[0];
                        band[0] = excitation;
                        band[3] = band[2];
                        band[2] = y;
                        sum += y * band[7];
                    }
                    rec[0] += inc;
                    if rec[0] >= 1.0 {
                        rec[0] = rec[0].fract();
                        rec[12] = 0.0;
                    }
                    rec[1] = (rec[1] + vib_inc * rec[7]).fract();
                    sum * state.block_norm
                }
                Self::Grains(s) => {
                    let ratio = if !pitch_connected && vibrato == 0.0 {
                        (rec[6] / 1200.0).exp2()
                    } else {
                        (semis / 12.0).exp2()
                    };
                    rec[0] += (pitch.as_f32() * ratio * inv).clamp(0.000001, 0.5);
                    let fire = rec[0] >= 1.0;
                    if fire {
                        rec[0] -= 1.0;
                    }
                    if vibrato != 0.0 {
                        rec[1] = (rec[1] + vib_inc * rec[7]).fract();
                    }
                    let attack = ((0.0003 + s.skirt.as_f32() * (0.003 - 0.0003)) * rate.as_f32())
                        .round()
                        .max(1.0);
                    let mut sum = 0.0;
                    for band in rec[HEADER..].as_chunks_mut::<RING>().0 {
                        let (meta, storage) = band.split_at_mut(5);
                        let grains = storage.as_chunks_mut::<GRAIN>().0;
                        let mut head = (meta[0] as usize) % GRAINS;
                        let mut count = (meta[1] as usize).min(GRAINS);
                        if fire {
                            grains[head] = [0.0, meta[2], meta[4], 1.0, meta[3], 0.0];
                            head = (head + 1) % GRAINS;
                            count = (count + 1).min(GRAINS);
                        }
                        for k in 0..count {
                            let g = &mut grains[(head + GRAINS - count + k) % GRAINS];
                            if g[3] < 0.001 {
                                continue;
                            }
                            let attack_env = if g[5] < attack {
                                0.5 - 0.5
                                    * crate::node::kernels::fractal_sine(
                                        0.25 + 0.5 * (g[5] / attack),
                                    )
                            } else {
                                1.0
                            };
                            sum +=
                                g[2] * g[3] * attack_env * crate::node::kernels::fractal_sine(g[0]);
                            g[0] = (g[0] + g[1]).fract();
                            g[3] *= g[4];
                            g[5] += 1.0;
                        }
                        while count > 0 && grains[(head + GRAINS - count) % GRAINS][3] < 0.001 {
                            count -= 1;
                        }
                        meta[0] = head as f32;
                        meta[1] = count as f32;
                    }
                    let noise = crate::node::kernels::clock_random(&mut random) * 2.0 - 1.0;
                    rec[5] += (1.0 - (-2.0 * std::f32::consts::PI * 5000.0 * inv).exp())
                        * (noise - rec[5]);
                    sum * state.block_norm + rec[5] * breath * 0.5
                }
            };
            write_random(rec, random);
            mix[0] += sample;
            mix[1] += sample * rec[9];
            mix[2] += sample * rec[10];
        }
        let norm = 1.0 / (count as f32).sqrt();
        mix.map(|x| crate::node::kernels::rational_tanh(x * norm * param!(self, level)))
    }
}

// Two exactly representable halves keep the float history finite for every RNG state.
fn write_random(record: &mut [f32], state: u32) {
    record[3] = (state & 65535) as f32;
    record[11] = (state >> 16) as f32;
}

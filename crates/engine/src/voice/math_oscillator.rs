//! Per-voice mathematical synthesis algorithms and delay-line cursors.
use super::{MathAlgo, PitchGlideState};
use crate::dsp::{BufferIndex, Phase};
use crate::hash::RtRng;
use crate::quantities::{Hertz, SampleRate};
use std::f32::consts::{PI, TAU};

/// Local frame counter for Karplus-Strong burst countdown.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct OscFrameCounter(usize);

impl OscFrameCounter {
    const ZERO: Self = Self(0);

    #[inline]
    const fn new(count: usize) -> Self {
        Self(count)
    }

    #[inline]
    const fn as_usize(self) -> usize {
        self.0
    }
}

pub(crate) const DELAY_SIZE: usize = 4800;
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathOscillatorState {
    algo: MathAlgo,
    pub(crate) pitch: Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) frequency: Hertz,
    pub(crate) held: bool,
    phase: Phase,
    sample_rate: SampleRate,
    lorenz_x: f32,
    lorenz_y: f32,
    lorenz_z: f32,
    last_sample: f32,
    logistic_x: f32,
    write_pos: BufferIndex,
    burst_remaining: OscFrameCounter,
    rng: RtRng,
    time_counter: u32,
    shepard_phases: [f32; 6],
    supersaw_phases: [f32; 7],
}
impl MathOscillatorState {
    pub(crate) fn new(settings: super::MathOscillatorSettings, rate: SampleRate) -> Self {
        Self {
            algo: settings.algorithm,
            pitch: settings.frequency,
            glide: PitchGlideState::default(),
            frequency: settings.frequency,
            held: false,
            phase: Phase::ZERO,
            sample_rate: rate,
            lorenz_x: 0.1,
            lorenz_y: 0.0,
            lorenz_z: 0.0,
            last_sample: 0.0,
            logistic_x: 0.3,
            write_pos: BufferIndex::ZERO,
            burst_remaining: OscFrameCounter::ZERO,
            rng: RtRng::new(0x004D_4154_4801),
            time_counter: 0,
            shepard_phases: [0.0; 6],
            supersaw_phases: [0.0; 7],
        }
    }
    fn noise(&mut self) -> f32 {
        self.rng.next_bipolar()
    }
    pub(crate) fn generate_sample(
        &mut self,
        delay_line: &mut [f32],
        a: f32,
        b: f32,
        c: f32,
    ) -> f32 {
        let t = self.phase.as_f32();
        let dt = crate::dsp_math::phase_increment(self.frequency, self.sample_rate);

        let sample = match self.algo {
            // ================================================================
            // CATEGORY A: Phase-based (Stateless)
            // ================================================================
            MathAlgo::SineFM => {
                // Basic FM synthesis: carrier modulated by modulator
                let mod_index = a * 5.0;
                let mod_ratio = 1.0 + b * 7.0;
                (TAU * t + mod_index * (TAU * t * mod_ratio).sin()).sin()
            }

            MathAlgo::TanChaos => {
                // Tan distortion with noise
                let tan_freq = 1.0 + b * 3.0;
                let tan_val = (TAU * t * tan_freq).tan().clamp(-10.0, 10.0) * 0.1;
                let noise_amt = c * self.noise() * 0.3;
                (tan_val * a + noise_amt).clamp(-1.0, 1.0)
            }

            MathAlgo::SuperSaw => {
                // Multiple independently detuned PolyBLEP sawtooth voices.
                let spread = a * 0.05;
                let num_saws = (3 + (b * 4.0) as usize).min(7);
                let center = (num_saws as f32 - 1.0) * 0.5;
                let mut sum = 0.0;
                for i in 0..num_saws {
                    let detune = (i as f32 - center) * spread;
                    let voice_dt = dt * (1.0 + detune);
                    if voice_dt > 0.0 && voice_dt < 0.5 {
                        let saw_phase = self.supersaw_phases[i];
                        let mut saw = 2.0 * saw_phase - 1.0;
                        saw -= crate::voice::poly_blep(saw_phase, voice_dt);
                        sum += saw;
                        self.supersaw_phases[i] = (saw_phase + voice_dt).rem_euclid(1.0);
                    }
                }
                sum / num_saws as f32
            }

            MathAlgo::BitWise => {
                // Digital glitch / bytebeat style
                let t_int = (t * 256.0 * (1.0 + b * 15.0)) as u32;
                let shift_a = (a * 8.0) as u32 + 1;
                let shift_b = (c * 8.0) as u32 + 1;
                let val = (t_int.wrapping_mul(t_int >> shift_a | t_int >> shift_b)) & 255;
                (val as f32 / 128.0) - 1.0
            }

            MathAlgo::WaveFolder => {
                // West coast style wave folding
                let input = (TAU * t).sin();
                let fold_amt = 1.0 + a * 8.0;
                let offset = b * 2.0 - 1.0;
                ((input + offset) * fold_amt).sin()
            }

            MathAlgo::Formant => {
                // FOF-style vocal formant grain. The bare `sin·exp(-d·t)`
                // form aliases badly at typical decay rates: at t=1 the
                // envelope is still ~exp(-d) and jumps to 1.0 at the next
                // phase wrap, producing a slope discontinuity that bleeds
                // up to Nyquist, plus a strong DC bias from the asymmetric
                // first positive lobe. Three shaping terms fix both:
                // half-cosine attack and release ramps that force the
                // grain to start and end at zero with zero slope, and an
                // exponential decay normalized to reach exactly 0 at t=1.
                let formant_freq = 1.0 + a * 20.0;
                let decay_rate = 1.0 + b * 15.0;
                let attack_len = 0.1;
                let release_start = 0.9;
                let attack = if t < attack_len {
                    0.5 - 0.5 * (PI * t / attack_len).cos()
                } else {
                    1.0
                };
                let release = if t > release_start {
                    let r = (t - release_start) / (1.0 - release_start);
                    0.5 + 0.5 * (PI * r).cos()
                } else {
                    1.0
                };
                let raw_env = (-t * decay_rate).exp();
                let end_env = (-decay_rate).exp();
                let env = ((raw_env - end_env) / (1.0 - end_env)).max(0.0);
                let carrier = (TAU * t * formant_freq).sin();
                carrier * env * attack * release
            }

            MathAlgo::PhaseDist => {
                // Casio CZ style phase distortion
                let dist_amt = 0.1 + a * 0.9;
                let bent_phase = if t < 0.5 {
                    (t / 0.5).powf(dist_amt) * 0.5
                } else {
                    1.0 - ((1.0 - t) / 0.5).powf(dist_amt) * 0.5
                };
                (TAU * bent_phase).sin()
            }

            MathAlgo::Metallic => {
                // Ring modulation for metallic tones
                let ratio = 1.0 + a * 10.0;
                let mix = b;
                let carrier = (TAU * t).sin();
                let modulator = (TAU * t * ratio).sin();
                carrier * (1.0 - mix) + carrier * modulator * mix
            }

            MathAlgo::Fractal => {
                // Weierstrass-like fractal function
                let num_harmonics = 3 + (a * 5.0) as i32;
                let base = 2.0 + b * 1.5;
                let mut sum = 0.0;
                let mut amp = 1.0;
                let mut freq = 1.0;
                for _ in 0..num_harmonics {
                    sum += amp * (TAU * t * freq).cos();
                    amp *= 0.5;
                    freq *= base;
                }
                sum * 0.5
            }

            MathAlgo::Chebyshev => {
                // Chebyshev polynomial waveshaping
                let order = 2.0 + a * 8.0;
                let input = (TAU * t).sin();
                // Chebyshev polynomial: cos(n * acos(x))
                (order * input.clamp(-1.0, 1.0).acos()).cos()
            }

            MathAlgo::Walsh => {
                // Walsh function synthesis (sum of square waves with binary periods)
                let num_terms = 2 + (a * 6.0) as i32;
                let mut sum = 0.0;
                let mut normalization = 0.0;
                for i in 0..num_terms {
                    let period = 1 << i;
                    let walsh_t = (t * period as f32).floor() as i32;
                    let sign = if walsh_t % 2 == 0 { 1.0 } else { -1.0 };
                    let weight = 1.0 / (i + 1) as f32;
                    sum += sign * weight;
                    normalization += weight;
                }
                sum / normalization * b * 2.0
            }

            MathAlgo::Pulsar => {
                // Pulsar synthesis (windowed sine bursts)
                let duty = 0.1 + a * 0.4;
                let window_shape = b;
                if t < duty {
                    let local_t = t / duty;
                    let window = if window_shape < 0.5 {
                        // Hann window
                        0.5 * (1.0 - (TAU * local_t).cos())
                    } else {
                        // Gaussian-ish
                        let x = local_t * 2.0 - 1.0;
                        (-x * x * 4.0).exp()
                    };
                    (TAU * local_t).sin() * window
                } else {
                    0.0
                }
            }

            MathAlgo::Shepard => {
                // Shepard tone — six logarithmically-spaced sine layers spanning
                // six octaves. Each layer carries its own phase accumulator so the
                // sines integrate at their true frequency (the parent `t` is one
                // wrapping phase ramp and cannot drive multiple frequencies at
                // once without emitting the partial-cycle DC bias / clicks the
                // earlier implementation produced).
                //
                // - param_a (`a`): sweep position in [0, 1). External modulation
                //   advances it; the algorithm wraps via `rem_euclid` so any
                //   sawtooth/LFO range produces a continuous rise (or fall).
                // - param_b (`b`): Gaussian envelope width (0.15..0.65,
                //   default 0.4 at b=0.5). Centered at `pos = 0.5` so the bottom
                //   and top registers fade out near the wrap boundaries —
                //   that's what makes the rise sound continuous rather than
                //   discontinuous when a register snaps from top to bottom.
                const NUM_LAYERS: usize = 6;
                let sweep = a.rem_euclid(1.0);
                let center = 0.5;
                let width = 0.15 + b * 0.5;
                let two_w_sq = 2.0 * width * width;
                let base_freq = self.frequency.as_f32();
                let inv_sr = 1.0 / self.sample_rate.as_f32();
                let mut sum = 0.0;
                let mut weight = 0.0;
                for i in 0..NUM_LAYERS {
                    let layer_offset = i as f32 / NUM_LAYERS as f32;
                    let pos = (layer_offset + sweep).rem_euclid(1.0);
                    let centered = pos - center;
                    let amp = (-(centered * centered) / two_w_sq).exp();
                    let freq_mult = 2.0f32.powf(pos * NUM_LAYERS as f32 - 3.0);
                    let phase_inc = base_freq * freq_mult * inv_sr;
                    self.shepard_phases[i] = (self.shepard_phases[i] + phase_inc).rem_euclid(1.0);
                    sum += amp * (TAU * self.shepard_phases[i]).sin();
                    weight += amp;
                }
                if weight > 1e-6 { sum / weight } else { 0.0 }
            }

            // ================================================================
            // CATEGORY B: Iterative/Chaotic (Stateful)
            // ================================================================
            MathAlgo::Bytebeat => {
                // Classic bytebeat: t * ((t>>A) | (t>>B))
                let t = self.time_counter;
                self.time_counter = self.time_counter.wrapping_add(1);
                let shift_a = (a * 12.0) as u32 + 1;
                let shift_b = (b * 12.0) as u32 + 1;
                let val = t.wrapping_mul((t >> shift_a) | (t >> shift_b)) & 255;
                (val as f32 / 128.0) - 1.0
            }

            MathAlgo::Lorenz => {
                // Lorenz attractor chaos
                let sigma = 10.0;
                let rho = 28.0;
                let beta = 8.0 / 3.0;
                let speed = 0.001 + a * 0.01;
                let dt_chaos = speed;

                let dx = sigma * (self.lorenz_y - self.lorenz_x);
                let dy = self.lorenz_x * (rho - self.lorenz_z) - self.lorenz_y;
                let dz = self.lorenz_x * self.lorenz_y - beta * self.lorenz_z;

                self.lorenz_x += dx * dt_chaos;
                self.lorenz_y += dy * dt_chaos;
                self.lorenz_z += dz * dt_chaos;

                // Clamp Lorenz values to prevent divergence
                self.lorenz_x = self.lorenz_x.clamp(-50.0, 50.0);
                self.lorenz_y = self.lorenz_y.clamp(-50.0, 50.0);
                self.lorenz_z = self.lorenz_z.clamp(0.0, 100.0);

                // Normalize output (Lorenz x typically ranges -20 to 20)
                (self.lorenz_x * 0.05 * b).clamp(-1.0, 1.0)
            }

            MathAlgo::Logistic => {
                // Logistic map chaos
                let r = 3.0 + a; // r from 3.0 to 4.0 (chaotic region)
                let next = r * self.logistic_x * (1.0 - self.logistic_x);
                // Reseed if finite-precision rounding lands on an absorbing endpoint (`0.0`/`1.0`)
                // or locks onto the unstable fixed point `x* = 1 - 1/r` (e.g. `0.75` at `r = 4.0`),
                // which would otherwise collapse to permanent DC.
                let stuck_fixed_point = r > 3.0 && (next - self.logistic_x).abs() <= 1e-6;
                self.logistic_x =
                    if !next.is_finite() || next <= 1e-6 || next >= 1.0 - 1e-6 || stuck_fixed_point
                    {
                        0.3
                    } else {
                        next
                    };
                // Center and scale output
                (self.logistic_x * 2.0 - 1.0) * b
            }

            MathAlgo::FeedbackFM => {
                // Self-modulating FM
                let feedback_amt = a * 3.0;
                let sample = (TAU * t + self.last_sample * feedback_amt).sin();
                self.last_sample = sample;
                sample
            }

            MathAlgo::Vosim => {
                // VOSIM: Voice simulation via squared sine pulses
                // A = formant freq multiplier (1-20x), B = decay per pulse, C = number of pulses
                let num_pulses = 1 + (c * 5.0) as i32; // 1-6 pulses
                let formant = 1.0 + a * 19.0; // formant 1x-20x base freq
                let decay = 0.3 + b * 0.69; // decay 0.3-0.99

                // Each pulse occupies 1/num_pulses of the period
                let pulse_width = 1.0 / num_pulses as f32;
                let pulse_index = (t / pulse_width) as i32;
                let local_t = (t / pulse_width).fract();

                if pulse_index < num_pulses {
                    // Squared sine pulse with exponential decay
                    let sin_val = (TAU * local_t * formant).sin();
                    let envelope = decay.powi(pulse_index);
                    sin_val * sin_val * envelope
                } else {
                    0.0
                }
            }

            // ================================================================
            // CATEGORY C: Buffer-based
            // ================================================================
            MathAlgo::KarplusStrong => {
                // Karplus-Strong physical modeling
                let delay_samples =
                    (self.sample_rate.as_f32() / self.frequency.as_f32().max(1.0)).round() as usize;
                let delay_samples = delay_samples.clamp(1, 4799);

                // Read from delay line
                let read_pos = self.write_pos.delay_read(delay_samples, DELAY_SIZE);
                let val = delay_line[read_pos.as_usize()];

                // Low-pass filter (averaging)
                let prev_pos = read_pos.delay_read(1, DELAY_SIZE);
                let damping = 0.9 + a * 0.09; // 0.9 to 0.99
                let filtered = (val + delay_line[prev_pos.as_usize()]) * 0.5 * damping;

                // Add burst noise if triggered
                let burst_noise = if self.burst_remaining.as_usize() > 0 {
                    self.burst_remaining =
                        OscFrameCounter::new(self.burst_remaining.as_usize() - 1);
                    self.noise() * b
                } else {
                    0.0
                };

                // Write to delay line
                let output = filtered + burst_noise;
                delay_line[self.write_pos.as_usize()] = output;
                self.write_pos = self.write_pos.advance(DELAY_SIZE);

                output
            }
        };

        // Advance phase
        self.phase = self.phase.advance(dt);

        // Final clamp (level applied by the caller after modulation).
        sample.clamp(-1.0, 1.0)
    }

    /// Reset chaos/iteration state for deterministic note starts.
    pub(crate) fn reset_state(&mut self) {
        self.phase = Phase::ZERO;
        self.lorenz_x = 0.1;
        self.lorenz_y = 0.0;
        self.lorenz_z = 0.0;
        self.logistic_x = 0.3;
        self.last_sample = 0.0;
        self.time_counter = 0;
        self.shepard_phases = [0.0; 6];
        self.supersaw_phases = [0.0; 7];
    }

    /// Trigger a burst for Karplus-Strong.
    pub(crate) fn trigger_burst(&mut self, delay_line: &mut [f32]) {
        let delay_samples = (self.sample_rate.as_f32() / self.frequency.as_f32()).round() as usize;
        self.burst_remaining = OscFrameCounter::new(delay_samples.min(DELAY_SIZE));
        // Clear delay line for clean start
        delay_line.fill(0.0);
        self.write_pos = BufferIndex::ZERO;
    }
}

//! In-place complex Fourier transform for the spectral effect kernels.
use crate::inserts::FftSizeOption;

/// Leave headroom for squared FFT magnitudes at the largest supported transform size.
#[inline]
pub(crate) fn spectral_input(sample: f32) -> f32 {
    if sample.abs() <= 4_294_967_296.0 {
        sample
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Forward,
    Inverse,
}

/// Unnormalized in both directions. Analysis and synthesis share the scale
/// with the overlap-add window. Both planes must match the admitted FFT size.
pub(crate) fn transform(
    size: FftSizeOption,
    direction: Direction,
    real: &mut [f32],
    imag: &mut [f32],
) -> bool {
    transform_pow2(size.size(), direction, real, imag)
}

/// Unnormalized radix-2 FFT for any power-of-two size in `2..=4096`.
pub(crate) fn transform_pow2(
    n: usize,
    direction: Direction,
    real: &mut [f32],
    imag: &mut [f32],
) -> bool {
    if n.count_ones() != 1 || !(2..=4096).contains(&n) || real.len() != n || imag.len() != n {
        return false;
    }

    let shift = usize::BITS - n.trailing_zeros();
    for index in 0..n {
        let reversed = index.reverse_bits() >> shift;
        if index < reversed {
            real.swap(index, reversed);
            imag.swap(index, reversed);
        }
    }

    let mut width = 2;
    for stage in 0..n.trailing_zeros() {
        let (root_re, forward_im) = ROOTS[stage as usize];
        let root_im = match direction {
            Direction::Forward => forward_im,
            Direction::Inverse => -forward_im,
        };
        for (re, im) in real
            .chunks_exact_mut(width)
            .zip(imag.chunks_exact_mut(width))
        {
            let half = width / 2;
            let (mut twiddle_re, mut twiddle_im) = (1.0_f64, 0.0_f64);
            for i in 0..half {
                let j = i + half;
                // A unit twiddle fits binary32. Keep its recurrence in binary64
                // to avoid accumulating angle and gain errors over a long stage.
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "unit-circle coordinates fit f32"
                )]
                let (wr, wi) = (twiddle_re as f32, twiddle_im as f32);
                let tr = wr * re[j] - wi * im[j];
                let ti = wr * im[j] + wi * re[j];
                re[j] = re[i] - tr;
                im[j] = im[i] - ti;
                re[i] += tr;
                im[i] += ti;
                (twiddle_re, twiddle_im) = (
                    twiddle_re * root_re - twiddle_im * root_im,
                    twiddle_re * root_im + twiddle_im * root_re,
                );
            }
        }
        width *= 2;
    }
    true
}

/// exp(-2πi / width) for the radix-two stages from width 2 through 4096.
const ROOTS: [(f64, f64); 12] = [
    (-1.0, 0.0),
    (0.0, -1.0),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.923_879_532_511_286_7, -0.382_683_432_365_089_8),
    (0.980_785_280_403_230_4, -0.19509032201612825),
    (0.995_184_726_672_196_9, -0.098_017_140_329_560_6),
    (0.998_795_456_205_172_4, -0.049067674327418015),
    (0.999_698_818_696_204_2, -0.024541228522912288),
    (0.9999247018391445, -0.012271538285719925),
    (0.999_981_175_282_601_1, -0.006_135_884_649_154_475),
    (0.999_995_293_809_576_2, -0.003_067_956_762_965_976),
    (0.999_998_823_451_701_9, -0.0015339801862847655),
];

/// Symmetric Hann windows and their four-hop synthesis normalization.
/// Built into read-only data. Instances only own writable stream history.
struct Hann<const N: usize> {
    samples: [f32; N],
    scale: f32,
}
const fn hann<const N: usize>(cos_step: f64, sin_step: f64) -> Hann<N> {
    let mut samples = [0.0; N];
    let (mut x, mut y) = (1.0, 0.0);
    let mut i = 0;
    while i < N {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "Hann window values are in [0,1]"
        )]
        {
            samples[i] = (0.5 * (1.0 - x)) as f32;
        }
        (x, y) = (x * cos_step - y * sin_step, y * cos_step + x * sin_step);
        i += 1;
    }
    let mut peak = 0.0_f32;
    i = 0;
    while i < N / 4 {
        let mut sum = 0.0;
        let mut h = 0;
        while h < 4 {
            let value = samples[i + h * (N / 4)];
            sum += value * value;
            h += 1;
        }
        peak = peak.max(sum);
        i += 1;
    }
    Hann {
        samples,
        scale: 1.0 / (N as f32 * peak),
    }
}
static HANN_512: Hann<512> = hann(0.9999244068454518, 0.012295551828667399);
static HANN_1024: Hann<1024> = hann(0.9999811384617625, 0.0061418825059790854);
static HANN_2048: Hann<2048> = hann(0.9999952892103223, 0.003069455515838622);
static HANN_4096: Hann<4096> = hann(0.9999988228770051, 0.001534354784326925);
fn window(size: FftSizeOption) -> (&'static [f32], f32) {
    match size {
        FftSizeOption::Fft512 => (&HANN_512.samples, HANN_512.scale),
        FftSizeOption::Fft1024 => (&HANN_1024.samples, HANN_1024.scale),
        FftSizeOption::Fft2048 => (&HANN_2048.samples, HANN_2048.scale),
        FftSizeOption::Fft4096 => (&HANN_4096.samples, HANN_4096.scale),
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StreamState {
    cursor: usize,
    filled: usize,
    frozen: bool,
    was_unfrozen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Processing {
    Blur {
        temporal: crate::quantities::NormalizedValue,
        frequency: crate::quantities::NormalizedValue,
        freeze: bool,
    },
    Pitch {
        ratio: f32,
        freeze: bool,
    },
}

impl Processing {
    /// Mono history includes an input ring, an output accumulator,
    /// two FFT planes, and effect-specific spectral memories.
    pub(crate) fn history(self, size: FftSizeOption) -> usize {
        let n = size.size();
        4 * n
            + (n / 2 + 1)
                * match self {
                    Self::Blur { .. } => 1,
                    Self::Pitch { .. } => 4,
                }
    }
    fn spectrum(self, re: &mut [f32], im: &mut [f32], memory: &mut [f32], state: &mut StreamState) {
        let n = re.len();
        let bins = n / 2 + 1;
        match self {
            Self::Blur {
                temporal,
                frequency,
                freeze,
            } => {
                let temporal = temporal.as_f32();
                if !freeze {
                    if temporal >= 1.0 {
                        // At `blur_time = 1.0`, the unfrozen recurrence `(1 - 1)*mag + 1*mem`
                        // cannot decay any captured spectrum (whether fully frozen or partially
                        // captured during initial freeze); reset `memory` to the unfrozen zero
                        // resting state.
                        memory[..bins].fill(0.0);
                    } else {
                        for k in 0..bins {
                            memory[k] =
                                (1.0 - temporal) * re[k].hypot(im[k]) + temporal * memory[k];
                        }
                    }
                    state.was_unfrozen = true;
                    state.frozen = false;
                } else if !state.frozen {
                    if !state.was_unfrozen {
                        // Frozen from the start: capture incoming audio until
                        // the first full FFT window completes, then lock `memory` so initial
                        // freeze sustains audio instead of permanent silence.
                        for k in 0..bins {
                            memory[k] = re[k].hypot(im[k]);
                        }
                        if state.filled >= n {
                            state.frozen = true;
                        }
                    } else {
                        state.frozen = true;
                    }
                }
                let radius = (frequency.as_f32() * 64.0) as usize;
                for k in 0..bins {
                    let low = k.saturating_sub(radius);
                    let high = (k + radius + 1).min(bins);
                    let mut magnitude = 0.0;
                    for value in &memory[low..high] {
                        magnitude += value;
                    }
                    magnitude /= (high - low) as f32;
                    let (sin, cos) = im[k].atan2(re[k]).sin_cos();
                    re[k] = magnitude * cos;
                    im[k] = magnitude * sin;
                }
            }
            Self::Pitch { ratio, freeze } => {
                // Canonical half-plane phase encoding in `prev[k]`:
                //   valid bin: `±(PREV_BIAS + atan2(cim, cre))` where `(cre, cim)` is rotated into
                //   the right half-plane (`re >= 0`), so `|prev[k]|` lies in `[2.42, 5.58]` and
                //   the sign bit records the `pi` half-turn with zero mantissa loss. This makes
                //   `deviation` and `true_bin` bit-identical for anti-phase stereo channels (`R = -L`),
                //   eliminating half-bin tie-breaking divergence.
                //   `0.0` (cold memory) and `INVALID_PHASE` (10.0) fall outside `[2.0, 7.0]`.
                // In `accum[k]`, wrapped synthesis phases lie in `[0, TAU)`, `INVALID_PHASE` (10.0)
                // marks inactive bins, and values above 15.0 hold temporary `SEED_OFFSET + ph` seeds.
                const PREV_BIAS: f32 = 4.0;
                const INVALID_PHASE: f32 = 10.0;
                const SEED_OFFSET: f32 = 20.0;
                const PREV_PHASE_MAG_FLOOR: f32 = 1e-6;
                let (prev, tail) = memory.split_at_mut(bins);
                let (accum, tail) = tail.split_at_mut(bins);
                let (mag, phase) = tail.split_at_mut(bins);
                let step = std::f32::consts::FRAC_PI_2;
                let has_prev = state.was_unfrozen || state.filled > n / 4;
                if freeze {
                    if state.frozen {
                        for k in 0..bins {
                            phase[k] = (phase[k] + accum[k]).rem_euclid(std::f32::consts::TAU);
                            let (sin, cos) = phase[k].sin_cos();
                            re[k] = mag[k] * cos;
                            im[k] = mag[k] * sin;
                        }
                    } else {
                        let mut cur_energy = 0.0_f32;
                        let mut cap_energy = 0.0_f32;
                        for k in 0..bins {
                            cur_energy += re[k] * re[k] + im[k] * im[k];
                            cap_energy += mag[k] * mag[k];
                        }
                        let capture = state.was_unfrozen
                            || state.filled == 0
                            || cur_energy >= cap_energy * 0.95;
                        for k in 0..bins {
                            let m = re[k].hypot(im[k]);
                            let flipped = re[k] < 0.0 || (re[k] == 0.0 && im[k] < 0.0);
                            let (cre, cim) = if flipped {
                                (-re[k], -im[k])
                            } else {
                                (re[k], im[k])
                            };
                            let half_ph = cim.atan2(cre);
                            let enc_mag = PREV_BIAS + half_ph;
                            let ph = if flipped {
                                (half_ph + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                            } else {
                                half_ph.rem_euclid(std::f32::consts::TAU)
                            };
                            let prev_abs = prev[k].abs();
                            let prev_valid = has_prev && (2.0..=7.0).contains(&prev_abs);
                            let deviation = if prev_valid {
                                let prev_half = prev_abs - PREV_BIAS;
                                let prev_flipped = prev[k] < 0.0;
                                let flip_pi = if flipped ^ prev_flipped {
                                    std::f32::consts::PI
                                } else {
                                    0.0
                                };
                                let delta_ph = (enc_mag - PREV_BIAS) - prev_half + flip_pi;
                                let mut d =
                                    (delta_ph - step * k as f32).rem_euclid(std::f32::consts::TAU);
                                if d > std::f32::consts::PI {
                                    d -= std::f32::consts::TAU;
                                }
                                d
                            } else {
                                0.0
                            };
                            prev[k] = if m > PREV_PHASE_MAG_FLOOR {
                                if flipped { -enc_mag } else { enc_mag }
                            } else {
                                INVALID_PHASE
                            };
                            if capture {
                                mag[k] = m;
                                phase[k] = ph;
                                accum[k] = step * k as f32 + deviation;
                            } else {
                                phase[k] = (phase[k] + accum[k]).rem_euclid(std::f32::consts::TAU);
                                let (sin, cos) = phase[k].sin_cos();
                                re[k] = mag[k] * cos;
                                im[k] = mag[k] * sin;
                            }
                        }
                        if state.filled == 0 || state.was_unfrozen || state.filled >= n + n / 4 {
                            state.frozen = true;
                        }
                    }
                } else if (ratio - 1.0).abs() < 1e-6 {
                    // Unity ratio (0 semitones): preserve the exact analysis spectrum for
                    // perfect overlap-add reconstruction (including sub-bin low frequencies
                    // near DC) while keeping phase trackers synchronized for smooth moves.
                    state.frozen = false;
                    state.was_unfrozen = true;
                    for k in 0..bins {
                        let m = re[k].hypot(im[k]);
                        let flipped = re[k] < 0.0 || (re[k] == 0.0 && im[k] < 0.0);
                        let (cre, cim) = if flipped {
                            (-re[k], -im[k])
                        } else {
                            (re[k], im[k])
                        };
                        let half_ph = cim.atan2(cre);
                        let enc_mag = PREV_BIAS + half_ph;
                        let ph = if flipped {
                            (half_ph + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                        } else {
                            half_ph.rem_euclid(std::f32::consts::TAU)
                        };
                        if m > PREV_PHASE_MAG_FLOOR {
                            prev[k] = if flipped { -enc_mag } else { enc_mag };
                            accum[k] = ph;
                        } else {
                            prev[k] = INVALID_PHASE;
                            accum[k] = INVALID_PHASE;
                        }
                    }
                } else {
                    let reset_accum = !has_prev || state.frozen;
                    state.frozen = false;
                    state.was_unfrozen = true;
                    if reset_accum {
                        accum.fill(INVALID_PHASE);
                    }
                    // `mag` accumulates L1 magnitude per destination bin; `re[bins..n]` (free
                    // conjugate-mirror scratch overwritten below) accumulates L2 energy `sum m^2`
                    // for bins `1..bins - 1`; `phase` accumulates magnitude-weighted phase
                    // increment so multi-bin collisions advance `accum[dest]` once per hop.
                    mag.fill(0.0);
                    phase.fill(0.0);
                    re[bins..n].fill(0.0);
                    for k in 0..bins {
                        let m = re[k].hypot(im[k]);
                        let flipped = re[k] < 0.0 || (re[k] == 0.0 && im[k] < 0.0);
                        let (cre, cim) = if flipped {
                            (-re[k], -im[k])
                        } else {
                            (re[k], im[k])
                        };
                        let half_ph = cim.atan2(cre);
                        let enc_mag = PREV_BIAS + half_ph;
                        let ph = if flipped {
                            (half_ph + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                        } else {
                            half_ph.rem_euclid(std::f32::consts::TAU)
                        };
                        let prev_abs = prev[k].abs();
                        let prev_valid = has_prev && (2.0..=7.0).contains(&prev_abs);
                        let deviation = if prev_valid {
                            let prev_half = prev_abs - PREV_BIAS;
                            let prev_flipped = prev[k] < 0.0;
                            let flip_pi = if flipped ^ prev_flipped {
                                std::f32::consts::PI
                            } else {
                                0.0
                            };
                            let delta_ph = (enc_mag - PREV_BIAS) - prev_half + flip_pi;
                            let mut d =
                                (delta_ph - step * k as f32).rem_euclid(std::f32::consts::TAU);
                            if d > std::f32::consts::PI {
                                d -= std::f32::consts::TAU;
                            }
                            d
                        } else {
                            0.0
                        };
                        prev[k] = if m > PREV_PHASE_MAG_FLOOR {
                            if flipped { -enc_mag } else { enc_mag }
                        } else {
                            INVALID_PHASE
                        };
                        let true_bin = k as f32 + deviation / step;
                        let shifted_bin = true_bin * ratio;
                        // Exclude real-only DC (`k == 0`) from pitch-shifted accumulation so
                        // sign flips on `re[0]` cannot map a spurious ±pi deviation into bin 1,
                        // and reject out-of-band frequencies at or above Nyquist (`n / 2`)
                        // before rounding so they cannot fold back through the real-only Nyquist bin.
                        if k > 0 && shifted_bin >= 0.0 && shifted_bin < (n / 2) as f32 {
                            // Bias rounding slightly away from exact half-integers (threshold at
                            // ~0.4968 instead of 0.5000) so odd-bin octave-down shifts (e.g.
                            // bin 17 * 0.5 = 8.5 ± 2e-6) never ping-pong across bins between hops.
                            let dest = ((shifted_bin + 0.503_183_1).floor() as usize).min(bins - 2);
                            let inc = (step * k as f32 + deviation) * ratio;
                            if m > PREV_PHASE_MAG_FLOOR && accum[dest] > 7.0 && m >= mag[dest] {
                                let parity = ((dest ^ k) & 1) as f32 * std::f32::consts::PI;
                                let seeded = (ph + parity).rem_euclid(std::f32::consts::TAU);
                                accum[dest] = SEED_OFFSET + seeded;
                            }
                            mag[dest] += m;
                            phase[dest] += m * inc;
                            if dest > 0 && dest < bins - 1 {
                                re[n - dest] += m * m;
                            }
                        }
                    }
                    for k in 0..bins {
                        if mag[k] > PREV_PHASE_MAG_FLOOR {
                            if accum[k] > 15.0 {
                                accum[k] =
                                    (accum[k] - SEED_OFFSET).rem_euclid(std::f32::consts::TAU);
                            } else if accum[k] > 7.0 {
                                let inc = phase[k] / mag[k];
                                accum[k] = inc.rem_euclid(std::f32::consts::TAU);
                            } else {
                                let inc = phase[k] / mag[k];
                                accum[k] = (accum[k] + inc).rem_euclid(std::f32::consts::TAU);
                            }
                            // By Parseval's theorem for a Hann window, collapsing a tone's bins
                            // yields `sum m^2 = (3/8) * (N/2 * A)^2`; `sqrt(1.5 * sum m^2) = 0.75`
                            // compensates the 4/3 ratio between single-Hann and Hann^2 OLA while
                            // `min(mag[k], ...)` preserves isolated single-bin spectra at 1.0.
                            let out_mag = if k > 0 && k < bins - 1 {
                                mag[k].min((1.5 * re[n - k]).sqrt())
                            } else {
                                mag[k]
                            };
                            let (sin, cos) = accum[k].sin_cos();
                            re[k] = out_mag * cos;
                            im[k] = out_mag * sin;
                        } else {
                            accum[k] = INVALID_PHASE;
                            re[k] = 0.0;
                            im[k] = 0.0;
                        }
                    }
                }
            }
        }
        im[0] = 0.0;
        im[bins - 1] = 0.0;
        for k in 1..bins - 1 {
            let mirror = re.len() - k;
            re[mirror] = re[k];
            im[mirror] = -im[k];
        }
    }
}

/// Process one interleaved channel in place after dry samples are copied into
/// the output. Layout and scratch sizes are fixed during admission.
pub(crate) fn channel(
    size: FftSizeOption,
    processing: Processing,
    mix: crate::quantities::NormalizedValue,
    state: &mut StreamState,
    history: &mut [f32],
    audio: &mut [f32],
    channel: usize,
) {
    let n = size.size();
    if history.len() != processing.history(size) || channel > 1 {
        return;
    }
    let (ring, tail) = history.split_at_mut(n);
    let (overlap, tail) = tail.split_at_mut(n);
    let (real, tail) = tail.split_at_mut(n);
    let (imag, memory) = tail.split_at_mut(n);
    let (window, scale) = window(size);
    for frame in audio.as_chunks_mut::<2>().0 {
        let dry = spectral_input(frame[channel]);
        ring[state.cursor] = dry;
        state.cursor = (state.cursor + 1) % n;
        state.filled = state.filled.saturating_add(1).min(n + n / 4);
        if matches!(processing, Processing::Blur { freeze: false, .. }) {
            state.was_unfrozen = true;
        }
        // `ring[state.cursor]` holds the sample written `N - 1` frames ago, aligning dry
        // with the overlap-add STFT wet path's exact `N - 1`-frame algorithmic latency.
        let aligned_dry = ring[state.cursor];
        if state.cursor.is_multiple_of(n / 4) {
            for j in 0..n {
                real[j] = ring[(state.cursor + j) % n] * window[j];
            }
            imag.fill(0.0);
            if !transform(size, Direction::Forward, real, imag) {
                return;
            }
            processing.spectrum(real, imag, memory, state);
            if !transform(size, Direction::Inverse, real, imag) {
                return;
            }
            for j in 0..n {
                overlap[(state.cursor + j) % n] += real[j] * window[j] * scale;
            }
        }
        let wet = overlap[state.cursor];
        overlap[state.cursor] = 0.0;
        frame[channel] = aligned_dry * (1.0 - mix.as_f32()) + wet * mix.as_f32();
    }
}

impl crate::inserts::SpectralBlurSettings {
    pub(crate) fn processing(self) -> Processing {
        Processing::Blur {
            temporal: self.blur_time,
            frequency: self.blur_freq,
            freeze: self.freeze,
        }
    }
}
impl crate::inserts::PhaseVocoderSettings {
    pub(crate) fn processing(self) -> Processing {
        Processing::Pitch {
            ratio: 2.0_f32.powf(self.pitch_shift.as_f32() / 12.0),
            freeze: self.freeze,
        }
    }
}

/// Input ring, zero-padded real and imaginary Fourier planes, and prefix energy.
pub(crate) const TRACKER_HISTORY: usize = 2048 + 4096 * 2 + 2049;

/// Wiener–Khinchin linear autocorrelation. Zero padding prevents wraparound and
/// prefix energies normalize each candidate over its own overlapping samples.
pub(crate) fn track(
    settings: crate::voice::PitchTrackerSettings,
    rate: crate::quantities::SampleRate,
    state: &mut crate::voice::PitchTrackerState,
    history: &mut [f32],
) {
    const N: usize = 2048;
    if history.len() != TRACKER_HISTORY {
        return;
    }
    let (ring, tail) = history.split_at_mut(N);
    let (real, tail) = tail.split_at_mut(2 * N);
    let (imag, energy) = tail.split_at_mut(2 * N);
    let sr = rate.as_f32();
    let min_f = settings.min_freq.as_f32();
    let max_f = settings.max_freq.as_f32();
    let minimum = ((sr / max_f).floor() as usize).max(1);
    let maximum = ((sr / min_f).ceil() as usize).min(1024);
    if min_f >= max_f || minimum > maximum {
        state.gate = false;
        return;
    }
    energy[0] = 0.0;
    for i in 0..N {
        let v = ring[(state.cursor + i) % N];
        real[i] = v;
        energy[i + 1] = energy[i] + v * v;
    }
    if energy[N] < 1e-8 {
        state.gate = false;
        return;
    }
    real[N..].fill(0.0);
    imag.fill(0.0);
    if !transform(FftSizeOption::Fft4096, Direction::Forward, real, imag) {
        return;
    }
    for i in 0..real.len() {
        real[i] = real[i] * real[i] + imag[i] * imag[i];
    }
    imag.fill(0.0);
    if !transform(FftSizeOption::Fft4096, Direction::Inverse, real, imag) {
        return;
    }
    fn correlation(lag: usize, energy: &[f32], real: &[f32]) -> f32 {
        let denominator = (energy[N - lag] * (energy[N] - energy[lag]))
            .max(0.0)
            .sqrt();
        if denominator > 1e-10 {
            real[lag] / 4096.0 / denominator
        } else {
            0.0
        }
    }
    // Estimate fractional lag shift and vertex height for a local correlation maximum.
    // For short periods (lag < 32), the exact 3-point cosine interpolator eliminates parabolic
    // bias near Nyquist/2 (e.g. 7500 Hz at 32 kHz, period 4.27 samples).
    fn refine_peak(lag: usize, prev: f32, val: f32, next: f32) -> (f32, f32) {
        if lag < 32 && val > 1e-6 {
            let cos_w = ((prev + next) / (2.0 * val)).clamp(-1.0, 1.0);
            if cos_w.abs() < 0.999 {
                let w = cos_w.acos();
                let sin_w = w.sin();
                if w > 1e-6 && sin_w.abs() > 1e-6 {
                    let s_term = (next - prev) / (2.0 * sin_w);
                    let shift = (s_term.atan2(val) / w).clamp(-0.5, 0.5);
                    let est = val.hypot(s_term).max(val).min(1.0);
                    return (shift, est);
                }
            }
        }
        let divisor = prev - 2.0 * val + next;
        if val >= prev && val >= next && divisor < -1e-10 {
            let shift = (0.5 * (prev - next) / divisor).clamp(-0.5, 0.5);
            let est = (val - 0.25 * (prev - next) * shift).max(val).min(1.0);
            (shift, est)
        } else {
            (0.0, val.min(1.0))
        }
    }
    // Scan true local maxima in `[minimum, maximum]` whose refined frequency falls within
    // `[min_f, max_f]` (with 0.1% boundary tolerance). Strong harmonics above `max_freq`
    // (e.g. 375 Hz + 5x 750 Hz with `max_freq = 600`) therefore do not suppress a valid
    // in-range fundamental, while pure tones above `max_freq` are rejected below by the
    // Blackman-windowed Goertzel fundamental check (-58 dB sidelobe rejection).
    fn in_authored_range(lag: usize, shift: f32, sr: f32, min_f: f32, max_f: f32) -> bool {
        let refined_lag = lag as f32 + shift;
        if refined_lag <= 0.0 {
            return false;
        }
        let refined_freq = sr / refined_lag;
        refined_freq >= min_f * 0.999 && refined_freq <= max_f * 1.001
    }
    let mut best_peak_est = 0.0_f32;
    let mut prev = correlation(minimum - 1, energy, real);
    for lag in minimum..=maximum {
        let value = correlation(lag, energy, real);
        let next = if lag + 1 < N {
            correlation(lag + 1, energy, real)
        } else {
            f32::NEG_INFINITY
        };
        if value > prev && value >= next && value > 0.0 {
            let (s, est) = refine_peak(lag, prev, value, next);
            if in_authored_range(lag, s, sr, min_f, max_f) && est > best_peak_est {
                best_peak_est = est;
            }
        }
        prev = value;
    }
    if best_peak_est <= 0.0 {
        state.gate = false;
        return;
    }
    // Prefer the earliest local maximum whose interpolated peak reaches 90% of the strongest
    // in-range local maximum so integer-lag quantization neither favors a 2x/4x subharmonic
    // nor rejects valid short fractional periods.
    let threshold = best_peak_est * 0.9;
    let mut peak = 0usize;
    let mut shift = 0.0_f32;
    let mut best_interp = 0.0_f32;
    prev = correlation(minimum - 1, energy, real);
    for lag in minimum..=maximum {
        let value = correlation(lag, energy, real);
        let next = if lag + 1 < N {
            correlation(lag + 1, energy, real)
        } else {
            f32::NEG_INFINITY
        };
        if value > prev && value >= next && value > 0.0 {
            let (s, est) = refine_peak(lag, prev, value, next);
            if in_authored_range(lag, s, sr, min_f, max_f) && est >= threshold {
                peak = lag;
                shift = s;
                best_interp = est;
                break;
            }
        }
        prev = value;
    }
    // Evaluate Blackman-windowed Goertzel tonal ratio at `freq` (-58 dB sidelobe rejection).
    // For a pure sinusoid of amplitude A, |X_blk(w)| = (0.42 * N / 2) * A and
    // sqrt(sum (w[i]*x[i])^2) = sqrt(0.3046 * N / 2) * A, so `tone_norm` normalizes to 1.0.
    fn blackman_goertzel_ratio(ring: &[f32], cursor: usize, freq: f32, sr: f32) -> f32 {
        let tone_norm = (2.0 * 0.3046 / (0.42 * 0.42 * N as f32)).sqrt();
        let omega = std::f32::consts::TAU * freq / sr;
        let coeff = 2.0 * omega.cos();
        let cos_step = (std::f32::consts::TAU / N as f32).cos();
        let mut c_prev = cos_step;
        let mut c_curr = 1.0_f32;
        let mut w_energy = 0.0_f32;
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..N {
            let c2 = 2.0 * c_curr * c_curr - 1.0;
            let w = 0.42 - 0.5 * c_curr + 0.08 * c2;
            let sample = ring[(cursor + i) % N] * w;
            w_energy += sample * sample;
            let v = sample + coeff * a - b;
            b = a;
            a = v;
            let c_next = 2.0 * cos_step * c_curr - c_prev;
            c_prev = c_curr;
            c_curr = c_next;
        }
        let mag = (a * a + b * b - coeff * a * b).max(0.0).sqrt() * tone_norm;
        (mag / (w_energy.sqrt() + 1e-10)).clamp(0.0, 1.0)
    }
    if peak == 0 {
        state.gate = false;
        return;
    }
    // Disambiguate strong in-range harmonics (e.g. 375 Hz + 5x 750 Hz with default
    // max_freq = 2000 Hz, where lag 64 reaches r = 0.923 >= 0.90 while the true fundamental
    // at lag 128 reaches r = 1.0): if a stronger peak exists later, check integer period
    // multiples k = 2..=8 and promote when a strictly stronger in-range peak also carries
    // genuine Blackman-Goertzel fundamental energy (>= 0.05, well above -58 dB sidelobes).
    // Pure short fractional tones (e.g. 7500 Hz @ 32 kHz) have ~0 subharmonic energy and
    // stay on their earliest peak.
    for _ in 0..3 {
        if best_interp >= best_peak_est * 0.995 {
            break;
        }
        let cur_lag = peak as f32 + shift;
        let mut promoted = false;
        for k in 2..=8usize {
            let target = (k as f32 * cur_lag).round() as usize;
            if target > maximum + 2 {
                break;
            }
            let lo = (peak + 1).max(target.saturating_sub(2));
            let hi = (target + 2).min(maximum);
            if lo > hi {
                continue;
            }
            let mut cand_peak = 0usize;
            let mut cand_shift = 0.0_f32;
            let mut cand_est = best_interp * 1.005;
            for lag_c in lo..=hi {
                let c_prev = correlation(lag_c - 1, energy, real);
                let c_val = correlation(lag_c, energy, real);
                let c_next = if lag_c + 1 < N {
                    correlation(lag_c + 1, energy, real)
                } else {
                    f32::NEG_INFINITY
                };
                if c_val > c_prev && c_val >= c_next && c_val > 0.0 {
                    let (s_c, est_c) = refine_peak(lag_c, c_prev, c_val, c_next);
                    if in_authored_range(lag_c, s_c, sr, min_f, max_f) && est_c > cand_est {
                        cand_peak = lag_c;
                        cand_shift = s_c;
                        cand_est = est_c;
                    }
                }
            }
            if cand_peak != 0 {
                let cand_freq = (sr / (cand_peak as f32 + cand_shift)).max(min_f).min(max_f);
                if blackman_goertzel_ratio(ring, state.cursor, cand_freq, sr) >= 0.05 {
                    peak = cand_peak;
                    shift = cand_shift;
                    best_interp = cand_est;
                    promoted = true;
                    break;
                }
            }
        }
        if !promoted {
            break;
        }
    }
    let lag = peak as f32 + shift;
    if lag > 0.0 {
        state.frequency = (sr / lag).max(min_f).min(max_f);
    }
    let tone_ratio = blackman_goertzel_ratio(ring, state.cursor, state.frequency, sr);
    // Reject pure out-of-range tones independently of sensitivity while preserving genuine
    // fundamentals beneath strong out-of-range harmonics (e.g. 375 Hz + 10x 750 Hz @ 48 kHz):
    // - When `|excl_freq - state.frequency| >= 3 * (sr / N)`, Blackman sidelobes are <= -58 dB,
    //   so `tone_ratio >= 0.05` proves genuine fundamental energy at `state.frequency`.
    // - When `< 3` FFT bins apart (which implies `excl_lag > N / 6 = 341`, where parabolic
    //   interpolation error on a pure tone is < 1e-5), pure out-of-range tones (375/400/470 Hz
    //   @ 192 kHz) reach `est >= best_interp * 0.998` while even a 10x harmonic stays <= 0.9802.
    if peak > 2 {
        let three_bins_hz = 3.0 * sr / N as f32;
        let mut excl_prev = correlation(1, energy, real);
        for excl_lag in 2..peak {
            let value = correlation(excl_lag, energy, real);
            let next = correlation(excl_lag + 1, energy, real);
            if value > excl_prev && value >= next && value > 0.0 {
                let (s, est) = refine_peak(excl_lag, excl_prev, value, next);
                let refined_lag = excl_lag as f32 + s;
                let excl_freq = if refined_lag > 0.0 {
                    sr / refined_lag
                } else {
                    0.0
                };
                let above_max = excl_freq > max_f * 1.001;
                if excl_lag < minimum || above_max {
                    let far_enough_for_blackman =
                        (excl_freq - state.frequency).abs() >= three_bins_hz;
                    let is_pure_oob = if far_enough_for_blackman {
                        est >= best_interp * 0.98 && tone_ratio < 0.05
                    } else {
                        est >= best_interp * 0.998
                    };
                    if is_pure_oob {
                        state.gate = false;
                        return;
                    }
                }
            }
            excl_prev = value;
        }
    }
    let confidence = (best_interp.clamp(0.0, 1.0) * tone_ratio).sqrt();
    state.gate = confidence > settings.sensitivity.as_f32();
}
mod pad;
pub(crate) use pad::{PAD_SIZE, pad_base_bin, prepare_pad};
#[cfg(test)]
mod tests;

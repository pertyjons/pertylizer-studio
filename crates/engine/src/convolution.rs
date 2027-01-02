//! Stereo overlap-save convolution. Each channel reserves its spectra and delay
//! history at admission. Impulse responses are generated before rendering.
use crate::dsp::NoiseState;
use crate::inserts::{ConvolverSettings, ConvolverSource, FftSizeOption, ImpulseResponse};
use crate::quantities::{ChannelLayout, SampleRate};
use crate::sample::PreparedSample;
use crate::spectral::Direction;

/// Maximum admitted duration for sample-backed convolution impulse responses (seconds).
pub(crate) const MAX_SAMPLE_IR_SECONDS: f32 = 4.0;

const HALF: usize = 512;
/// Algorithmic block latency of overlap-save convolution (`HALF - 1 = 511` frames).
pub(crate) const LATENCY_FRAMES: usize = HALF - 1;
const FFT: usize = 2 * HALF;
const BINS: usize = HALF + 1;
const PLANE_PAIR: usize = 2 * BINS;
const SIZE: FftSizeOption = FftSizeOption::Fft1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    ir_samples: usize,
    partitions: usize,
    variants: usize,
    /// 1 for mono / generated IRs, 2 for true stereo sample IRs.
    ir_channels: usize,
    /// The longest pre-delay.
    delay: usize,
}
fn character(ir: ImpulseResponse) -> (f32, f32, f32) {
    match ir {
        ImpulseResponse::Plate => (1.5, 3.0, 0.8),
        ImpulseResponse::Room => (0.8, 5.0, 0.5),
        ImpulseResponse::Spring => (1.0, 4.0, 0.95),
        ImpulseResponse::Hall => (2.5, 1.5, 0.3),
    }
}
impl Layout {
    pub(crate) fn max_sample_ir_frames(rate: SampleRate) -> usize {
        let sr = rate
            .as_f32()
            .max(1.0)
            .min(SampleRate::MAX_SUPPORTED.as_f32());
        (MAX_SAMPLE_IR_SECONDS * sr).round() as usize
    }

    pub(crate) fn new(settings: ConvolverSettings, rate: SampleRate) -> Self {
        // Bound sizing arithmetic to the supported sample-rate ceiling so public
        // `timing_of` / `history_bytes` queries cannot overflow on extreme rates.
        let sr = rate
            .as_f32()
            .max(1.0)
            .min(SampleRate::MAX_SUPPORTED.as_f32());
        let delay = (0.2 * sr).ceil() as usize;
        match settings.source {
            ConvolverSource::Generated(ir_type) => {
                let (duration, _, _) = character(ir_type);
                let max_ir_samples = (2.0 * sr).round() as usize;
                let ir_samples =
                    ((duration * settings.decay.as_f32() * sr) as usize).min(max_ir_samples);
                Self {
                    ir_samples,
                    partitions: ir_samples.div_ceil(HALF).max(1),
                    variants: if settings.dynamic.as_f32() > 0.01 {
                        3
                    } else {
                        1
                    },
                    ir_channels: 1,
                    delay,
                }
            }
            ConvolverSource::Sample {
                frames, channels, ..
            } => {
                let max_ir_samples = Self::max_sample_ir_frames(rate);
                let capped = (frames as usize).min(max_ir_samples);
                let trimmed = (capped as f32 * settings.decay.as_f32() + 0.5) as usize;
                let ir_samples = trimmed.max(1).min(capped.max(1));
                Self {
                    ir_samples,
                    partitions: ir_samples.div_ceil(HALF).max(1),
                    variants: 1,
                    ir_channels: if channels == ChannelLayout::Stereo {
                        2
                    } else {
                        1
                    },
                    delay,
                }
            }
        }
    }
    pub(crate) fn bank_samples(self) -> usize {
        self.partitions * PLANE_PAIR * self.variants * self.ir_channels
    }
    pub(crate) fn stream_samples(self) -> usize {
        self.partitions * PLANE_PAIR
            + self.variants * PLANE_PAIR
            + self.delay
            + 1
            + LATENCY_FRAMES
            + 2 * HALF
            + self.variants * HALF
            + 2 * FFT
    }
    pub(crate) fn frames(self) -> usize {
        self.stream_samples()
    }
    fn view(self, history: &mut [f32]) -> Option<Channel<'_>> {
        if history.len() != self.stream_samples() {
            return None;
        }
        let (sum, tail) = history.split_at_mut(self.variants * PLANE_PAIR);
        let (spectra, tail) = tail.split_at_mut(self.partitions * PLANE_PAIR);
        let (delay, tail) = tail.split_at_mut(self.delay + 1);
        let (dry_align, tail) = tail.split_at_mut(LATENCY_FRAMES);
        let (previous, tail) = tail.split_at_mut(HALF);
        let (current, tail) = tail.split_at_mut(HALF);
        let (wet, tail) = tail.split_at_mut(self.variants * HALF);
        let (re, im) = tail.split_at_mut(FFT);
        Some(Channel {
            sum,
            spectra,
            delay,
            dry_align,
            previous,
            current,
            wet,
            re,
            im,
        })
    }
}
pub(crate) struct Channel<'a> {
    sum: &'a mut [f32],
    spectra: &'a mut [f32],
    delay: &'a mut [f32],
    dry_align: &'a mut [f32],
    previous: &'a mut [f32],
    current: &'a mut [f32],
    wet: &'a mut [f32],
    re: &'a mut [f32],
    im: &'a mut [f32],
}
/// Cold preparation only. Builds the immutable partitioned IR spectra into `ir`
/// using temporary FFT scratch. The audio callback never regenerates these spectra.
pub(crate) fn initialize(
    settings: ConvolverSettings,
    rate: SampleRate,
    layout: Layout,
    samples: &[PreparedSample],
    ir: &mut [f32],
) -> bool {
    if ir.len() != layout.bank_samples() {
        return false;
    }
    match settings.source {
        ConvolverSource::Generated(ir_type) => initialize_generated(ir_type, rate, layout, ir),
        ConvolverSource::Sample {
            sample, normalize, ..
        } => {
            let Some(pcm) = samples.get(sample.index()) else {
                return false;
            };
            initialize_sample(pcm, normalize, layout, ir)
        }
    }
}

fn store_partition_spectrum(
    re_buf: &mut [f32; FFT],
    im_buf: &mut [f32; FFT],
    spectrum: &mut [f32; PLANE_PAIR],
) -> bool {
    if !crate::spectral::transform(SIZE, Direction::Forward, re_buf, im_buf) {
        return false;
    }
    let (re, im) = spectrum.split_at_mut(BINS);
    re.copy_from_slice(&re_buf[..BINS]);
    im.copy_from_slice(&im_buf[..BINS]);
    true
}

fn initialize_generated(
    ir_type: ImpulseResponse,
    rate: SampleRate,
    layout: Layout,
    ir: &mut [f32],
) -> bool {
    let mut re_buf = [0.0_f32; FFT];
    let mut im_buf = [0.0_f32; FFT];
    let (_, decay, character) = character(ir_type);
    for (variant, bank) in ir
        .chunks_exact_mut(layout.partitions * PLANE_PAIR)
        .enumerate()
    {
        let mut random = NoiseState::DEFAULT;
        for (partition, spectrum) in bank.as_chunks_mut::<PLANE_PAIR>().0.iter_mut().enumerate() {
            re_buf.fill(0.0);
            im_buf.fill(0.0);
            for j in 0..HALF {
                let index = partition * HALF + j;
                if index >= layout.ir_samples {
                    break;
                }
                let time = index as f32 / rate.as_f32();
                let early = if time < 0.05 {
                    if ((time * rate.as_f32()) as u32).is_multiple_of(3 + (character * 10.0) as u32)
                    {
                        1.5
                    } else {
                        0.3
                    }
                } else {
                    1.0
                };
                let value = random.next_bipolar() * (-decay * time).exp() * early;
                re_buf[j] = match variant {
                    1 => value * (0.7 * (-2.0 * index as f32 / rate.as_f32()).exp()),
                    2 => {
                        let loud = value * 1.3;
                        loud / (1.0 + loud.abs())
                    }
                    _ => value,
                };
            }
            if !store_partition_spectrum(&mut re_buf, &mut im_buf, spectrum) {
                return false;
            }
        }
    }
    true
}

fn trim_fade_window(index: usize, fade_start: usize, fade_len: usize) -> f32 {
    if fade_len > 0 && index >= fade_start {
        let t = (index - fade_start + 1) as f32 / fade_len as f32;
        0.5 * (1.0 + (std::f32::consts::PI * t).cos())
    } else {
        1.0
    }
}

fn initialize_sample(
    pcm: &PreparedSample,
    normalize: bool,
    layout: Layout,
    ir: &mut [f32],
) -> bool {
    let available = pcm.frame_count.as_u32() as usize;
    if available < layout.ir_samples {
        return false;
    }
    let stereo = pcm.channels == ChannelLayout::Stereo;
    let ir_channels = if stereo { 2 } else { 1 };
    if layout.ir_channels != ir_channels || layout.variants != 1 {
        return false;
    }
    // Unit-energy (L2-norm) normalization using the louder channel so a Dirac delta passes at
    // unity gain (0 dB) and asymmetric/hard-panned stereo IRs never get boosted above 0 dB.
    let fade_len = if layout.ir_samples < available {
        64.min(layout.ir_samples)
    } else {
        0
    };
    let fade_start = layout.ir_samples.saturating_sub(fade_len);
    let scale = if normalize {
        let energy = if stereo {
            let (mut el, mut er) = (0.0_f64, 0.0_f64);
            for (index, pair) in pcm
                .frames
                .as_chunks::<2>()
                .0
                .iter()
                .take(layout.ir_samples)
                .enumerate()
            {
                let w = f64::from(trim_fade_window(index, fade_start, fade_len));
                let l = f64::from(pair[0]) * w;
                let r = f64::from(pair[1]) * w;
                el += l * l;
                er += r * r;
            }
            el.max(er)
        } else {
            let mut e = 0.0_f64;
            for (index, &s) in pcm.frames.iter().take(layout.ir_samples).enumerate() {
                let v = f64::from(s) * f64::from(trim_fade_window(index, fade_start, fade_len));
                e += v * v;
            }
            e
        };
        let norm = energy.sqrt();
        if norm > 1e-6 {
            (1.0 / norm) as f32
        } else {
            1.0
        }
    } else {
        1.0
    };

    let mut re_buf = [0.0_f32; FFT];
    let mut im_buf = [0.0_f32; FFT];
    let bank_per_ch = layout.partitions * PLANE_PAIR;
    for ch in 0..ir_channels {
        let bank = &mut ir[ch * bank_per_ch..(ch + 1) * bank_per_ch];
        for (partition, spectrum) in bank.as_chunks_mut::<PLANE_PAIR>().0.iter_mut().enumerate() {
            re_buf.fill(0.0);
            im_buf.fill(0.0);
            for j in 0..HALF {
                let index = partition * HALF + j;
                if index >= layout.ir_samples {
                    break;
                }
                let raw = if stereo {
                    pcm.frames.get(index * 2 + ch).copied().unwrap_or(0.0)
                } else {
                    pcm.frames.get(index).copied().unwrap_or(0.0)
                };
                re_buf[j] = raw * trim_fade_window(index, fade_start, fade_len) * scale;
            }
            if !store_partition_spectrum(&mut re_buf, &mut im_buf, spectrum) {
                return false;
            }
        }
    }
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct State {
    pos: usize,
    slot: usize,
    valid: usize,
    delay_pos: usize,
    delay_valid: usize,
    ahead: crate::dsp::Glide,
    dry_pos: usize,
    dry_valid: usize,
    low: [f32; 2],
    first: usize,
    second: usize,
    blend: f32,
}

impl Channel<'_> {
    fn accumulate(&mut self, layout: Layout, state: &State, ir: &[f32], partition: usize) {
        let prior = (state.slot + layout.partitions - partition) % layout.partitions;
        let (ar, ai) = self.spectra[prior * PLANE_PAIR..(prior + 1) * PLANE_PAIR].split_at(BINS);
        for (variant, sum) in self
            .sum
            .as_chunks_mut::<PLANE_PAIR>()
            .0
            .iter_mut()
            .enumerate()
        {
            let start = (variant * layout.partitions + partition) * PLANE_PAIR;
            let (br, bi) = ir[start..start + PLANE_PAIR].split_at(BINS);
            let (re, im) = sum.split_at_mut(BINS);
            for k in 0..BINS {
                re[k] += ar[k] * br[k] - ai[k] * bi[k];
                im[k] += ar[k] * bi[k] + ai[k] * br[k];
            }
        }
    }

    fn block(&mut self, layout: Layout, state: &State, ir: &[f32]) -> bool {
        if state.valid == 0 {
            self.re[..HALF].fill(0.0);
        } else {
            self.re[..HALF].copy_from_slice(self.previous);
        }
        self.re[HALF..].copy_from_slice(self.current);
        self.im.fill(0.0);
        self.previous.copy_from_slice(self.current);
        if !crate::spectral::transform(SIZE, Direction::Forward, self.re, self.im) {
            return false;
        }
        let start = state.slot * PLANE_PAIR;
        let (r, i) = self.spectra[start..start + PLANE_PAIR].split_at_mut(BINS);
        r.copy_from_slice(&self.re[..BINS]);
        i.copy_from_slice(&self.im[..BINS]);
        self.accumulate(layout, state, ir, 0);
        for (variant, sum) in self.sum.as_chunks::<PLANE_PAIR>().0.iter().enumerate() {
            let (r, i) = sum.split_at(BINS);
            self.re[..BINS].copy_from_slice(r);
            self.im[..BINS].copy_from_slice(i);
            for k in 1..HALF {
                self.re[FFT - k] = self.re[k];
                self.im[FFT - k] = -self.im[k];
            }
            if !crate::spectral::transform(SIZE, Direction::Inverse, self.re, self.im) {
                return false;
            }
            for j in 0..HALF {
                self.wet[variant * HALF + j] = self.re[HALF + j] / FFT as f32;
            }
        }
        true
    }
}

/// Process a stereo span between any two resets. Validity counters retire old
/// partitions and pre-delay samples on reset without clearing their large banks.
pub(crate) fn process(
    settings: ConvolverSettings,
    rate: SampleRate,
    layout: Layout,
    state: &mut State,
    ir: &[f32],
    history: &mut [f32],
    audio: &mut [f32],
) {
    if ir.len() != layout.bank_samples() || history.len() != layout.frames() * 2 {
        return;
    }
    let (left, right) = history.split_at_mut(layout.stream_samples());
    let (Some(l), Some(r)) = (layout.view(left), layout.view(right)) else {
        return;
    };
    let mut channels = [l, r];
    let dynamic = settings.dynamic.as_f32();
    let brightness_48k = f64::from(settings.brightness.as_f32()).powi(2);
    let brightness = if brightness_48k >= 1.0 {
        1.0
    } else if brightness_48k <= 0.0 {
        0.0
    } else {
        let scale = 48_000.0 / f64::from(rate.as_f32()).max(1.0);
        if brightness_48k < 1e-10 {
            (brightness_48k * scale) as f32
        } else {
            (1.0 - (1.0 - brightness_48k).powf(scale)) as f32
        }
    };
    let frames = audio.len() / 2;
    let ahead = (settings.pre_delay.as_f32() * 0.001 * rate.as_f32()).floor();
    let mut ahead = state.ahead.to(ahead.min(layout.delay as f32), frames);
    for frame in audio.as_chunks_mut::<2>().0 {
        let ahead = ahead.next();
        // Older spectra are already available. Spread their products across this
        // block so only the newest partition needs to run at the FFT boundary.
        let start = 1 + state.pos * (layout.partitions - 1) / HALF;
        let end = (1 + (state.pos + 1) * (layout.partitions - 1) / HALF).min(state.valid + 1);
        let mut aligned_dry = [0.0_f32; 2];
        let bank_per_ch = layout.partitions * PLANE_PAIR * layout.variants;
        for side in 0..2 {
            let side_ir = if layout.ir_channels == 2 {
                &ir[side * bank_per_ch..(side + 1) * bank_per_ch]
            } else {
                &ir[..bank_per_ch]
            };
            let ch = &mut channels[side];
            if state.pos == 0 {
                ch.sum.fill(0.0);
            }
            for p in start..end {
                ch.accumulate(layout, state, side_ir, p);
            }

            let dry_in = crate::spectral::spectral_input(frame[side]);
            aligned_dry[side] = if state.dry_valid >= LATENCY_FRAMES {
                ch.dry_align[state.dry_pos]
            } else {
                0.0
            };
            ch.dry_align[state.dry_pos] = dry_in;
            ch.delay[state.delay_pos] = dry_in;
            ch.current[state.pos] = if state.delay_valid as f32 >= ahead {
                crate::dsp::relative_tap(ch.delay, state.delay_pos, ahead)
            } else {
                0.0
            };
        }
        state.dry_pos = (state.dry_pos + 1) % LATENCY_FRAMES;
        state.dry_valid = (state.dry_valid + 1).min(LATENCY_FRAMES);
        state.delay_valid = (state.delay_valid + 1).min(layout.delay);
        state.delay_pos = (state.delay_pos + 1) % (layout.delay + 1);
        state.pos += 1;
        if state.pos == HALF {
            state.pos = 0;
            if layout.variants == 3 {
                let mut sum = 0.0;
                for ch in &channels {
                    for s in &*ch.current {
                        sum += s * s;
                    }
                }
                let rms = (sum / (2 * HALF) as f32).sqrt().clamp(0.0, 1.0);
                (state.first, state.second, state.blend) = if rms <= 0.33 {
                    (1, 0, rms / 0.33)
                } else if rms <= 0.66 {
                    (0, 2, (rms - 0.33) / (0.66 - 0.33))
                } else {
                    (2, 2, 0.0)
                };
            }
            for (side, ch) in channels.iter_mut().enumerate() {
                let side_ir = if layout.ir_channels == 2 {
                    &ir[side * bank_per_ch..(side + 1) * bank_per_ch]
                } else {
                    &ir[..bank_per_ch]
                };
                if !ch.block(layout, state, side_ir) {
                    return;
                }
            }
            state.slot = (state.slot + 1) % layout.partitions;
            state.valid = (state.valid + 1).min(layout.partitions);
        }
        for side in 0..2 {
            let ch = &channels[side];
            let wet = if state.valid == 0 {
                0.0
            } else if layout.variants == 3 {
                let lo = ch.wet[state.first * HALF + state.pos];
                let hi = ch.wet[state.second * HALF + state.pos];
                ch.wet[state.pos] * (1.0 - dynamic)
                    + (lo * (1.0 - state.blend) + hi * state.blend) * dynamic
            } else {
                ch.wet[state.pos]
            };
            state.low[side] += brightness * (wet - state.low[side]);
            let mix = settings.mix.as_f32();
            frame[side] = aligned_dry[side] * (1.0 - mix) + state.low[side] * mix;
        }
    }
}

#[cfg(test)]
mod tests;

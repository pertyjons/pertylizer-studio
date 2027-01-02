//! Cold-path band-limited mip-level wavetable preparation for built-in banks
//! and custom PCM wavetable assets.

use super::{LENGTH, MIPS, WAVES, WavetableSelect, table_samples};
use crate::quantities::ChannelLayout;
use crate::sample::PreparedSample;
use crate::spectral::{Direction, transform_pow2};

/// Build `MIPS` octave band-limited mip levels for `waves` single-cycle frames of length `frame_size`.
fn build_mips(waves: usize, frame_size: usize, raw: &[f32], out: &mut [f32]) -> bool {
    if raw.len() != waves * frame_size || out.len() != table_samples(waves, frame_size) {
        return false;
    }
    let half = frame_size / 2;
    let inv_n = 1.0 / frame_size as f32;
    let mut spec_re = vec![0.0_f32; frame_size];
    let mut spec_im = vec![0.0_f32; frame_size];
    let mut work_re = vec![0.0_f32; frame_size];
    let mut work_im = vec![0.0_f32; frame_size];

    for wave in 0..waves {
        let src = &raw[wave * frame_size..(wave + 1) * frame_size];
        spec_re.copy_from_slice(src);
        spec_im.fill(0.0);
        if !transform_pow2(frame_size, Direction::Forward, &mut spec_re, &mut spec_im) {
            return false;
        }
        for mip in 0..MIPS {
            let max_harmonic = (half >> mip).max(1);
            work_re.fill(0.0);
            work_im.fill(0.0);
            // Keep DC (bin 0) and harmonics 1..=max_harmonic with Hermitian symmetry.
            work_re[0] = spec_re[0];
            work_im[0] = spec_im[0];
            for k in 1..=max_harmonic {
                work_re[k] = spec_re[k];
                work_im[k] = spec_im[k];
                if k < half {
                    work_re[frame_size - k] = spec_re[frame_size - k];
                    work_im[frame_size - k] = spec_im[frame_size - k];
                }
            }
            if !transform_pow2(frame_size, Direction::Inverse, &mut work_re, &mut work_im) {
                return false;
            }
            let dst_offset = (mip * waves + wave) * frame_size;
            let dst = &mut out[dst_offset..dst_offset + frame_size];
            for (d, &r) in dst.iter_mut().zip(&work_re) {
                *d = r * inv_n;
            }
        }
    }
    true
}

/// Prepare a built-in 5-wave bank with `MIPS` band-limited mip levels.
pub(crate) fn prepare_bank(bank: WavetableSelect, out: &mut [f32]) -> bool {
    if out.len() != table_samples(WAVES, LENGTH) {
        return false;
    }
    let mut raw = vec![0.0_f32; WAVES * LENGTH];
    for (wave, table) in raw.as_chunks_mut::<LENGTH>().0.iter_mut().enumerate() {
        let position = wave as f32 / (WAVES - 1) as f32;
        for (index, sample) in table.iter_mut().enumerate() {
            let phase = index as f32 / LENGTH as f32;
            let angle = std::f32::consts::TAU * phase;
            let sine = angle.sin();
            *sample = match bank {
                WavetableSelect::Basic => match wave {
                    0 => sine,
                    1 => 1.0 - 4.0 * (phase - 0.5).abs(),
                    2 => 2.0 * phase - 1.0,
                    3 => {
                        if phase < 0.5 {
                            2.0 * phase
                        } else {
                            -1.0
                        }
                    }
                    _ => {
                        if phase < 0.5 {
                            1.0
                        } else {
                            -1.0
                        }
                    }
                },
                WavetableSelect::Pwm => {
                    if phase < 0.5 - 0.45 * position {
                        1.0
                    } else {
                        -1.0
                    }
                }
                WavetableSelect::Harmonics => {
                    let count = [1, 4, 8, 16, 32][wave];
                    let mut sum = 0.0;
                    for partial in 1..=count {
                        sum += (angle * partial as f32).sin() / partial as f32;
                    }
                    sum
                }
                WavetableSelect::Formant => {
                    let (first, second) =
                        [(4.0, 7.0), (3.0, 10.0), (2.0, 13.0), (3.0, 5.0), (2.0, 4.0)][wave];
                    0.4 * sine + 0.35 * (first * angle).sin() + 0.25 * (second * angle).sin()
                }
                WavetableSelect::Digital => {
                    (angle + (angle * (2.0 + wave as f32)).sin() * (1.0 + position)).sin()
                }
                WavetableSelect::Warm => {
                    (sine + position * (2.0 * angle).sin() * 0.35 + (3.0 * angle).sin() * 0.15)
                        .tanh()
                }
            };
        }
        let peak = table.iter().copied().map(f32::abs).fold(1.0_f32, f32::max);
        for sample in table {
            *sample /= peak;
        }
    }
    build_mips(WAVES, LENGTH, &raw, out)
}

/// Prepare a custom PCM wavetable asset sliced into `waves` frames of `frame_size` samples.
pub(crate) fn prepare_sample(
    sample: &PreparedSample,
    waves: usize,
    frame_size: usize,
    out: &mut [f32],
) -> bool {
    let needed = waves.saturating_mul(frame_size);
    if needed == 0
        || (sample.frame_count.as_u32() as usize) < needed
        || out.len() != table_samples(waves, frame_size)
    {
        return false;
    }
    let mut raw = vec![0.0_f32; needed];
    match sample.channels {
        ChannelLayout::Mono => {
            raw.copy_from_slice(&sample.frames[..needed]);
        }
        ChannelLayout::Stereo => {
            for (dst, pair) in raw.iter_mut().zip(sample.frames.as_chunks::<2>().0) {
                *dst = (pair[0] + pair[1]) * 0.5;
            }
        }
    }
    let peak = raw.iter().copied().map(f32::abs).fold(1.0_f32, f32::max);
    if peak > 1.0 {
        for v in &mut raw {
            *v /= peak;
        }
    }
    build_mips(waves, frame_size, &raw, out)
}

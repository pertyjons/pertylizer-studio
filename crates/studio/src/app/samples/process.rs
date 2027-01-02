//! Offline PCM edits and gain calculation for a source region.
pub(super) mod beat_grid;
pub(super) mod transient;
use super::{CanonicalAsset, Error, SampleFrame, SampleRegion, ZoneGain, audio};
use perty_project::assets::PcmShape;

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Crop,
    Normalize,
    Trim,
    Reverse,
    FadeIn,
    FadeOut,
    Invert,
    Mono,
    RemoveDc,
    DeClick,
    Left,
    Right,
}

impl Edit {
    pub(super) fn render(
        self,
        pcm: &CanonicalAsset,
        region: SampleRegion,
    ) -> Result<CanonicalAsset, Error> {
        let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
        let mut channels = usize::try_from(shape.channels().as_u32())?;
        let mut input = words(pcm, region)?;
        if matches!(self, Self::Trim) {
            // -60 dBFS. Retain the entire frame if any channel crosses the threshold.
            let audible =
                |frame: &[[u8; 4]]| frame.iter().any(|v| f32::from_le_bytes(*v).abs() >= 0.001);
            let frames = input.chunks_exact(channels);
            let first = frames
                .clone()
                .position(audible)
                .ok_or("No sound at or above −60 dBFS")?;
            let last = frames
                .clone()
                .rposition(audible)
                .ok_or("Missing end frame")?;
            input = &input[first * channels..(last + 1) * channels];
        }
        let count = input.len() / channels;
        let mut values = Vec::with_capacity(input.len());
        let decode = |word: &[u8; 4]| f32::from_le_bytes(*word);
        match self {
            Self::Reverse => {
                for frame in input.chunks_exact(channels).rev() {
                    values.extend(frame.iter().map(decode));
                }
            }
            Self::Normalize => {
                let gain = normalization(input)?;
                values.extend(input.iter().map(|word| decode(word) * gain.as_f32()));
            }
            Self::FadeIn | Self::FadeOut => {
                if count < 2 {
                    return Err("A fade needs at least two frames".into());
                }
                for (i, frame) in input.chunks_exact(channels).enumerate() {
                    let step = if matches!(self, Self::FadeIn) {
                        i
                    } else {
                        count - 1 - i
                    };
                    let gain = step as f32 / (count - 1) as f32;
                    values.extend(frame.iter().map(|word| decode(word) * gain));
                }
            }
            Self::RemoveDc => {
                let mut means = vec![0_f64; channels];
                for frame in input.chunks_exact(channels) {
                    for (sum, word) in means.iter_mut().zip(frame) {
                        *sum += f64::from(decode(word));
                    }
                }
                for mean in &mut means {
                    *mean /= count as f64;
                }
                for frame in input.chunks_exact(channels) {
                    values.extend(
                        frame
                            .iter()
                            .zip(&means)
                            .map(|(v, m)| (f64::from(decode(v)) - m) as f32),
                    );
                }
            }
            Self::DeClick => {
                if count < 3 {
                    return Err("De-click needs at least three frames".into());
                }
                // Two milliseconds per edge, retaining at least one full-level frame.
                let ramp = usize::try_from(shape.rate().as_device_rate().as_u32().div_ceil(500))?
                    .min((count - 1) / 2);
                for (i, frame) in input.chunks_exact(channels).enumerate() {
                    let gain = i.min(count - 1 - i).min(ramp) as f32 / ramp as f32;
                    values.extend(frame.iter().map(|word| decode(word) * gain));
                }
            }
            Self::Left | Self::Right => {
                if channels != 2 {
                    return Err("Extract left or right requires a stereo sample".into());
                }
                let index = usize::from(matches!(self, Self::Right));
                values.extend(
                    input
                        .chunks_exact(channels)
                        .map(|frame| decode(&frame[index])),
                );
                channels = 1;
            }
            Self::Mono => {
                let divisor = f64::from(shape.channels().as_u32());
                for frame in input.chunks_exact(channels) {
                    values.push(
                        (frame
                            .iter()
                            .map(|word| f64::from(decode(word)))
                            .sum::<f64>()
                            / divisor) as f32,
                    );
                }
                channels = 1;
            }
            Self::Invert => values.extend(input.iter().map(|word| -decode(word))),
            Self::Crop | Self::Trim => values.extend(input.iter().map(decode)),
        }
        let output = PcmShape::new(
            shape.rate(),
            u32::try_from(channels)?.try_into()?,
            u64::try_from(count)?.try_into()?,
        );
        Ok(CanonicalAsset::from_pcm(output, &values)?)
    }
}

pub(super) fn words(pcm: &CanonicalAsset, region: SampleRegion) -> Result<&[[u8; 4]], Error> {
    let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
    region.validate_source(shape.frames())?;
    let channels = usize::try_from(shape.channels().as_u32())?;
    let offset = |frame: SampleFrame| usize::try_from(frame.as_u64()).ok()?.checked_mul(channels);
    audio::words(pcm)
        .and_then(|words| words.get(offset(region.start())?..offset(region.end())?))
        .ok_or_else(|| "Missing sample region".into())
}

fn normalization(input: &[[u8; 4]]) -> Result<perty_core::units::Gain, Error> {
    let peak = input
        .iter()
        .map(|word| f32::from_le_bytes(*word).abs())
        .fold(0., f32::max);
    if peak == 0. {
        return Err("Cannot normalize silence".into());
    }
    Ok(perty_core::units::Gain::new(10_f32.powf(-1. / 20.) / peak)?)
}

pub(super) fn auto_gain(pcm: &CanonicalAsset, region: SampleRegion) -> Result<ZoneGain, Error> {
    Ok(ZoneGain::try_from(normalization(words(pcm, region)?)?)?)
}

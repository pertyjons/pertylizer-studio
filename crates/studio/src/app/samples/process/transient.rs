//! Detect attacks in the selected region without changing the PCM.
use super::{CanonicalAsset, Error, SampleFrame, SampleRegion, words};

pub(in crate::app::samples) fn slices(
    pcm: &CanonicalAsset,
    region: SampleRegion,
) -> Result<Vec<SampleRegion>, Error> {
    let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
    let rate = shape.rate().as_device_rate().as_u32();
    let channels = usize::try_from(shape.channels().as_u32())?;
    let frames = words(pcm, region)?.chunks_exact(channels);
    // Compare each peak with a decaying envelope. Use the strongest channel
    // so opposite stereo phases cannot hide an attack.
    let peak = |frame: &[[u8; 4]]| {
        frame
            .iter()
            .map(|w| f32::from_le_bytes(*w).abs())
            .fold(0., f32::max)
    };
    let floor = frames.clone().map(peak).fold(0., f32::max) * 0.05;
    let decay = (-1. / (0.020 * f64::from(rate))).exp();
    let hold = usize::try_from((u64::from(rate) * 35).div_ceil(1000))?;
    // Look back 3 ms so a rising low-frequency attack does not mask itself.
    let delay = usize::try_from((u64::from(rate) * 3).div_ceil(1000))?;
    let history = std::iter::repeat_n(0., delay).chain(frames.clone().map(peak));
    let mut envelope = 0_f64;
    let mut start = region.start();
    let mut next = None;
    let mut slices = Vec::new();
    for (i, (frame, previous)) in frames.zip(history).enumerate() {
        envelope = (envelope * decay).max(f64::from(previous));
        let level = peak(frame);
        if level > floor && f64::from(level) > envelope * 2. && next.is_none_or(|n| i >= n) {
            // Keep any leading silence with the first hit.
            if next.is_some() {
                if slices.len() >= 127 {
                    return Err("More than 128 hits · shorten the zone first".into());
                }
                let boundary = SampleFrame::new(region.start().as_u64() + u64::try_from(i)?);
                slices.push(SampleRegion::new(start, boundary)?);
                start = boundary;
            }
            next = Some(i.saturating_add(hold));
        }
    }
    if slices.is_empty() {
        return Err("No separate attacks detected · try a percussive zone".into());
    }
    slices.push(SampleRegion::new(start, region.end())?);
    Ok(slices)
}

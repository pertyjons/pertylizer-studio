//! Converts sample frames, regions and tunings.
use super::*;

pub(super) fn derived_frame(value: DerivedPcmFrame) -> Result<SampleFrame> {
    Ok(SampleFrame::new(checked(
        u32::try_from(value.as_usize()),
        "derived frame offset",
    )?))
}

pub(super) fn derived_region(value: DerivedPcmRegion) -> Result<PlaybackRegion> {
    checked(
        PlaybackRegion::new(derived_frame(value.start())?, derived_frame(value.end())?),
        "derived playback region",
    )
}

pub(super) fn checked<T, E>(value: std::result::Result<T, E>, what: &'static str) -> Result<T> {
    value.map_err(|_| BridgeError::Unsupported(what))
}

#[cfg(test)]
pub(super) fn frame(value: perty_project::sampling::SampleFrame) -> Result<SampleFrame> {
    Ok(SampleFrame::new(checked(
        u32::try_from(value.as_u64()),
        "source frame offset",
    )?))
}

#[cfg(test)]
pub(super) fn region(value: perty_project::sampling::SampleRegion) -> Result<PlaybackRegion> {
    checked(
        PlaybackRegion::new(frame(value.start())?, frame(value.end())?),
        "playback region",
    )
}

pub fn prepare_tuning(tuning: &TuningDefinition) -> Result<PreparedTuning> {
    let derived = checked(tuning.derive_frequencies(), "authored tuning")?;
    let mut frequencies = [perty_engine::quantities::Hertz::ZERO; 128];
    for (raw, slot) in frequencies.iter_mut().enumerate() {
        let hz = derived
            .frequency_at(
                perty_core::MidiNote::new(u8::try_from(raw).unwrap_or(127))
                    .unwrap_or(perty_core::MidiNote::MAX),
            )
            .as_f32();
        *slot = checked(perty_engine::quantities::Hertz::new(hz), "authored tuning")?;
    }
    let prepared_tuning = checked(
        PreparedTuning::from_frequencies(frequencies),
        "prepared tuning",
    )?;
    Ok(prepared_tuning)
}

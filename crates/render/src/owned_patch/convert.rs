//! Converts authored units into engine units.
use super::*;

pub(super) fn amplitude(value: f32) -> Result<Amplitude> {
    checked(Amplitude::new(value))
}

pub(super) fn unit(value: f32) -> Result<NormalizedValue> {
    checked(NormalizedValue::new(value))
}

pub(super) fn pan(value: f32) -> Result<BipolarValue> {
    checked(BipolarValue::new(value))
}

pub(super) fn hz(value: perty_core::Hertz) -> Result<perty_engine::quantities::Hertz> {
    Ok(value)
}

pub(super) fn ms(
    value: perty_core::Milliseconds,
) -> Result<perty_engine::quantities::Milliseconds> {
    Ok(value)
}

pub(super) fn sec(value: perty_core::Seconds) -> Result<perty_engine::quantities::Seconds> {
    Ok(value)
}

pub(super) fn db(value: perty_core::Decibels) -> Result<perty_engine::quantities::Decibels> {
    Ok(value)
}

pub(super) fn ratio(value: perty_core::Ratio) -> Result<perty_engine::quantities::Ratio> {
    Ok(value)
}

pub(super) fn semi(value: perty_core::Semitones) -> Result<perty_engine::quantities::Semitones> {
    Ok(value)
}

pub(super) fn cents(value: perty_core::Cents) -> Result<perty_engine::quantities::PitchCents> {
    Ok(value)
}

pub(super) fn gain(value: perty_core::Gain) -> Result<perty_engine::quantities::Gain> {
    Ok(value)
}

pub(super) fn norm(value: perty_core::NormalizedValue) -> Result<NormalizedValue> {
    Ok(value)
}

pub(super) fn bipolar(value: perty_core::BipolarValue) -> Result<BipolarValue> {
    Ok(value)
}

pub(super) fn midi_note(value: u8) -> Result<perty_engine::quantities::MidiNote> {
    checked(perty_engine::quantities::MidiNote::new(value))
}

pub(super) fn namespace(snapshot: &ProjectSnapshot) -> CoreNamespace {
    CoreNamespace::from_bytes(*snapshot.document().data().allocation.namespace().as_bytes())
}

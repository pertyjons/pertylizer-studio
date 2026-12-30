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

pub(super) fn midi_note(value: u8) -> Result<perty_engine::quantities::MidiNote> {
    checked(perty_engine::quantities::MidiNote::new(value))
}

pub(super) fn namespace(snapshot: &ProjectSnapshot) -> ProjectNamespace {
    snapshot.document().data().allocation.namespace()
}

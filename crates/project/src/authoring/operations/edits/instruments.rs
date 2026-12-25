//! Instrument identity, playing settings and owned patch credit.
use super::{routing::instrument_mut, routing::require_instrument, *};
use crate::tuning::TuningSelection;

pub(super) fn apply(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: InstrumentEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    match edit {
        InstrumentEdit::SetProperty {
            instrument,
            property,
        } => {
            require_instrument(base.data(), instrument)?;
            if let InstrumentProperty::Tuning(TuningSelection::Definition { tuning }) = &property
                && !base.data().tunings.iter().any(|t| t.id() == *tuning)
            {
                return Err(EditError::Missing(EntityIdentity::of(*tuning)));
            }
            let target = instrument_mut(candidate, instrument)?;
            let performance = &mut target.performance;
            match property {
                InstrumentProperty::Name(v) => target.name = v,
                InstrumentProperty::Description(v) => target.description = v,
                InstrumentProperty::Category(v) => target.category = v,
                InstrumentProperty::Color(v) => target.color = v,
                InstrumentProperty::MidiChannel(v) => performance.midi_channel = v,
                InstrumentProperty::KeyRange(v) => performance.key_range = v,
                InstrumentProperty::Transpose(v) => performance.transpose = v,
                InstrumentProperty::MaxVoices(v) => performance.max_voices = v,
                InstrumentProperty::AllocationMode(v) => performance.allocation_mode = v,
                InstrumentProperty::StealingStrategy(v) => performance.stealing_strategy = v,
                InstrumentProperty::Oversampling(v) => performance.oversampling = v,
                InstrumentProperty::UnisonDetune(v) => performance.unison_detune = v,
                InstrumentProperty::UnisonSpread(v) => performance.unison_spread = v,
                InstrumentProperty::VelocityAmpSensitivity(v) => {
                    performance.velocity_amp_sensitivity = v;
                }
                InstrumentProperty::VelocityFilterSensitivity(v) => {
                    performance.velocity_filter_sensitivity = v;
                }
                InstrumentProperty::Tuning(v) => performance.tuning = v,
                InstrumentProperty::PreviewOctave(v) => performance.preview_octave = v,
                InstrumentProperty::GlideOverride(v) => performance.glide_override = v,
            }
            touched.insert(EditedEntity::Instrument(instrument));
        }
        InstrumentEdit::SetPatchMetadata {
            instrument,
            patch,
            metadata,
        } => {
            if require_instrument(base.data(), instrument)?.patch.id != patch {
                return Err(EditError::Missing(EntityIdentity::of(patch)));
            }
            instrument_mut(candidate, instrument)?.patch.metadata = metadata;
            touched.insert(EditedEntity::Patch(patch));
        }
    }
    Ok(())
}

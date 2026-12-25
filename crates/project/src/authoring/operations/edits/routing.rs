use super::*;
use crate::document::{AudioTapOwner, InstrumentInstance, ReturnBus};

pub(super) fn track(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: TrackEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let id = match &edit {
        TrackEdit::SetMetadata { track, .. }
        | TrackEdit::SetMix { track, .. }
        | TrackEdit::BindInstrument { track, .. }
        | TrackEdit::SetSends { track, .. }
        | TrackEdit::SetAutomationTarget { track, .. }
        | TrackEdit::SetAutomationEnabled { track, .. } => *track,
    };
    require_track(base.data(), id)?;
    match &edit {
        TrackEdit::BindInstrument {
            instrument: Some(instrument),
            ..
        } => require_target(base.data(), &TargetOwner::Instance(*instrument))?,
        TrackEdit::SetSends { sends, .. } => {
            for send in sends {
                require_return(base.data(), send.target)?;
            }
        }
        TrackEdit::SetAutomationTarget {
            target: Some(target),
            ..
        } => require_target(base.data(), target)?,
        _ => {}
    }
    let selected = candidate
        .tracks
        .iter_mut()
        .find(|t| t.id() == id)
        .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
    match (selected, edit) {
        (Track::Instrument(t), TrackEdit::SetMetadata { metadata, .. }) => t.metadata = metadata,
        (Track::Automation(t), TrackEdit::SetMetadata { metadata, .. }) => t.metadata = metadata,
        (Track::Instrument(t), TrackEdit::SetMix { mix, .. }) => t.mix = mix,
        (Track::Instrument(t), TrackEdit::BindInstrument { instrument, .. }) => {
            t.instrument = instrument
        }
        (Track::Instrument(t), TrackEdit::SetSends { sends, .. }) => t.sends = sends,
        (Track::Automation(t), TrackEdit::SetAutomationTarget { target, .. }) => t.target = target,
        (Track::Automation(t), TrackEdit::SetAutomationEnabled { enabled, .. }) => {
            t.enabled = enabled
        }
        _ => return Err(EditError::Missing(EntityIdentity::of(id))),
    }
    touched.insert(EditedEntity::Track(id));
    Ok(())
}

pub(super) fn apply(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: RoutingEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    match edit {
        RoutingEdit::SetChannelMix {
            instrument,
            channel,
            mix,
        } => {
            let original = require_instrument(base.data(), instrument)?;
            if original.channel.id != channel {
                return Err(EditError::Missing(EntityIdentity::of(channel)));
            }
            instrument_mut(candidate, instrument)?.channel.mix = mix;
            touched.insert(EditedEntity::Channel(channel));
        }
        RoutingEdit::SetInstanceTrim { instrument, trim } => {
            require_instrument(base.data(), instrument)?;
            instrument_mut(candidate, instrument)?.trim = trim;
            touched.insert(EditedEntity::Instrument(instrument));
        }
        RoutingEdit::SetPatchTrim {
            instrument,
            patch,
            trim,
        } => {
            if require_instrument(base.data(), instrument)?.patch.id != patch {
                return Err(EditError::Missing(EntityIdentity::of(patch)));
            }
            instrument_mut(candidate, instrument)?.patch.output_trim = trim;
            touched.insert(EditedEntity::Patch(patch));
        }
        RoutingEdit::SetSidechain { instrument, tap } => {
            require_instrument(base.data(), instrument)?;
            if let Some(tap) = tap {
                match tap.owner {
                    AudioTapOwner::Channel(id) => {
                        require_target(base.data(), &TargetOwner::Channel(id))?
                    }
                    AudioTapOwner::Bus(id) => require_target(base.data(), &TargetOwner::Bus(id))?,
                }
            }
            instrument_mut(candidate, instrument)?.performance.sidechain = tap;
            touched.insert(EditedEntity::Instrument(instrument));
        }
        RoutingEdit::SetMasterVolume { master, volume } => {
            if base.data().master.id != master || candidate.master.id != master {
                return Err(EditError::Missing(EntityIdentity::of(master)));
            }
            candidate.master.volume = volume;
            touched.insert(EditedEntity::Bus(master));
        }
        RoutingEdit::SetReturnMetadata { bus, metadata } => {
            return_mut(candidate, base, bus)?.metadata = metadata;
            touched.insert(EditedEntity::Bus(bus));
        }
        RoutingEdit::SetReturnMix { bus, mix } => {
            return_mut(candidate, base, bus)?.mix = mix;
            touched.insert(EditedEntity::Bus(bus));
        }
        RoutingEdit::SetReturnSends { bus, sends } => {
            for send in &sends {
                require_return(base.data(), send.target)?;
            }
            return_mut(candidate, base, bus)?.sends = sends;
            touched.insert(EditedEntity::Bus(bus));
        }
    }
    Ok(())
}
pub(super) fn require_instrument(
    data: &ProjectCandidate,
    instrument: InstrumentId,
) -> Result<&InstrumentInstance, EditError> {
    data.instruments
        .iter()
        .find(|i| i.id == instrument)
        .ok_or(EditError::Missing(EntityIdentity::of(instrument)))
}
pub(super) fn instrument_mut(
    data: &mut ProjectCandidate,
    instrument: InstrumentId,
) -> Result<&mut InstrumentInstance, EditError> {
    data.instruments
        .iter_mut()
        .find(|i| i.id == instrument)
        .ok_or(EditError::Missing(EntityIdentity::of(instrument)))
}
fn return_mut<'a>(
    candidate: &'a mut ProjectCandidate,
    base: &ProjectDocument,
    bus: BusId,
) -> Result<&'a mut ReturnBus, EditError> {
    require_return(base.data(), bus)?;
    candidate
        .returns
        .iter_mut()
        .find(|b| b.id == bus)
        .ok_or(EditError::Missing(EntityIdentity::of(bus)))
}
pub(super) fn require_return(data: &ProjectCandidate, bus: BusId) -> Result<(), EditError> {
    if !data.returns.iter().any(|b| b.id == bus) {
        return Err(EditError::Missing(EntityIdentity::of(bus)));
    }
    Ok(())
}
pub(super) fn require_target(
    data: &ProjectCandidate,
    target: &TargetOwner,
) -> Result<(), EditError> {
    let (present, id) = match target {
        TargetOwner::Track(id) => (
            data.tracks.iter().any(|t| t.id() == *id),
            EntityIdentity::of(*id),
        ),
        TargetOwner::Channel(id) => (
            data.instruments.iter().any(|i| i.channel.id == *id),
            EntityIdentity::of(*id),
        ),
        TargetOwner::Instance(id) => (
            data.instruments.iter().any(|i| i.id == *id),
            EntityIdentity::of(*id),
        ),
        TargetOwner::Patch(id) => (
            data.instruments.iter().any(|i| i.patch.id == *id),
            EntityIdentity::of(*id),
        ),
        TargetOwner::Bus(id) => (
            data.master.id == *id || data.returns.iter().any(|b| b.id == *id),
            EntityIdentity::of(*id),
        ),
        TargetOwner::Node(id) => (
            data.dsp_nodes().any(|n| n.id == *id),
            EntityIdentity::of(*id),
        ),
    };
    if !present {
        return Err(EditError::Missing(id));
    }
    Ok(())
}

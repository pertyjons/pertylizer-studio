//! What a track and a return have in common: a name, a mix and sends to returns.
use crate::{app::objects::Object, document::Error};
use perty_project::{
    authoring::{
        operations::{ProjectOperation as Op, RoutingEdit, TrackEdit},
        revision::ProjectSnapshot,
    },
    document::{
        InstrumentTrack, ProjectCandidate, ReturnBus, ReturnSend, Track, TrackMetadata,
        TrackPerformanceMix, TrackSendBinding,
    },
    identity::{BusId, TrackId},
};
use perty_render::owned_patch::MixChannel;
use std::collections::BTreeSet;

/// A strip that can be selected. The master is not one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum StripId {
    Track(TrackId),
    Return(BusId),
}

pub(super) fn tracks(s: &ProjectSnapshot) -> impl Iterator<Item = &InstrumentTrack> {
    s.document().data().tracks.iter().filter_map(|t| match t {
        Track::Instrument(i) => Some(i),
        Track::Automation(_) => None,
    })
}

pub(super) fn track(s: &ProjectSnapshot, id: TrackId) -> Result<&InstrumentTrack, Error> {
    tracks(s)
        .find(|t| t.id == id)
        .ok_or_else(|| "Track removed".into())
}

pub(in crate::app) fn bus(data: &ProjectCandidate, id: BusId) -> Result<&ReturnBus, Error> {
    (data.returns.iter())
        .find(|bus| bus.id == id)
        .ok_or_else(|| "Return removed".into())
}

/// The strips in the order the Mixer shows them.
pub(super) fn all(s: &ProjectSnapshot) -> impl Iterator<Item = StripId> {
    let returns = &s.document().data().returns;
    (tracks(s).map(|t| StripId::Track(t.id))).chain(returns.iter().map(|b| StripId::Return(b.id)))
}

impl StripId {
    pub fn of(object: Object) -> Option<Self> {
        match object {
            Object::Track(id) => Some(Self::Track(id)),
            Object::Return(id) => Some(Self::Return(id)),
            _ => None,
        }
    }
    pub fn object(self) -> Object {
        match self {
            Self::Track(id) => Object::Track(id),
            Self::Return(id) => Object::Return(id),
        }
    }
    /// Unique among both kinds, because a project numbers all its entities together.
    pub fn number(self) -> u64 {
        match self {
            Self::Track(id) => id.as_u64(),
            Self::Return(id) => id.as_u64(),
        }
    }
    pub fn channel(self) -> MixChannel {
        match self {
            Self::Track(id) => MixChannel::Track(id),
            Self::Return(id) => MixChannel::Return(id),
        }
    }
    pub fn noun(self) -> &'static str {
        match self {
            Self::Track(_) => "track",
            Self::Return(_) => "return",
        }
    }
    /// The key of the strip in the Mixer.
    pub fn key(self) -> String {
        format!("{}-{}", self.noun(), self.number())
    }

    pub fn metadata(self, s: &ProjectSnapshot) -> Result<&TrackMetadata, Error> {
        Ok(match self {
            Self::Track(id) => &track(s, id)?.metadata,
            Self::Return(id) => &bus(s.document().data(), id)?.metadata,
        })
    }
    pub fn set_metadata(self, metadata: TrackMetadata) -> Op {
        match self {
            Self::Track(track) => Op::Track(TrackEdit::SetMetadata { track, metadata }),
            Self::Return(bus) => Op::Routing(RoutingEdit::SetReturnMetadata { bus, metadata }),
        }
    }

    pub fn mix(self, s: &ProjectSnapshot) -> Result<&TrackPerformanceMix, Error> {
        Ok(match self {
            Self::Track(id) => &track(s, id)?.mix,
            Self::Return(id) => &bus(s.document().data(), id)?.mix,
        })
    }
    pub fn set_mix(self, mix: TrackPerformanceMix) -> Op {
        match self {
            Self::Track(track) => Op::Track(TrackEdit::SetMix { track, mix }),
            Self::Return(bus) => Op::Routing(RoutingEdit::SetReturnMix { bus, mix }),
        }
    }

    pub(in crate::app) fn shared_warning(
        self,
        s: &ProjectSnapshot,
    ) -> Result<Option<String>, Error> {
        let Self::Track(id) = self else {
            return Ok(None);
        };
        let Some(instrument) = track(s, id)?.instrument else {
            return Ok(None);
        };
        let members: Vec<_> = tracks(s)
            .filter(|t| t.instrument == Some(instrument))
            .map(|t| format!("{} (#{})", t.metadata.name, t.id.as_u64()))
            .collect();
        Ok((members.len() > 1).then(|| {
            format!(
                "Send level is shared by {}. Individual changes are unavailable.",
                members.join(", ")
            )
        }))
    }

    /// The sends in one form. A return always sends after its fader.
    pub fn sends(self, s: &ProjectSnapshot) -> Result<Vec<TrackSendBinding>, Error> {
        Ok(match self {
            Self::Track(id) => track(s, id)?.sends.clone(),
            Self::Return(id) => (bus(s.document().data(), id)?.sends.iter())
                .map(|send| TrackSendBinding {
                    target: send.target,
                    level: send.level,
                    pre_fader: false,
                    enabled: send.enabled,
                })
                .collect(),
        })
    }
    pub fn set_sends(self, sends: Vec<TrackSendBinding>) -> Op {
        match self {
            Self::Track(track) => Op::Track(TrackEdit::SetSends { track, sends }),
            Self::Return(bus) => Op::Routing(RoutingEdit::SetReturnSends {
                bus,
                sends: (sends.into_iter())
                    .map(|send| ReturnSend {
                        target: send.target,
                        level: send.level,
                        enabled: send.enabled,
                    })
                    .collect(),
            }),
        }
    }

    /// The returns this strip can start sending to. A return never gets one that
    /// leads back to itself, because the song could not play then.
    pub fn free_returns(self, s: &ProjectSnapshot) -> Result<Vec<&ReturnBus>, Error> {
        let used: BTreeSet<_> = self.sends(s)?.iter().map(|send| send.target).collect();
        let data = s.document().data();
        Ok((data.returns.iter())
            .filter(|bus| !used.contains(&bus.id))
            .filter(|bus| match self {
                Self::Track(_) => true,
                Self::Return(id) => !leads_to(data, bus.id, id),
            })
            .collect())
    }
}

fn leads_to(data: &ProjectCandidate, from: BusId, to: BusId) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![from];
    while let Some(id) = next.pop() {
        if id == to {
            return true;
        }
        if seen.insert(id)
            && let Ok(bus) = bus(data, id)
        {
            next.extend(bus.sends.iter().map(|send| send.target));
        }
    }
    false
}

/// The tracks that keep `id` from playing. The renderer gives an instrument one
/// mix stage, so every track that plays it needs the same mix and sends.
pub(in crate::app) fn conflicts(
    s: &ProjectSnapshot,
    id: TrackId,
) -> Result<Vec<&InstrumentTrack>, Error> {
    let own = track(s, id)?;
    Ok(tracks(s)
        .filter(|t| own.instrument.is_some() && t.instrument == own.instrument)
        .filter(|t| t.mix != own.mix || t.sends != own.sends)
        .collect())
}

#[cfg(test)]
mod tests;

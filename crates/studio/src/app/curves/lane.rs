//! A lane as the document holds it, and the edits that change it.
use super::*;
use perty_project::{
    authoring::operations::{
        AutomationEdit, AutomationLaneDraft, AutomationLaneOwner, DeleteEntity, TrackTarget,
    },
    automation::{AutomationCurve, AutomationPoint, SongTick, TrackLaneTarget},
    document::Track,
    sampling::UnitValue,
};

/// Whose lanes an editor shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Track(TrackId),
}

/// A point of the curve. The name keeps it apart from a place on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Knot {
    /// From the start of the song.
    pub at: TickSpan,
    pub value: UnitValue,
    /// How the value moves from here to the next point.
    pub curve: AutomationCurve,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Lane {
    pub id: AutomationLaneId,
    pub target: TrackLaneTarget,
    pub points: Vec<Knot>,
}

impl Owner {
    /// Nothing when the owner is gone or cannot hold lanes that Studio edits.
    pub fn lanes(self, data: &ProjectCandidate) -> Option<Vec<Lane>> {
        let Self::Track(id) = self;
        let track = data.tracks.iter().find_map(|track| match track {
            Track::Instrument(track) if track.id == id => Some(track),
            _ => None,
        })?;
        let lanes = track.automation.iter().map(|lane| Lane {
            id: lane.id,
            target: lane.target.clone(),
            points: (lane.points.iter())
                .map(|point| Knot {
                    at: TickSpan::new(point.at.as_u64()),
                    value: point.value,
                    curve: point.curve,
                })
                .collect(),
        });
        Some(lanes.collect())
    }

    fn draft(self, target: TrackLaneTarget, points: &[Knot]) -> AutomationLaneDraft {
        let Self::Track(track) = self;
        AutomationLaneDraft::Track {
            track: TrackTarget::Existing(track),
            target,
            points: points
                .iter()
                .map(|point| AutomationPoint {
                    at: SongTick::new(point.at.as_u64()),
                    value: point.value,
                    curve: point.curve,
                })
                .collect(),
        }
    }

    pub fn create(self, target: TrackLaneTarget) -> Op {
        self.create_with(target, &[])
    }

    pub fn create_with(self, target: TrackLaneTarget, points: &[Knot]) -> Op {
        Op::Automation(AutomationEdit::Create(self.draft(target, points)))
    }

    pub fn update(self, lane: &Lane, points: &[Knot]) -> Op {
        Op::Automation(AutomationEdit::Update {
            lane: lane.id,
            draft: self.draft(lane.target.clone(), points),
        })
    }

    pub fn remove(self, lane: AutomationLaneId) -> Op {
        let Self::Track(track) = self;
        Op::Delete(DeleteEntity::AutomationLane {
            owner: AutomationLaneOwner::Track(track),
            lane,
        })
    }
}

/// The multiple of `snap` nearest to `at`.
pub(super) fn snapped(at: f64, snap: TickSpan) -> TickSpan {
    let step = snap.as_u64().max(1);
    // The editor's sheet ends long before a tick loses precision.
    TickSpan::new((at.max(0.) / step as f64).round() as u64 * step)
}

/// Where the point at `index` can go when it is dragged to `at`. It stays between its
/// neighbours, and keeps its time when no step of `snap` lies there on the way.
pub(super) fn between(
    points: &[Knot],
    index: usize,
    at: TickSpan,
    snap: TickSpan,
    end: TickSpan,
) -> TickSpan {
    let step = snap.as_u64().max(1);
    let low = index
        .checked_sub(1)
        .and_then(|before| points.get(before))
        .map_or(0, |point| point.at.as_u64().saturating_add(1));
    let high = points
        .get(index + 1)
        .map_or(end.as_u64(), |point| point.at.as_u64().saturating_sub(1));
    let wanted = at.as_u64();
    let nearest = if wanted < low {
        low.div_ceil(step).saturating_mul(step)
    } else if wanted > high {
        high / step * step
    } else {
        wanted
    };
    let own = points.get(index).map_or(wanted, |point| point.at.as_u64());
    // A neighbour in the way must not turn the move around.
    let onward = nearest.cmp(&own) == wanted.cmp(&own);
    if onward && (low..=high).contains(&nearest) {
        TickSpan::new(nearest)
    } else {
        TickSpan::new(own)
    }
}

#[cfg(test)]
mod tests;

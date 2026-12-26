//! A lane as the document holds it, and the edits that change it.
use super::*;
use perty_project::{
    authoring::operations::{
        AutomationEdit, AutomationLaneDraft, AutomationLaneOwner, DeleteEntity, TrackTarget,
    },
    automation::{AutomationCurve, AutomationPoint, SongTick, TrackLaneTarget},
    document::Track,
    notes::ClipTick,
    sampling::UnitValue,
    timeline::{ClipPoint, RelativeTarget},
};

/// Whose lanes an editor shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Track(TrackId),
    Pattern(PatternId),
}

/// What a lane changes. A track names it outright. A pattern can be placed on any
/// track, so it names it from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Track(TrackLaneTarget),
    Pattern(RelativeTarget),
}

/// A point of the curve. The name keeps it apart from a place on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Knot {
    /// From the start of the song or the pattern.
    pub at: TickSpan,
    pub value: UnitValue,
    /// How the value moves from here to the next point.
    pub curve: AutomationCurve,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Lane {
    pub id: AutomationLaneId,
    pub target: Target,
    pub points: Vec<Knot>,
}

impl Owner {
    /// Nothing when the owner is gone or cannot hold lanes that Studio edits.
    pub fn lanes(self, data: &ProjectCandidate) -> Option<Vec<Lane>> {
        match self {
            Self::Track(id) => {
                let track = data.tracks.iter().find_map(|track| match track {
                    Track::Instrument(track) if track.id == id => Some(track),
                    _ => None,
                })?;
                let lanes = track.automation.iter().map(|lane| Lane {
                    id: lane.id,
                    target: Target::Track(lane.target.clone()),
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
            Self::Pattern(id) => {
                let pattern = data.patterns.iter().find(|pattern| pattern.id == id)?;
                let lanes = pattern.automation.iter().map(|lane| Lane {
                    id: lane.id,
                    target: Target::Pattern(lane.target.clone()),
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
        }
    }

    fn draft(self, target: Target, points: &[Knot]) -> Result<AutomationLaneDraft, Error> {
        match (self, target) {
            (Self::Track(track), Target::Track(target)) => Ok(AutomationLaneDraft::Track {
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
            }),
            (Self::Pattern(pattern), Target::Pattern(target)) => Ok(AutomationLaneDraft::Pattern {
                pattern,
                target,
                points: points
                    .iter()
                    .map(|point| ClipPoint {
                        at: ClipTick::new(point.at.as_u64()),
                        value: point.value,
                        curve: point.curve,
                    })
                    .collect(),
            }),
            _ => Err("The lane belongs to another editor".into()),
        }
    }

    pub fn create(self, target: Target) -> Result<Op, Error> {
        self.create_with(target, &[])
    }

    pub fn create_with(self, target: Target, points: &[Knot]) -> Result<Op, Error> {
        let draft = self.draft(target, points)?;
        Ok(Op::Automation(AutomationEdit::Create(draft)))
    }

    pub fn update(self, lane: &Lane, points: &[Knot]) -> Result<Op, Error> {
        Ok(Op::Automation(AutomationEdit::Update {
            lane: lane.id,
            draft: self.draft(lane.target.clone(), points)?,
        }))
    }

    pub fn remove(self, lane: AutomationLaneId) -> Op {
        let owner = match self {
            Self::Track(track) => AutomationLaneOwner::Track(track),
            Self::Pattern(pattern) => AutomationLaneOwner::Pattern(pattern),
        };
        Op::Delete(DeleteEntity::AutomationLane { owner, lane })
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
    let wanted = at.as_u64();
    let own = points.get(index).map_or(wanted, |point| point.at.as_u64());
    // A pattern that was shortened keeps its later points. They can move towards the
    // end, and no other point can follow them out.
    let limit = end.as_u64().max(own);
    let high = points.get(index + 1).map_or(limit, |point| {
        point.at.as_u64().saturating_sub(1).min(limit)
    });
    let nearest = if wanted < low {
        low.div_ceil(step).saturating_mul(step)
    } else if wanted > high {
        high / step * step
    } else {
        wanted
    };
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

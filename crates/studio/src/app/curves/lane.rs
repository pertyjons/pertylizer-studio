//! A lane as the document holds it, and the edits that change it.
use super::{targets::Scale, *};
use perty_project::{
    authoring::operations::{
        AutomationEdit, AutomationLaneDraft, AutomationLaneOwner, DeleteEntity, NodeSlotDraft,
        SlotBinding, TrackTarget,
    },
    automation::{AutomationCurve, AutomationPoint, SongTick, TrackLaneTarget},
    document::Track,
    identity::{InstrumentId, NodeId},
    notes::ClipTick,
    parameter_reference::ParameterSelector,
    sampling::UnitValue,
    timeline::{ClipPoint, RelativeTarget},
};

/// Whose lanes an editor shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Project,
    Track(TrackId),
    Pattern(PatternId),
}

/// What a lane changes. A track names it outright. A pattern can be placed on any
/// track, so it names it from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Track(TrackLaneTarget),
    Pattern(RelativeTarget),
    /// A module that the pattern reaches through a slot of its own, once there is one.
    Module(NewSlot),
}

/// A node slot that comes with the lane that needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NewSlot {
    pub name: String,
    pub node: NodeId,
    /// The clips that play it bind the module. Others stay unbound.
    pub instrument: InstrumentId,
    pub parameter: ParameterSelector,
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

fn song_points(points: &[AutomationPoint]) -> Vec<Knot> {
    points
        .iter()
        .map(|point| Knot {
            at: TickSpan::new(point.at.as_u64()),
            value: point.value,
            curve: point.curve,
        })
        .collect()
}

impl Owner {
    /// Nothing when the owner is gone or cannot hold lanes that Studio edits.
    pub fn lanes(self, data: &ProjectCandidate) -> Option<Vec<Lane>> {
        match self {
            Self::Project => Some(
                data.automation
                    .iter()
                    .map(|lane| Lane {
                        id: lane.id,
                        target: Target::Track(TrackLaneTarget::Absolute(lane.target.clone())),
                        points: song_points(&lane.points),
                    })
                    .collect(),
            ),
            Self::Track(id) => {
                let track = data.tracks.iter().find_map(|track| match track {
                    Track::Instrument(track) if track.id == id => Some(track),
                    _ => None,
                })?;
                let lanes = track.automation.iter().map(|lane| Lane {
                    id: lane.id,
                    target: Target::Track(lane.target.clone()),
                    points: song_points(&lane.points),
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
        let absolute = || {
            points
                .iter()
                .map(|point| AutomationPoint {
                    at: SongTick::new(point.at.as_u64()),
                    value: point.value,
                    curve: point.curve,
                })
                .collect()
        };
        match (self, target) {
            (Self::Project, Target::Track(TrackLaneTarget::Absolute(target))) => {
                Ok(AutomationLaneDraft::Project {
                    target,
                    points: absolute(),
                })
            }
            (Self::Track(track), Target::Track(target)) => Ok(AutomationLaneDraft::Track {
                track: TrackTarget::Existing(track),
                target,
                points: absolute(),
            }),
            (Self::Pattern(pattern), Target::Pattern(target)) => Ok(AutomationLaneDraft::Pattern {
                pattern,
                target,
                points: clip_points(points),
            }),
            _ => Err("The lane belongs to another editor".into()),
        }
    }

    pub fn create(self, data: &ProjectCandidate, target: Target) -> Result<Op, Error> {
        self.create_with(data, target, &[])
    }

    pub fn create_with(
        self,
        data: &ProjectCandidate,
        target: Target,
        points: &[Knot],
    ) -> Result<Op, Error> {
        let edit = match (self, target) {
            (Self::Pattern(pattern), Target::Module(slot)) => {
                let bindings = bindings::clips(data, pattern).map(|clip| {
                    let plays = bindings::instrument(data, clip.track)
                        .is_some_and(|instrument| instrument.id == slot.instrument);
                    SlotBinding {
                        placement: clip.id,
                        node: plays.then_some(slot.node),
                    }
                });
                AutomationEdit::CreateSlot(NodeSlotDraft {
                    pattern,
                    bindings: bindings.collect(),
                    name: slot.name,
                    parameter: slot.parameter,
                    points: clip_points(points),
                })
            }
            (_, target) => AutomationEdit::Create(self.draft(target, points)?),
        };
        Ok(Op::Automation(edit))
    }

    pub fn update(self, lane: &Lane, points: &[Knot]) -> Result<Op, Error> {
        Ok(Op::Automation(AutomationEdit::Update {
            lane: lane.id,
            draft: self.draft(lane.target.clone(), points)?,
        }))
    }

    /// Removes a lane, and its node slot if no other lane uses that.
    pub fn remove(self, data: &ProjectCandidate, lane: AutomationLaneId) -> Vec<Op> {
        let owner = match self {
            Self::Project => AutomationLaneOwner::Project,
            Self::Track(track) => AutomationLaneOwner::Track(track),
            Self::Pattern(pattern) => AutomationLaneOwner::Pattern(pattern),
        };
        let mut ops = vec![Op::Delete(DeleteEntity::AutomationLane { owner, lane })];
        if let Self::Pattern(id) = self
            && let Some(source) = data.patterns.iter().find(|entry| entry.id == id)
        {
            let slot = |target: &RelativeTarget| match target {
                RelativeTarget::Node { slot, .. } => Some(*slot),
                _ => None,
            };
            let lanes = &source.automation;
            let own =
                (lanes.iter().find(|entry| entry.id == lane)).and_then(|entry| slot(&entry.target));
            let shared = (lanes.iter()).any(|entry| entry.id != lane && slot(&entry.target) == own);
            if let Some(slot) = own.filter(|_| !shared) {
                let pattern = id;
                ops.push(Op::Automation(AutomationEdit::DeleteSlot { pattern, slot }));
            }
        }
        ops
    }
}

fn clip_points(points: &[Knot]) -> Vec<ClipPoint> {
    let points = points.iter().map(|point| ClipPoint {
        at: ClipTick::new(point.at.as_u64()),
        value: point.value,
        curve: point.curve,
    });
    points.collect()
}

/// How the line goes on from a new point that comes after `before`. It holds on a
/// switch, and where the line held already.
pub(super) fn shape_after(before: &[Knot], stepped: bool) -> AutomationCurve {
    let held = (before.last()).is_some_and(|point| point.curve == AutomationCurve::Step);
    if stepped || held {
        AutomationCurve::Step
    } else {
        AutomationCurve::Linear
    }
}

/// The points that are not in `group`.
pub(super) fn without(points: &[Knot], group: &Group) -> Vec<Knot> {
    let kept = points.iter().enumerate();
    kept.filter(|(index, _)| !group.contains(index))
        .map(|(_, point)| *point)
        .collect()
}

/// The steps that points fall on.
pub(super) struct Snap<'a> {
    pub step: TickSpan,
    /// Steps start over in each of these bars. Without them they go on from the start, as
    /// the rows of a pattern do.
    pub bars: Option<&'a SongBars>,
}

impl Snap<'_> {
    /// The last step that is not after `at`.
    pub fn back(&self, at: u64) -> u64 {
        let start = (self.bars).map_or(0, |bars| bars.at(SongTick::new(at)).start.as_u64());
        let step = self.step.as_u64().max(1);
        start + (at - start) / step * step
    }

    /// The first step after `at`.
    pub fn on(&self, at: u64) -> u64 {
        let end = (self.bars).map_or(u64::MAX, |bars| bars.at(SongTick::new(at)).end.as_u64());
        let next = self.back(at).saturating_add(self.step.as_u64().max(1));
        next.min(end)
    }

    /// The step nearest to `at`.
    pub fn nearest(&self, at: f64) -> TickSpan {
        // The editor's sheet ends long before a tick loses precision.
        let at = at.max(0.);
        let (back, on) = (self.back(at as u64), self.on(at as u64));
        let near = at - (back as f64) < on as f64 - at;
        TickSpan::new(if near { back } else { on })
    }
}

/// How far all of `group` can move together, back and on. Each point stays between the
/// neighbours that do not move.
fn room(points: &[Knot], group: &Group, end: TickSpan) -> (u64, u64) {
    let (mut back, mut on) = (u64::MAX, u64::MAX);
    let time = |index: usize| points.get(index).map(|point| point.at.as_u64());
    for &index in group {
        let Some(own) = time(index) else {
            continue;
        };
        let before = index.checked_sub(1);
        if before.is_none_or(|before| !group.contains(&before)) {
            let low = before.and_then(time).map_or(0, |at| at.saturating_add(1));
            back = back.min(own.saturating_sub(low));
        }
        if !group.contains(&(index + 1)) {
            // A pattern that was shortened keeps its later points. They can move towards
            // the end, and no other point can follow them out.
            let limit = end.as_u64().max(own);
            let high = time(index + 1).map_or(limit, |at| at.saturating_sub(1).min(limit));
            on = on.min(high.saturating_sub(own));
        }
    }
    (back, on)
}

/// Where the point at `index` can go when it is dragged to `at` with the rest of `group`.
/// It keeps its time when no step of `snap` lies on the way.
pub(super) fn between(
    points: &[Knot],
    group: &Group,
    index: usize,
    at: TickSpan,
    snap: &Snap<'_>,
    end: TickSpan,
) -> TickSpan {
    let wanted = at.as_u64();
    let own = points.get(index).map_or(wanted, |point| point.at.as_u64());
    let (back, on) = room(points, group, end);
    let (low, high) = (own.saturating_sub(back), own.saturating_add(on));
    let nearest = if wanted < low {
        low.checked_sub(1).map_or(0, |before| snap.on(before))
    } else if wanted > high {
        snap.back(high)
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

/// A selection keeps its shape when one point reaches a limit.
pub(super) fn level_room(points: &[Knot], group: &Group) -> (f64, f64) {
    let levels = members(points, group).map(|p| f64::from(shape::level(p)));
    let (lowest, highest) = levels.fold((1_f64, 0_f64), |(low, high), level| {
        (low.min(level), high.max(level))
    });
    (-lowest, 1. - highest)
}

/// The points after the one at `index` moves to `at` and `level`, and the rest of `group`
/// as far. They stop together at the highest and the lowest value, so that the curve
/// keeps its shape. Without a level they keep their values.
pub(super) fn shifted(
    points: &[Knot],
    group: &Group,
    index: usize,
    at: TickSpan,
    level: Option<f32>,
    scale: Scale,
) -> Result<Vec<Knot>, Error> {
    let mut points = points.to_vec();
    let held = *points.get(index).ok_or("Select the points again")?;
    // Twice the precision of a value, so that a sum of them is exact.
    let value = |point: &Knot| f64::from(shape::level(point));
    let up = match level {
        Some(level) => {
            let (min, max) = level_room(&points, group);
            let wanted = f64::from(scale.value(level)?.as_normalized().as_f32());
            (wanted - value(&held)).clamp(min, max)
        }
        None => 0.,
    };
    for index in group {
        let Some(point) = points.get_mut(*index) else {
            continue;
        };
        let moved = point.at.as_u64().saturating_add(at.as_u64());
        point.at = TickSpan::new(moved.saturating_sub(held.at.as_u64()));
        if up != 0. {
            point.value = scale.value((value(point) + up) as f32)?;
        }
    }
    Ok(points)
}

#[cfg(test)]
mod tests;

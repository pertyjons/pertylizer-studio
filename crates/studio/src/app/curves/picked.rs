//! The selected points of a lane. Points have no identity of their own, so their times
//! name them.
use super::*;
use std::collections::BTreeSet;

/// Positions in a lane's list of points.
pub(super) type Group = BTreeSet<usize>;

/// The points of `group`, in order of time.
pub(super) fn members<'a>(points: &'a [Knot], group: &'a Group) -> impl Iterator<Item = &'a Knot> {
    group.iter().filter_map(|index| points.get(*index))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub(super) struct Picked(Option<(AutomationLaneId, BTreeSet<TickSpan>)>);

impl Picked {
    pub fn new(lane: AutomationLaneId, times: impl IntoIterator<Item = TickSpan>) -> Self {
        Self(Some((lane, times.into_iter().collect())))
    }

    /// The points of `group`, as `points` has them.
    pub fn group(lane: AutomationLaneId, points: &[Knot], group: &Group) -> Self {
        Self::new(lane, members(points, group).map(|point| point.at))
    }

    /// Where the selected points are in `lane`. Undo can take some of them away, and
    /// then none is selected, so that an edit never reaches a part of them.
    pub fn within(&self, lane: &Lane) -> Group {
        let Some((_, times)) = self.0.as_ref().filter(|(id, _)| *id == lane.id) else {
            return Group::new();
        };
        let found: Option<Group> = (times.iter())
            .map(|at| lane.points.binary_search_by_key(at, |point| point.at).ok())
            .collect();
        found.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;

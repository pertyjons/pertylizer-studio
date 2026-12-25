use super::*;
use crate::quantities::PreparedBytes;

fn budget() -> AllocationBudget {
    AllocationBudget {
        occupied: PreparedBytes::NONE,
        limit: PreparedBytes::measured(1024),
    }
}

#[test]
fn layout_above_signed_address_range_refuses_before_allocation() {
    let count = isize::MAX as usize / size_of::<PlanPosition>() + 1;
    let budget = AllocationBudget {
        occupied: PreparedBytes::NONE,
        limit: PreparedBytes::measured(u64::MAX),
    };
    assert_eq!(
        ProjectionTable::count(
            MusicalTick::ZERO,
            MusicalTick::new(u64::try_from(count - 1).unwrap()),
            ProjectionTickCount::limit(u64::MAX).unwrap(),
        ),
        Err(FrameProjectionError::Storage(
            crate::recording::CaptureError::LayoutOverflow
        ))
    );
    assert_eq!(
        budget.check::<PlanPosition>(count),
        Err(FrameProjectionError::Storage(
            crate::recording::CaptureError::LayoutOverflow
        ))
    );
}

#[test]
fn exhaustive_pass_refuses_interior_inversion_and_conversion_failure() {
    let positions = [0, 10, 20, 19, 40, 50, 60, 70, 80];
    let result = ProjectionTable::enumerate(MusicalTick::ZERO, positions.len(), budget(), |tick| {
        Ok(PlanPosition::new(
            positions[usize::try_from(tick.as_u64()).unwrap()],
        ))
    });
    assert!(
        matches!(result, Err(FrameProjectionError::Decreasing { previous_tick, tick, .. })
        if previous_tick == MusicalTick::new(2) && tick == MusicalTick::new(3))
    );
    let result = ProjectionTable::enumerate(MusicalTick::new(10), 9, budget(), |tick| {
        if tick == MusicalTick::new(13) {
            Err(TempoError::PositionNotExactlyRepresentable { tick })
        } else {
            Ok(PlanPosition::new(tick.as_u64()))
        }
    });
    assert!(
        matches!(result, Err(FrameProjectionError::Conversion { tick, .. })
        if tick == MusicalTick::new(13))
    );
}

#[test]
fn nearest_ties_and_plateaus_choose_earliest_tick_in_interval() {
    let frames = [2, 2, 4, 4, 4, 8, 8];
    let table = ProjectionTable::enumerate(MusicalTick::new(5), frames.len(), budget(), |tick| {
        Ok(PlanPosition::new(
            frames[usize::try_from(tick.as_u64() - 5).unwrap()],
        ))
    })
    .unwrap();
    for frame in 2..=8 {
        let (index, best) = frames
            .iter()
            .enumerate()
            .min_by_key(|(index, at)| (at.abs_diff(frame), *index))
            .unwrap();
        let actual = table.lookup(PlanPosition::new(frame)).unwrap();
        assert_eq!(actual.tick(), MusicalTick::new(5 + index as u64));
        assert_eq!(
            actual.error(),
            PlanPosition::new(*best)
                .difference(PlanPosition::new(frame))
                .unwrap()
        );
    }
    for frame in [1, 9] {
        assert!(matches!(
            table.lookup(PlanPosition::new(frame)),
            Err(FrameProjectionError::OutsideTable { .. })
        ));
    }
}

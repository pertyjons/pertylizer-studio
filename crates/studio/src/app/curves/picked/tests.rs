use super::*;
use perty_project::{
    automation::AutomationCurve,
    sampling::UnitValue,
    timeline::{MixParameter, RelativeTarget},
};

fn lane(id: u64, times: &[u64]) -> Result<Lane, Error> {
    Ok(Lane {
        id: AutomationLaneId::try_from(id)?,
        target: Target::Pattern(RelativeTarget::ThisTrackPerformanceMix(
            MixParameter::Volume,
        )),
        points: (times.iter())
            .map(|at| Knot {
                at: TickSpan::new(*at),
                value: UnitValue::MIN,
                curve: AutomationCurve::Linear,
            })
            .collect(),
    })
}

#[test]
fn a_selection_is_found_whole_or_not_at_all() -> Result<(), Error> {
    let moved = lane(1, &[0, 480, 720])?;
    let picked = Picked::group(moved.id, &moved.points, &Group::from([1, 2]));
    assert_eq!(picked.within(&moved), Group::from([1, 2]));
    // Undo leaves one of the two times.
    assert!(picked.within(&lane(1, &[0, 240, 480])?).is_empty());
    assert!(picked.within(&lane(2, &[0, 480, 720])?).is_empty());
    assert!(Picked::default().within(&moved).is_empty());
    Ok(())
}

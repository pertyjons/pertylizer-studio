use super::*;
use perty_project::{automation::AutomationCurve, sampling::UnitValue};

fn knot(at: u64, curve: AutomationCurve) -> Knot {
    Knot {
        at: TickSpan::new(at),
        value: UnitValue::MAX,
        curve,
    }
}

#[test]
fn points_fit_another_lane_of_their_kind_and_length() {
    let points = [
        knot(0, AutomationCurve::SCurve),
        knot(960, AutomationCurve::Step),
    ];
    let end = |at| Some(TickSpan::new(at));
    let line = Copied::new(&points, false);
    let switch = Copied::new(&points, true);
    // The end itself has a place for a point.
    for end in [None, end(960)] {
        assert_eq!(line.fit(false, end).ok(), Some(&points[..]));
        assert_eq!(switch.fit(true, end).ok(), Some(&points[..]));
        assert_eq!(switch.fit(false, end).ok(), Some(&points[..]));
        assert!(line.fit(true, end).is_err());
    }
    assert!(line.fit(false, end(959)).is_err());
}

#[test]
fn copied_points_keep_their_distances_from_another_start() {
    let points = [
        knot(480, AutomationCurve::SCurve),
        knot(960, AutomationCurve::Step),
    ];
    let copied = Copied::new(&points, false).starting(TickSpan::new(1920));
    assert_eq!(
        copied.fit(false, None).ok(),
        Some(
            &[
                knot(1920, AutomationCurve::SCurve),
                knot(2400, AutomationCurve::Step)
            ][..]
        )
    );
    assert!(copied.fit(false, Some(TickSpan::new(2399))).is_err());
}

use super::*;

fn knots(times: &[u64]) -> Vec<Knot> {
    times
        .iter()
        .map(|at| Knot {
            at: TickSpan::new(*at),
            value: UnitValue::MIN,
            curve: AutomationCurve::Linear,
        })
        .collect()
}

#[test]
fn a_time_snaps_to_the_nearest_step() {
    let step = TickSpan::new(240);
    assert_eq!(snapped(119., step).as_u64(), 0);
    assert_eq!(snapped(121., step).as_u64(), 240);
    assert_eq!(snapped(-50., step).as_u64(), 0);
    assert_eq!(snapped(121.4, TickSpan::new(1)).as_u64(), 121);
}

#[test]
fn a_moved_point_stays_between_its_neighbours() {
    let points = knots(&[0, 480, 960]);
    let step = TickSpan::new(240);
    let end = TickSpan::new(3840);
    let to = |index, at| between(&points, index, TickSpan::new(at), step, end).as_u64();
    assert_eq!(to(1, 720), 720);
    assert_eq!(to(1, 0), 240, "the first free step after the neighbour");
    assert_eq!(to(1, 2400), 720, "the last free step before the neighbour");
    assert_eq!(to(2, 9600), 3840, "no further than the end");
    // No step lies between the neighbours, so the point keeps its own time.
    let points = knots(&[0, 100, 200]);
    assert_eq!(
        between(&points, 1, TickSpan::new(480), step, end).as_u64(),
        100
    );
}

#[test]
fn a_neighbour_in_the_way_does_not_turn_a_move_around() {
    let (step, end) = (TickSpan::new(240), TickSpan::new(3840));
    let to = |points: &[u64], at| between(&knots(points), 1, TickSpan::new(at), step, end).as_u64();
    assert_eq!(to(&[0, 100, 960], 0), 100);
    assert_eq!(to(&[0, 300, 400], 480), 300);
    assert_eq!(to(&[0, 300, 960], 480), 480);
}

use super::*;

#[test]
fn lookahead_checks_both_neighbors_allows_equal_frames_and_preserves_failed_insertions() {
    let mut points = OrderedPoints::default();
    let tick = MusicalTick::new;
    let frame = PlanPosition::new;
    assert!(points.record(tick(0), frame(0)).is_ok());
    assert!(points.record(tick(4), frame(40)).is_ok());
    assert!(points.record(tick(2), frame(50)).is_err());
    assert!(!points.0.contains_key(&tick(2)));
    assert!(points.record(tick(2), frame(20)).is_ok());
    assert!(points.record(tick(1), frame(30)).is_err());
    assert!(points.record(tick(3), frame(10)).is_err());
    assert!(points.record(tick(1), frame(20)).is_ok());
    assert!(points.record(tick(3), frame(20)).is_ok());
}

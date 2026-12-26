use super::*;
use perty_project::sampling::UnitValue;

#[test]
fn a_typed_time_keeps_the_points_in_order() -> Result<(), Error> {
    let points: Vec<_> = [0, 100, 200]
        .map(|at| Knot {
            at: TickSpan::new(at),
            value: UnitValue::MIN,
            curve: AutomationCurve::Linear,
        })
        .into();
    let times = |points: &[Knot]| -> Vec<_> { points.iter().map(|p| p.at.as_u64()).collect() };
    assert_eq!(
        times(&moved(&points, 0, TickSpan::new(150))?),
        [100, 150, 200]
    );
    assert_eq!(
        times(&moved(&points, 1, TickSpan::new(100))?),
        [0, 100, 200]
    );
    assert!(moved(&points, 1, TickSpan::new(200)).is_err());
    assert!(moved(&points, 3, TickSpan::new(300)).is_err());
    Ok(())
}

#[test]
fn a_value_shows_tenths_and_is_edited_exactly() {
    let format = tenths();
    for (value, shown) in [
        (50., "50"),
        (49.96, "50"),
        (12.34, "12.3"),
        (-0.04, "0"),
        (-7.5, "-7.5"),
    ] {
        assert_eq!(format.display_text(value), shown);
    }
}

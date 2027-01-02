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
    let format = value_format(Scale::Pan, (-100., 100.));
    for (value, shown) in [
        (50., "50"),
        (49.96, "50"),
        (12.34, "12.3"),
        (-0.04, "0"),
        (-7.5, "-7.5"),
    ] {
        assert_eq!(format.display_text(value), shown);
    }
    for (range, value, text) in [
        ((0., 100.), f64::from(0.4996_f32) * 100., "49.96"),
        ((0., 100.), f64::from(0.1234_f32) * 100., "12.34"),
        ((-100., 100.), -0., "0"),
    ] {
        assert_eq!(exact(value, range), text);
    }
    // Close to the low end, single precision would give the end itself.
    let pan = (-100., 100.);
    let value = -100. + f64::from(5e-9_f32) * 200.;
    let read: f64 = exact(value, pan).parse().unwrap_or(f64::NAN);
    assert!(through(read, pan) > 0.);
    assert_eq!(through(read, pan), through(value, pan));
}

#[test]
fn module_values_share_the_trackers_precision() {
    let scale = Scale::Script(0., 1., "Hz");
    let field = value_format(scale, (0., 1.));
    for (value, shown) in [(0.123456_f32, "0.1235"), (0.25, "0.25"), (0., "0")] {
        assert_eq!(field.display_text(f64::from(value)), shown);
        assert_eq!(scale.number(value), format!("{shown}Hz"));
    }
}

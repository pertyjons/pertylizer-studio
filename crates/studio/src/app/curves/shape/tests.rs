use super::*;
use perty_project::{notes::TickSpan, sampling::UnitValue};

type Checked = Result<(), Box<dyn std::error::Error>>;

fn knot(at: u64, value: f32, curve: AutomationCurve) -> Result<Knot, Box<dyn std::error::Error>> {
    Ok(Knot {
        at: TickSpan::new(at),
        value: UnitValue::try_from(value)?,
        curve,
    })
}

#[test]
fn a_line_holds_after_its_last_point_and_starts_at_its_first() -> Checked {
    let points = [
        knot(100, 0.2, AutomationCurve::Step)?,
        knot(200, 0.8, AutomationCurve::Linear)?,
        knot(300, 0.4, AutomationCurve::Linear)?,
    ];
    let line = trace(&points, 0., 1000.);
    assert_eq!(line.first(), Some(&(100., 0.2)));
    assert!(line.contains(&(200., 0.2)), "holds up to the next point");
    assert!(line.contains(&(200., 0.8)), "and jumps there");
    assert_eq!(line.last(), Some(&(1000., 0.4)));
    // A window inside one segment shows the part of it that is in view.
    let line = trace(&points, 225., 275.);
    assert_eq!(line.len(), 2);
    assert!((line[0].1 - 0.7).abs() < 1e-6 && (line[1].1 - 0.5).abs() < 1e-6);
    assert!(trace(&[], 0., 1000.).is_empty());
    assert!(trace(&points, 0., 50.).is_empty());
    Ok(())
}

/// The renderer plays a switch as on from the middle of its range.
#[test]
fn a_switch_turns_over_where_the_value_passes_the_middle() -> Checked {
    let points = [
        knot(0, 0., AutomationCurve::Linear)?,
        knot(100, 1., AutomationCurve::Step)?,
        knot(200, 0., AutomationCurve::Step)?,
    ];
    let line = switches(&points, 0., 300.);
    assert!(line.iter().all(|(_, value)| *value == 0. || *value == 1.));
    let turn = line.iter().find(|(_, value)| *value == 1.).ok_or("on")?.0;
    assert!((turn - 50.).abs() < 0.01, "{turn}");
    assert!(line.contains(&(200., 1.)) && line.contains(&(200., 0.)));
    assert_eq!(line.last(), Some(&(300., 0.)));
    assert_eq!(switches(&points, 110., 120.), [(110., 1.), (120., 1.)]);
    Ok(())
}

#[test]
fn a_bend_follows_the_pull_and_straightens_at_zero() -> Checked {
    let low = knot(0, 0., AutomationCurve::Linear)?;
    let high = knot(100, 1., AutomationCurve::Linear)?;
    for (from, to) in [(low, high), (high, low)] {
        for pull in [0.2, -0.2] {
            let curve = bent(&from, &to, pull);
            assert_ne!(curve, AutomationCurve::Linear);
            let bent = Knot { curve, ..from };
            let middle = value(&bent, &to, 0.5) - 0.5;
            assert!(middle * pull > 0., "{middle} follows {pull}");
            assert_eq!(super::bent(&bent, &to, -pull), AutomationCurve::Linear);
        }
    }
    let AutomationCurve::Exponential(most) = bent(&low, &high, -9.) else {
        return Err("bend".into());
    };
    assert_eq!(most.as_i8(), 127);
    let smooth = Knot {
        curve: AutomationCurve::SCurve,
        ..low
    };
    assert_eq!(bent(&smooth, &high, 0.5), AutomationCurve::SCurve);
    Ok(())
}

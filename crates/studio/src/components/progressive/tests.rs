use super::*;

#[test]
fn every_decade_takes_an_equal_share_of_the_turn() -> Result<(), String> {
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
    for (value, position) in [(0.01, 0.0), (0.1, 0.2), (1.0, 0.4), (100.0, 0.8)] {
        assert!((scale.position(value) - position).abs() < 1e-6, "{value}");
        assert!((scale.value(position) - value).abs() <= value * 1e-5);
    }
    assert!((scale.value(1.0) - 1000.0).abs() < 1e-2);
    // The warm part begins at 20 Hz, about two thirds of the turn.
    assert!((scale.warm() - 0.660_206).abs() < 1e-5, "{}", scale.warm());
    // Values off the scale keep a place on its extension, so a drag from
    // them continues without a jump; zero rests at the start.
    assert!(scale.position(5000.0) > 1.0);
    assert!(scale.position(0.001) < 0.0);
    assert_eq!(scale.position(0.0), 0.0);
    assert!((scale.value(scale.position(5000.0)) - 5000.0).abs() < 0.1);
    assert!(LogScale::new(0.0, 1.0, 0.5).is_none());
    assert!(LogScale::new(1.0, 1.0, 1.0).is_none());
    assert!(LogScale::new(1.0, 10.0, 20.0).is_none());
    Ok(())
}

#[test]
fn read_only_parameter_stays_focusable_and_refuses_edits() -> Result<(), Box<dyn std::error::Error>>
{
    use pert_ui::{
        Element, KeyCode, Viewport,
        parameter::{ParameterId, ParameterSpec},
        testing::Driver,
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(120.0, 120.0, 1.0)?)?;
    let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?.read_only();
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "rate")?, spec)?;
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
    let root = ui.mount_tree(Element::new("rate", ProgressiveKnob::new(parameter, scale)))?;
    let mut driver = Driver::new(&mut ui);
    driver.settle()?;
    driver.click(&root)?;
    assert_eq!(driver.runtime().focused(), Some(root.clone()));
    let semantics = driver.semantics(&root)?;
    assert!(semantics.read_only);
    assert!(!semantics.disabled);
    driver.key(KeyCode::ArrowUp)?;
    driver.settle()?;
    assert_eq!(
        driver.semantics(&root)?.value,
        Some(SemanticValue::Number {
            value: 1.0,
            minimum: Some(0.0),
            maximum: Some(super::decimal(f32::MAX)),
        })
    );
    Ok(())
}

/// A tool names a value, and gets that one or none.
#[test]
fn an_exact_number_is_set_or_refused_whole() -> Result<(), Box<dyn std::error::Error>> {
    use pert_ui::{
        PointerButton, SetNumberOutcome, Viewport,
        parameter::{ParameterId, ParameterSpec},
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(120.0, 120.0, 1.0)?)?;
    let spec = ParameterSpec::new("Rate", 0.0, f32::MAX, 1.0)?;
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 1, "rate")?, spec)?;
    let scale = LogScale::new(0.01, 1000.0, 20.0).ok_or("scale")?;
    let knob = ProgressiveKnob::new(parameter.clone(), scale);
    let root = ui.mount_tree(Element::new("rate", knob))?;
    ui.flush(std::time::Duration::ZERO)?;
    let base = || -> Result<f32, RuntimeError> { Ok(parameter.snapshot().get()?.base) };
    // Beyond the scale too, as when it is typed.
    for number in [0.8, 0.0, 5000.0, 5000.0] {
        assert_eq!(ui.set_number(&root, number)?, SetNumberOutcome::Set);
        assert_eq!(super::decimal(base()?), number);
    }
    // The last would round to zero.
    for number in [-1.0, 1e39, -1e-60] {
        assert_eq!(ui.set_number(&root, number)?, SetNumberOutcome::Refused);
        assert_eq!(base()?, 5000.0);
    }
    // A gesture in progress goes on.
    let centre = ui.bounds(&root)?.ok_or("bounds")?.center();
    let press = PointerKind::Press(PointerButton::Primary);
    ui.pointer_input(PointerEvent::new(centre, press))?;
    assert_eq!(ui.set_number(&root, 1.0)?, SetNumberOutcome::Unavailable);
    let release = PointerKind::Release(PointerButton::Primary);
    ui.pointer_input(PointerEvent::new(centre, release))?;
    assert_eq!(ui.set_number(&root, 1.0)?, SetNumberOutcome::Set);
    assert_eq!(base()?, 1.0);
    // A bound is both the number that is stored and the decimal that is shown.
    let spec = ParameterSpec::new("Rate", 0.01, 0.8, 0.5)?;
    let (parameter, _host) = ui.parameter(ParameterId::new(1, 2, "rate")?, spec)?;
    let bounded = ui.mount_tree(Element::new(
        "bounded",
        ProgressiveKnob::new(parameter, scale),
    ))?;
    for number in [f64::from(0.01_f32), 0.8, f64::from(0.8_f32), 0.01] {
        assert_eq!(ui.set_number(&bounded, number)?, SetNumberOutcome::Set);
    }
    for number in [0.0099, 0.8001] {
        assert_eq!(ui.set_number(&bounded, number)?, SetNumberOutcome::Refused);
    }
    Ok(())
}

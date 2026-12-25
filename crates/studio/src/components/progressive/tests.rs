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
            minimum: Some(f64::from(0.01_f32)),
            maximum: Some(1000.0),
        })
    );
    Ok(())
}

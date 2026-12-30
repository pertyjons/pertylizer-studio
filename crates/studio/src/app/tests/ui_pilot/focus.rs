//! Keys from the window leave the focus on a card's dial. The document answers them before
//! the dial updates. A later answer, as for keys from MCP, is tested with the progressive dial.
use super::*;

#[test]
fn a_dial_keeps_focus_across_keys() -> TestResult {
    let mut lab = Lab::new()?;
    let cell = child(&lab.ui, &lab.card()?, "frequency")?;
    let dial = child(&lab.ui, &cell, "knob")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&dial)?;
    driver.settle()?;
    let mut last = lab.field()?["native_value"].as_f64();
    for _ in 0..3 {
        let mut driver = Driver::new(&mut lab.ui);
        driver.key(KeyCode::ArrowUp)?;
        driver.settle()?;
        assert_eq!(lab.ui.focused(), Some(dial.clone()));
        let value = lab.field()?["native_value"].as_f64();
        assert!(value > last, "{last:?} {value:?}");
        last = value;
    }
    Ok(())
}

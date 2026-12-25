use super::*;

#[test]
fn appearance_apply_rolls_back_body_if_monospace_fails() -> Result<(), Box<dyn std::error::Error>> {
    let ui = crate::test_runtime();
    let other = crate::test_runtime();
    let prefs = Preferences::new(&ui, super::super::Console::new(&ui))?;
    let body = Sample {
        choice: Family::Installed("Test body".into()),
        family: prefs.system_mono.clone(),
    };
    let mono = Sample {
        choice: Family::Installed("Foreign family".into()),
        family: other.fonts().default_font(FontRole::Monospace)?,
    };
    assert!(prefs.apply_fonts(&ui.fonts(), body, mono).is_err());
    assert_eq!(ui.fonts().default_font(FontRole::Body)?, prefs.system_body);
    assert_eq!(
        ui.fonts().default_font(FontRole::Monospace)?,
        prefs.system_mono
    );
    assert_eq!(*prefs.selected.borrow(), Selection::default());
    Ok(())
}

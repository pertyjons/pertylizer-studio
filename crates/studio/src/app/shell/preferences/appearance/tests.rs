use super::*;
type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_choice_applies_at_once_and_the_page_follows_changes_made_elsewhere() -> TestResult {
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    let page = Appearance::new(&ui, &prefs)?;
    let base = ui.ui_settings().zoom()?;
    page.theme.set(ThemeMode::Light)?;
    page.apply(&ui, &prefs)?;
    assert_eq!(ui.theme().mode()?, ThemeMode::Light);
    ui.ui_settings().set_zoom(base.increased())?;
    page.follow(&ui, &prefs, Saved::Session)?;
    assert_eq!(page.zoom.get()?, base.increased());
    // The next choice keeps what was changed elsewhere.
    page.density.set(Density::Comfortable)?;
    page.apply(&ui, &prefs)?;
    assert_eq!(ui.ui_settings().zoom()?, base.increased());
    assert_eq!(ui.theme().density()?, Density::Comfortable);
    Ok(())
}

#[test]
fn a_failed_save_keeps_the_choice_and_can_be_retried() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("appearance.json");
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    prefs.restore(&ui, &path)?;
    std::fs::create_dir(&path)?;
    let page = Appearance::new(&ui, &prefs)?;
    page.density.set(Density::Comfortable)?;
    page.apply(&ui, &prefs)?;
    assert!(page.retry.get()?);
    assert!(Appearance::new(&ui, &prefs)?.retry.get()?);
    assert_eq!(ui.theme().density()?, Density::Comfortable);
    std::fs::remove_dir(&path)?;
    page.follow(&ui, &prefs, prefs.write(&ui)?)?;
    assert!(!page.retry.get()?);
    let other = crate::test_runtime();
    Preferences::new(&other, Console::new(&other))?.restore(&other, &path)?;
    assert_eq!(other.theme().density()?, Density::Comfortable);
    Ok(())
}

#[test]
fn a_font_that_fails_restores_the_whole_appearance() -> TestResult {
    let ui = crate::test_runtime();
    let other = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    let page = Appearance::new(&ui, &prefs)?;
    let original = prefs.values(&ui)?;
    page.zoom.set(original.zoom.increased())?;
    page.density.set(Density::Comfortable)?;
    page.mono.set(Sample {
        choice: Family::Installed("Foreign".into()),
        family: other.fonts().default_font(FontRole::Monospace)?,
    })?;
    page.apply(&ui, &prefs)?;
    assert!(prefs.values(&ui)? == original);
    assert!(page.read()? == original);
    assert!(page.message.get()?.starts_with("Could not change"));
    Ok(())
}

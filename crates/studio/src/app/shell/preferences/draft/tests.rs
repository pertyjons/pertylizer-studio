use super::*;
type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn editor_changes_stay_local_until_apply_and_detect_newer_menu_changes() -> TestResult {
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    let draft = Draft::new(&ui, &prefs)?;
    let base = ui.ui_settings().zoom()?;
    draft.zoom.set(base.increased())?;
    assert_eq!(ui.ui_settings().zoom()?, base);
    ui.theme().set_density(Density::Comfortable)?;
    draft.follow(&ui, &prefs, Saved::Session)?;
    assert!(draft.conflict.get()?);
    assert!(!draft.apply(&ui, &prefs)?);
    assert_eq!(ui.theme().density()?, Density::Comfortable);
    draft.reload(prefs.values(&ui)?)?;
    assert_eq!(draft.zoom.get()?, base);
    draft.theme.set(ThemeMode::Light)?;
    assert!(draft.apply(&ui, &prefs)?);
    assert_eq!(ui.theme().mode()?, ThemeMode::Light);
    ui.ui_settings().set_zoom(base.increased())?;
    draft.follow(&ui, &prefs, Saved::Session)?;
    assert_eq!(draft.zoom.get()?, base.increased());
    Ok(())
}

#[test]
fn failed_save_preserves_the_applied_ui_and_retry_writes_current_values() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("appearance.json");
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    prefs.restore(&ui, &path)?;
    std::fs::create_dir(&path)?;
    let draft = Draft::new(&ui, &prefs)?;
    draft.density.set(Density::Comfortable)?;
    assert!(!draft.apply(&ui, &prefs)?);
    assert!(draft.retry.get()?);
    assert_eq!(ui.theme().density()?, Density::Comfortable);
    std::fs::remove_dir(&path)?;
    assert!(draft.apply(&ui, &prefs)?);
    assert!(!path.exists());
    assert!(matches!(prefs.write(&ui)?, Saved::Disk));
    let other = crate::test_runtime();
    Preferences::new(&other, Console::new(&other))?.restore(&other, &path)?;
    assert_eq!(other.theme().density()?, Density::Comfortable);
    Ok(())
}

#[test]
fn retry_and_conflict_are_independent_across_reopen() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("appearance.json");
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    prefs.restore(&ui, &path)?;
    std::fs::create_dir(&path)?;
    let draft = Draft::new(&ui, &prefs)?;
    draft.density.set(Density::Comfortable)?;
    let prior = ui.ui_settings().zoom()?;
    ui.ui_settings().set_zoom(prior.increased())?;
    draft.follow(&ui, &prefs, prefs.write(&ui)?)?;
    assert!(draft.conflict.get()? && draft.retry.get()?);
    assert!(Draft::new(&ui, &prefs)?.retry.get()?);
    std::fs::remove_dir(&path)?;
    draft.follow(&ui, &prefs, prefs.write(&ui)?)?;
    assert!(draft.conflict.get()? && !draft.retry.get()?);
    ui.ui_settings().set_zoom(prior)?;
    draft.follow(&ui, &prefs, prefs.write(&ui)?)?;
    assert!(!draft.conflict.get()?);
    assert_eq!(draft.density.get()?, Density::Comfortable);
    Ok(())
}

#[test]
fn failed_font_application_restores_zoom_and_density() -> TestResult {
    let ui = crate::test_runtime();
    let other = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    let draft = Draft::new(&ui, &prefs)?;
    let original = prefs.values(&ui)?;
    draft.zoom.set(original.zoom.increased())?;
    draft.density.set(Density::Comfortable)?;
    draft.mono.set(Sample {
        choice: Family::Installed("Foreign".into()),
        family: other.fonts().default_font(FontRole::Monospace)?,
    })?;
    assert!(!draft.apply(&ui, &prefs)?);
    assert!(prefs.values(&ui)? == original);
    Ok(())
}

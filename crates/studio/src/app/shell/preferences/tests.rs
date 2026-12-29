use super::*;
type Result = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn appearance_file_restores_settings_and_fonts_in_a_fresh_runtime() -> Result {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("settings/appearance.json");
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    prefs.restore(&ui, &path)?;
    prefs.save(&ui)?;
    assert!(!path.exists());
    ui.theme().set_mode(ThemeMode::Light)?;
    ui.theme().set_density(Density::Comfortable)?;
    ui.ui_settings().set_zoom(UiZoom::new(1.25)?)?;
    prefs.selected.replace(Selection {
        interface: Family::Installed("Noto Sans".into()),
        monospace: Family::Installed("Noto Sans Mono".into()),
    });
    prefs.save(&ui)?;
    let other = crate::test_runtime();
    let next = Preferences::new(&other, Console::new(&other))?;
    next.fixture_fonts();
    next.restore(&other, &path)?;
    assert_eq!(
        Settings::capture(&ui, prefs.selected.borrow().clone())?,
        Settings::capture(&other, next.selected.borrow().clone())?
    );
    assert_ne!(
        other.fonts().default_font(FontRole::Body)?,
        next.system_body
    );
    assert_ne!(
        other.fonts().default_font(FontRole::Monospace)?,
        next.system_mono
    );
    Ok(())
}

#[test]
fn appearance_file_keeps_unavailable_fonts_across_zoom_changes() -> Result {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("appearance.json");
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    prefs.fixture_fonts();
    let choices = Selection {
        interface: Family::Installed("Missing family".into()),
        monospace: Family::Installed("Noto Sans Mono".into()),
    };
    Settings::capture(&ui, choices.clone())?.write(&path)?;
    prefs.restore(&ui, &path)?;
    assert_eq!(ui.fonts().default_font(FontRole::Body)?, prefs.system_body);
    assert_ne!(
        ui.fonts().default_font(FontRole::Monospace)?,
        prefs.system_mono
    );
    ui.ui_settings().set_zoom(UiZoom::new(1.25)?)?;
    prefs.save(&ui)?;
    let saved: Settings = serde_json::from_slice(&std::fs::read(path)?)?;
    assert_eq!(saved, Settings::capture(&ui, choices)?);
    Ok(())
}

#[test]
fn appearance_file_rejects_unknown_missing_and_invalid_values_without_overwriting() -> Result {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("appearance.json");
    let ui = crate::test_runtime();
    let settings = Settings::capture(&ui, Selection::default())?;
    let valid = serde_json::to_value(&settings)?;
    let mut extra = valid.clone();
    extra["fonts"]["extra"] = serde_json::json!(true);
    let mut invalid = vec![extra];
    for field in ["version", "zoom", "dark", "density", "fonts"] {
        let mut missing = valid.clone();
        missing.as_object_mut().ok_or("settings")?.remove(field);
        invalid.push(missing);
    }
    for field in ["interface", "monospace"] {
        let mut missing = valid.clone();
        missing["fonts"]
            .as_object_mut()
            .ok_or("selection")?
            .remove(field);
        invalid.push(missing);
    }
    for (field, value) in [
        ("version", serde_json::json!("2")),
        ("extra", serde_json::json!(true)),
        ("zoom", serde_json::json!(8.0)),
        ("density", serde_json::json!("Tiny")),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        invalid.push(bad);
    }
    for bad in invalid {
        let bytes = serde_json::to_vec(&bad)?;
        std::fs::write(&path, &bytes)?;
        let prefs = Preferences::new(&ui, Console::new(&ui))?;
        assert!(prefs.restore(&ui, &path).is_err());
        prefs.save(&ui)?;
        assert_eq!(std::fs::read(&path)?, bytes);
        assert_eq!(Settings::capture(&ui, Selection::default())?, settings);
    }
    Ok(())
}

#[test]
fn labs_never_read_or_update_user_appearance() -> Result {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("appearance.json");
    let ui = crate::test_runtime();
    let prefs = Preferences::new(&ui, Console::new(&ui))?;
    let bytes = serde_json::to_vec(&Settings::capture(&ui, Selection::default())?)?;
    std::fs::write(&path, &bytes)?;
    let audio = path.with_file_name("audio.json");
    std::fs::write(&audio, b"sentinel")?;
    let recent = path.with_file_name("recent.json");
    let listed = serde_json::to_vec(&serde_json::json!({"version": "1", "projects": [{
        "path": "/songs/B.ptz.zip",
        "used": 1,
        "summary": {"name": "b", "author": "", "description": "", "tracks": 1,
            "patterns": 1, "instruments": 1},
    }]}))?;
    std::fs::write(&recent, &listed)?;
    prefs.load_from(&ui, true, || Some(path.clone()));
    assert!(prefs.recent.projects().get()?.is_empty());
    assert!(prefs.audio.storage.borrow().path.is_none());
    assert_eq!(std::fs::read(audio)?, b"sentinel");
    let summary = crate::app::files::recent::Summary::of(
        (crate::song::Song::connection_lab().map_err(|e| e.to_string())?)
            .core
            .snapshot()
            .document()
            .data(),
    );
    prefs.recent.record("/songs/A.ptz.zip".into(), summary)?;
    assert_eq!(std::fs::read(&recent)?, listed);
    // The same file is read outside a lab.
    let user = Preferences::new(&ui, Console::new(&ui))?;
    user.recent.load(recent)?;
    assert_eq!(user.recent.projects().get()?.len(), 1);
    assert!(prefs.file.borrow().is_none());
    ui.ui_settings().set_zoom(UiZoom::new(1.25)?)?;
    prefs.save(&ui)?;
    assert_eq!(std::fs::read(path)?, bytes);
    Ok(())
}

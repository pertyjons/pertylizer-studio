//! Per-user appearance. Only the native app reads or writes the configuration.
mod appearance;
mod audio;
mod fonts;
mod window;
use crate::app::files::recent::Recent;
use crate::console::{Console, Source};
use pert_ui::{Density, FontFamilyId, FontRole, ThemeMode, UiZoom, prelude::*};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Family {
    #[default]
    System,
    Installed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    interface: Family,
    monospace: Family,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Spacing {
    Compact,
    Standard,
    Comfortable,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "version", deny_unknown_fields)]
enum Settings {
    #[serde(rename = "1")]
    V1 {
        zoom: f64,
        dark: bool,
        density: Spacing,
        fonts: Selection,
    },
}

impl Settings {
    fn capture(ui: &Runtime, fonts: Selection) -> Result<Self, RuntimeError> {
        Ok(Self::V1 {
            zoom: ui.ui_settings().zoom()?.get(),
            dark: ui.theme().mode()? == ThemeMode::Dark,
            density: match ui.theme().density()? {
                Density::Compact => Spacing::Compact,
                Density::Standard => Spacing::Standard,
                Density::Comfortable => Spacing::Comfortable,
            },
            fonts,
        })
    }

    fn write(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        write_json(path, self)
    }
}

/// Replaces a user file in one step, so that a crash never leaves half of it.
pub(in crate::app) fn write_json(
    path: &Path,
    contents: &impl Serialize,
) -> Result<(), Box<dyn std::error::Error>> {
    let parent = path.parent().ok_or("Missing configuration directory")?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut file, contents)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

fn config_path() -> Option<PathBuf> {
    let dir = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        dir("APPDATA")
    } else if cfg!(target_os = "macos") {
        dir("HOME").map(|p| p.join("Library/Application Support"))
    } else {
        dir("XDG_CONFIG_HOME").or_else(|| dir("HOME").map(|p| p.join(".config")))
    };
    base.map(|path| path.join("pertylizer-studio/appearance.json"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saved {
    Disk,
    Session,
    Failed,
}

pub(crate) struct Preferences {
    #[cfg(target_os = "linux")]
    midi: Rc<crate::app::playback::midi::Midi>,
    pub(crate) audio: Rc<crate::app::playback::Coordinator>,
    pub(in crate::app) recent: Recent,
    last_audio: std::cell::Cell<bool>,
    window: RefCell<Option<window::Open>>,
    catalog: RefCell<fonts::Catalog>,
    selected: RefCell<Selection>,
    system_body: FontFamilyId,
    system_mono: FontFamilyId,
    save_failed: std::cell::Cell<bool>,
    file: RefCell<Option<(PathBuf, Settings)>>,
    console: Console,
}

impl Preferences {
    pub(in crate::app) fn new(ui: &Runtime, console: Console) -> Result<Rc<Self>, RuntimeError> {
        Ok(Rc::new(Self {
            #[cfg(target_os = "linux")]
            midi: crate::app::playback::midi::Midi::new(ui),
            audio: crate::app::playback::Coordinator::new(ui, console.clone()),
            recent: Recent::new(ui, console.clone()),
            last_audio: Default::default(),
            window: RefCell::default(),
            catalog: RefCell::default(),
            selected: RefCell::default(),
            system_body: ui.fonts().default_font(FontRole::Body)?,
            system_mono: ui.fonts().default_font(FontRole::Monospace)?,
            save_failed: std::cell::Cell::new(false),
            file: RefCell::default(),
            console,
        }))
    }

    pub(super) fn warning(&self, message: &str) {
        self.console
            .record(Source::Settings, crate::console::Level::Warning, message);
        eprintln!("[studio] {message}");
    }

    pub(in crate::app) fn load(&self, ui: &Runtime, lab: bool) {
        self.load_from(ui, lab, config_path);
    }

    fn load_from(&self, ui: &Runtime, lab: bool, path: impl FnOnce() -> Option<PathBuf>) {
        if lab {
            return;
        }
        let Some(path) = path() else {
            self.warning(
                "No configuration directory. Appearance changes and recent projects will last for this session.",
            );
            return;
        };
        let (storage, warning) =
            crate::app::playback::settings::Storage::load(Some(path.with_file_name("audio.json")));
        self.audio.storage.replace(storage);
        if let Some(warning) = warning {
            self.warning(&warning);
        }
        if let Err(error) = self.recent.load(path.with_file_name("recent.json")) {
            self.warning(&format!("Could not list recent projects. {error}"));
        }
        if let Err(error) = self.restore(ui, &path) {
            self.warning(&format!(
                "Cannot load {}. Leaving it unchanged. Appearance changes will last for this session. {error}",
                path.display()
            ));
        }
    }

    fn restore(&self, ui: &Runtime, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let Settings::V1 {
                    zoom,
                    dark,
                    density,
                    fonts,
                } = serde_json::from_slice(&bytes)?;
                let zoom = UiZoom::new(zoom)?;
                for family in [&fonts.interface, &fonts.monospace] {
                    if matches!(family, Family::Installed(name) if name.trim().is_empty()) {
                        return Err("Empty font family".into());
                    }
                }
                let settings = ui.ui_settings();
                let theme = ui.theme();
                let old_zoom = settings.zoom()?;
                let old_mode = theme.mode()?;
                let old_density = theme.density()?;
                let apply = || {
                    settings.set_zoom(zoom)?;
                    theme.set_mode(if dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    })?;
                    theme.set_density(match density {
                        Spacing::Compact => Density::Compact,
                        Spacing::Standard => Density::Standard,
                        Spacing::Comfortable => Density::Comfortable,
                    })?;
                    self.restore_fonts(&ui.fonts(), fonts)
                };
                if let Err(error) = apply() {
                    for result in [
                        settings.set_zoom(old_zoom),
                        theme.set_mode(old_mode),
                        theme.set_density(old_density),
                    ] {
                        if let Err(rollback) = result {
                            self.warning(&format!("Could not restore appearance. {rollback}"));
                        }
                    }
                    return Err(error.into());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        self.file.replace(Some((
            path.to_owned(),
            Settings::capture(ui, self.selected.borrow().clone())?,
        )));
        Ok(())
    }

    pub(crate) fn save(&self, ui: &Runtime) -> Result<(), RuntimeError> {
        let result = self.write(ui)?;
        if let Some(open) = self.window.borrow().as_ref() {
            open.appearance.follow(ui, self, result)?;
        }
        Ok(())
    }

    fn write(&self, ui: &Runtime) -> Result<Saved, RuntimeError> {
        let mut file = self.file.borrow_mut();
        let Some((path, previous)) = file.as_mut() else {
            return Ok(Saved::Session);
        };
        let current = Settings::capture(ui, self.selected.borrow().clone())?;
        if *previous != current {
            if let Err(error) = current.write(path) {
                self.warning(&format!("Cannot save {}. {error}", path.display()));
                self.save_failed.set(true);
                return Ok(Saved::Failed);
            }
            *previous = current;
        }
        self.save_failed.set(false);
        Ok(Saved::Disk)
    }
}

#[cfg(test)]
mod tests;

//! File menu actions and their dialogs.
use super::*;

impl Files {
    pub(in crate::app) fn menu(
        &self,
        instruments: &context::Instruments,
    ) -> Result<Vec<MenuItem>, RuntimeError> {
        let items = vec![
            ("open", "Open…", Action::Open),
            ("save", "Save…", Action::Save),
            ("import-sample", "Import WAV sample…", Action::Import),
            (
                "render",
                "Export arrangement as WAV (48 kHz)…",
                Action::Render,
            ),
            (
                "portable",
                "Export copy without source provenance…",
                Action::Portable,
            ),
        ];
        let basic = items.len();
        let mut menu: Vec<_> = items
            .into_iter()
            .map(|(key, label, action)| (key.to_owned(), pert_ui::TextSource::from(label), action))
            .chain(self.packages(instruments)?)
            .map(|(key, label, action)| self.item(key, label, action))
            .collect();
        let package_items = menu.split_off(basic);
        if !package_items.is_empty() {
            menu.push(MenuItem::submenu(
                "export-package",
                "Export preset or template",
                package_items,
            ));
        }
        menu.push(MenuItem::submenu(
            "render-job",
            "WAV export job",
            self.render_items(),
        ));
        Ok(menu)
    }

    /// One entry for every instrument and every group of modules.
    fn packages(
        &self,
        instruments: &context::Instruments,
    ) -> Result<Vec<(String, pert_ui::TextSource, Action)>, RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        let names = instruments.names();
        let mut packages = Vec::new();
        for instrument in &data.instruments {
            let id = instrument.id;
            let label = names.map(move |names| match names.get(&id) {
                Some(name) => format!("Export preset {name}…"),
                None => format!("Export preset {id}…"),
            })?;
            packages.push((
                format!("preset-{id}"),
                pert_ui::TextSource::from(label),
                Action::Package(Selection::Instrument(id)),
            ));
        }
        packages.extend(data.editor.layouts.iter().flat_map(|layout| {
            layout.groups.iter().map(move |group| {
                (
                    format!("template-{}", group.id),
                    format!("Export template {}…", group.name).into(),
                    Action::Package(Selection::Group(layout.id, group.id)),
                )
            })
        }));
        Ok(packages)
    }

    /// A menu item that opens the file dialog for `action`.
    fn item(&self, key: String, label: pert_ui::TextSource, action: Action) -> MenuItem {
        let (dialog, selected, path) =
            (self.dialog.clone(), self.action.clone(), self.path.clone());
        let (owner, replacing) = (self.owner.clone(), self.replacing.clone());
        MenuItem::new(key, label, move |_| {
            let save = action.saves();
            let mode = if save {
                FileDialogMode::SaveFile
            } else {
                FileDialogMode::OpenFile
            };
            let (title, filter) = action.prompt();
            let mut request = FileDialogRequest::new(mode)
                .title(title)
                .filters([filter.map_err(pert_ui::ApplicationError::new)?])
                .map_err(pert_ui::ApplicationError::new)?;
            if matches!(
                action,
                Action::Portable | Action::Render | Action::Package(_)
            ) {
                replacing.set(Some(owner.borrow().core.snapshot().revision()));
            }
            if !save {
                let current = owner.borrow().core.snapshot().revision();
                replacing.set(Some(current));
                if action == Action::Open
                    && owner
                        .borrow()
                        .has_unsaved_changes()
                        .map_err(pert_ui::ApplicationError::from)?
                {
                    request = request.accept_label("Discard edits and open");
                }
            }
            let path = path.borrow();
            let folder = match path
                .as_deref()
                .and_then(|p| p.parent())
                .filter(|p| !p.as_os_str().is_empty())
            {
                Some(folder) => folder.to_path_buf(),
                None => std::env::current_dir().map_err(pert_ui::ApplicationError::new)?,
            };
            if save {
                let name = match action {
                    Action::Render => unused_wav(&folder),
                    _ => action
                        .suggested_name(path.as_deref())
                        .unwrap_or("Project.ptz.zip")
                        .to_owned(),
                };
                request = request
                    .suggested_name(name)
                    .map_err(pert_ui::ApplicationError::new)?;
            }
            request = request
                .start_folder(folder)
                .map_err(pert_ui::ApplicationError::new)?;
            selected.set(action);
            dialog
                .open(request)
                .map_err(pert_ui::ApplicationError::new)?;
            Ok(())
        })
    }

    fn render_items(&self) -> Vec<MenuItem> {
        let mut menu = Vec::new();
        for (key, label) in [
            ("render-status", "Show status"),
            ("render-cancel", "Cancel"),
            ("render-resolve", "Confirm that leftover files are removed"),
            ("render-forget", "Release finished job"),
        ] {
            let owner = self.owner.clone();
            let status = self.status.clone();
            menu.push(MenuItem::new(key, label, move |_| {
                let (workspace, current) = {
                    let core = &owner.borrow().core;
                    (core.workspace.clone(), core.snapshot().revision())
                };
                let result = match key {
                    "render-status" => workspace.render_summary(current),
                    "render-resolve" => workspace.resolve_render(),
                    "render-cancel" => workspace.cancel_render(current),
                    _ => workspace.forget_render(current),
                };
                match result {
                    Ok(message) => status.set(message),
                    Err(error) => status.error(error.to_string()),
                }
            }));
        }
        menu
    }
}

/// A free name in the folder, because an export never replaces a file.
fn unused_wav(folder: &std::path::Path) -> String {
    std::iter::once("Render.wav".to_owned())
        .chain((2..1000).map(|number| format!("Render {number}.wav")))
        .find(|name| !folder.join(name).exists())
        .unwrap_or_else(|| "Render.wav".into())
}

impl Action {
    /// Whether the dialog asks for a new file instead of an existing one.
    fn saves(self) -> bool {
        !matches!(self, Self::Open | Self::Import)
    }

    /// The dialog's title and the files it shows.
    fn prompt(
        self,
    ) -> (
        &'static str,
        Result<pert_ui::FileFilter, pert_ui::FileDialogError>,
    ) {
        match self {
            Self::Open => (
                "Open project and replace the current document",
                pert_ui::FileFilter::new("project", "Pertylizer projects", ["ptz.zip"]),
            ),
            Self::Import => (
                "Import a WAV file as a sample",
                pert_ui::FileFilter::new("wav", "WAV audio", ["wav"]),
            ),
            Self::Package(_) => (
                "Export a portable package",
                pert_ui::FileFilter::new("package", "Pertylizer package", ["zip"]),
            ),
            Self::Render => (
                "Export arrangement to a new stereo WAV",
                pert_ui::FileFilter::new("wav", "Stereo float WAV", ["wav"]),
            ),
            Self::Portable => (
                "Export a copy without sample path hints or original source files",
                pert_ui::FileFilter::new("project", "Pertylizer projects", ["ptz.zip"]),
            ),
            Self::Save => (
                "Save project",
                pert_ui::FileFilter::new("project", "Pertylizer projects", ["ptz.zip"]),
            ),
        }
    }

    /// The name of the current project file is the default for saving it.
    fn suggested_name(self, path: Option<&std::path::Path>) -> Option<&str> {
        match self {
            Self::Package(_) => Some("Package.zip"),
            Self::Portable => Some("Portable copy.ptz.zip"),
            Self::Import | Self::Render => None,
            Self::Open | Self::Save => path.and_then(|p| p.file_name()).and_then(|p| p.to_str()),
        }
    }
}

#[cfg(test)]
mod tests;

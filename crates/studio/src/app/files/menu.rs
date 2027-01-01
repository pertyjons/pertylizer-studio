//! File menu actions and their dialogs.
use super::*;

impl Files {
    pub(in crate::app) fn menu(&self, opener: &Opener) -> Vec<MenuItem> {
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
        let examples = MenuItem::submenu("examples", "Open example", examples::menu(opener));
        let opener = opener.clone();
        let new = MenuItem::new("new", "New project", move |cx| {
            opener.open(cx, Source::New, Some(opener.revision()))
        });
        let mut menu = vec![new, examples];
        menu.extend(
            items
                .into_iter()
                .map(|(key, label, action)| self.item(key, label, action)),
        );
        menu.push(MenuItem::submenu(
            "render-job",
            "WAV export",
            self.render_items(),
        ));
        menu
    }

    /// A menu item that opens the file dialog for `action`.
    fn item(&self, key: &str, label: &str, action: Action) -> MenuItem {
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
            if matches!(action, Action::Portable | Action::Render) {
                replacing.set(Some(owner.borrow().core.snapshot().revision()));
            }
            if !save {
                let current = owner.borrow().core.snapshot().revision();
                replacing.set(Some(current));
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
                    // An export never replaces a file.
                    .replace_existing(action != Action::Render)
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
        type Ask = fn(&crate::document::Workspace) -> String;
        let items: [(&str, &str, Ask); 2] = [
            ("render-status", "Show status", |workspace| {
                workspace.render_summary()
            }),
            ("render-cancel", "Cancel", |workspace| {
                workspace.cancel_render().into()
            }),
        ];
        items
            .into_iter()
            .map(|(key, label, ask)| {
                let (owner, status) = (self.owner.clone(), self.status.clone());
                MenuItem::new(key, label, move |_| {
                    status.set(ask(&owner.borrow().core.workspace))
                })
            })
            .collect()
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
            Self::Portable => Some("Portable copy.ptz.zip"),
            Self::Import | Self::Render => None,
            Self::Open | Self::Save => path.and_then(|p| p.file_name()).and_then(|p| p.to_str()),
        }
    }
}

#[cfg(test)]
mod tests;

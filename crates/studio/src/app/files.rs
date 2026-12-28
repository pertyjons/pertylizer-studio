//! Native project open and save actions for the Studio document owner.
mod export;
mod menu;
pub(super) mod recovery;
use super::*;
use crate::document::packages::Selection;
use crate::song::Song;
use pert_ui::{
    Capacity, DirectoryResponse, FileDialog, FileDialogController, FileDialogMode,
    FileDialogOutcome, FileDialogRequest, Mailbox, MenuItem,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Action {
    #[default]
    Open,
    Save,
    Import,
    Portable,
    Render,
    Package(Selection),
}

pub(super) struct Files {
    _autosave: Option<recovery::Autosave>,
    export: export::Watch,
    mcp_document: Option<Rc<crate::mcp::OpenDocument>>,
    owner: Rc<RefCell<Song>>,
    dialog: FileDialogController,
    _listings: Mailbox<DirectoryResponse>,
    action: Rc<Cell<Action>>,
    path: Rc<RefCell<Option<PathBuf>>>,
    status: crate::console::Status,
    replacing: Rc<Cell<Option<perty_project::authoring::revision::ProjectRevision>>>,
}

impl Files {
    pub(super) fn new(
        ui: &Runtime,
        owner: Rc<RefCell<Song>>,
        path: Option<PathBuf>,
        status: crate::console::Status,
        recovery_status: crate::console::Status,
        mcp_document: Option<Rc<crate::mcp::OpenDocument>>,
    ) -> Result<Self, RuntimeError> {
        let directory = std::env::current_dir().map_err(pert_ui::ApplicationError::new)?;
        let root = directory
            .ancestors()
            .last()
            .unwrap_or(&directory)
            .to_path_buf();
        let controller: Rc<RefCell<Option<FileDialogController>>> = Rc::default();
        let receiver = controller.clone();
        let listings = ui.mailbox(Capacity::new(128)?, move |_, response| {
            let controller = receiver.borrow();
            let dialog = controller.as_ref().ok_or(RuntimeError::Unmounted)?;
            let _delivery = dialog.deliver(response)?;
            Ok(())
        })?;
        let sender = listings.sender();
        let (requests, incoming) = std::sync::mpsc::channel::<pert_ui::DirectoryRequest>();
        let browse = move || {
            for request in incoming {
                let listing = pert_ui::list_directory(request.directory());
                let mut response = request.respond(listing);
                loop {
                    match sender.send(response) {
                        Ok(()) => break,
                        Err(pert_ui::SendError::Closed(_)) => return,
                        Err(pert_ui::SendError::Full(pending)) => {
                            response = pending;
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                    }
                }
            }
        };
        std::thread::Builder::new()
            .name("studio-file-browser".into())
            .spawn(browse)
            .map_err(pert_ui::ApplicationError::new)?;
        let feedback = status.clone();
        let dialog = FileDialogController::new(ui, [root], move |request| {
            if requests.send(request).is_err()
                && let Err(error) = feedback.error("File browser unavailable".to_owned())
            {
                eprintln!("Studio file browser: {error}");
            }
        })
        .map_err(pert_ui::ApplicationError::new)?;
        controller.replace(Some(dialog.clone()));
        let autosave = recovery::Autosave::start(ui, &owner, &recovery_status)?;
        let export = export::Watch::new(ui, &owner, &status)?;
        Ok(Self {
            _autosave: autosave,
            export,
            mcp_document,
            replacing: Rc::default(),
            owner,
            dialog,
            _listings: listings,
            action: Rc::default(),
            path: Rc::new(RefCell::new(path.map(|p| directory.join(p)))),
            status,
        })
    }
    pub(super) fn wrap(
        self,
        ui: &Runtime,
        content: Element,
        commands: super::commands::Commands,
        session: Rc<Session>,
        endpoint: Option<Rc<crate::mcp::Endpoint>>,
        key: String,
    ) -> Element {
        let dialog =
            FileDialog::in_window(ui, &self.dialog, content).on_outcome(move |cx, outcome| {
                // Both endpoints belong to the mounted document.
                let _services = (&self._listings, &self.mcp_document);
                let FileDialogOutcome::Accepted(selection) = outcome else {
                    if let FileDialogOutcome::Failed(failure) = outcome {
                        self.status.error(format!("File dialog: {failure:?}"))?;
                    }
                    return Ok(());
                };
                let Some(path) = selection.into_paths().into_iter().next() else {
                    return Err(
                        pert_ui::ApplicationError::from("File dialog returned no path").into(),
                    );
                };
                let action = self.action.get();
                if action == Action::Portable {
                    let expected = self.replacing.take().ok_or(RuntimeError::Unmounted)?.expected();
                    let result = self.owner.borrow().export_portable(&path, expected, perty_project::sampling::SourceProvenancePolicy::Redact);
                    match result {
                        Ok(report) => self.status.set(format!("Exported {} · {} provenance entries removed", path.display(), report.len())),
                        Err(error) => self.status.error(format!("Export failed: {error}")),
                    }?;
                } else if let Action::Package(selection) = action {
                    let expected = self.replacing.take().ok_or(RuntimeError::Unmounted)?.expected();
                    let result = self.owner.borrow().core.export_package(expected, selection, &path);
                    match result {
                        Ok(message) => self.status.set(message),
                        Err(error) => self.status.error(format!("Package export failed: {error}")),
                    }?;
                } else if action == Action::Render {
                    let expected = self.replacing.take().ok_or(RuntimeError::Unmounted)?.expected();
                    // The dialog offers to replace a file, but an export never does.
                    if path.exists() {
                        return self.status.error(format!("{} already exists. Export the WAV under a new name.", path.display()));
                    }
                    let song = self.owner.borrow();
                    let result = perty_render::owned_patch::jobs::arrangement_end(&song.core.snapshot()).map_err(crate::document::Error::from).and_then(|end| song.core.render_wav(&path, expected, perty_core::DeviceSampleRate::DVD_QUALITY,end));
                    match result {
                        Ok(_) => {
                            self.export.start()?;
                            self.status.set(export::STARTED.into())
                        }
                        Err(error) => self.status.error(format!("WAV export failed: {error}")),
                    }?;
                } else if action == Action::Import {
                    let expected = self.replacing.take();
                    if Some(self.owner.borrow().core.snapshot().revision()) != expected {
                        return self.status.error("The project changed while the dialog was open. Choose the file again.".into());
                    }
                    let session = session.clone();
                    let status = self.status.clone();
                    cx.defer(move |ui| {
                        if let Err(error) = session.samples.import_file(ui, &path) {
                            return status.error(format!("Import failed: {error}"));
                        }
                        status.set(format!("Imported {}", path.display()))?;
                        let samples = workspace::Editor::Preview(preview::Workspace::Samples);
                        session.nav.show(ui, samples, workspace::Visit::Open)
                    })?;
                } else if action == Action::Save {
                    match self.owner.borrow().save_native(&path) {
                        Ok(publication) => {
                            let qualification = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
                                ""
                            } else {
                                " Save durability has not been verified on this platform."
                            };
                            let level = match &publication {
                                crate::song::SaveOutcome::Durable => crate::console::Level::Info,
                                _ => crate::console::Level::Warning,
                            };
                            let message = match publication {
                                crate::song::SaveOutcome::Durable => format!("Saved {}.{qualification}", path.display()),
                                crate::song::SaveOutcome::Cleanup(report) => format!("Saved {}.{qualification} Recovery cleanup: {report}", path.display()),
                                crate::song::SaveOutcome::Unconfirmed(error) => format!(
                                    "Replaced {}. Directory sync failed ({error}). Check the destination before retrying.", path.display()
                                ),
                            };
                            self.status.at(level, message)?;
                            self.path.replace(Some(path));
                        }
                        Err(error) => self.status.error(format!("Save failed: {error}"))?,
                    }
                } else {
                    let expected=self.replacing.take();
                    let owner=self.owner.clone();
                    let commands = commands.clone();
                    let previous = session.nav.root.borrow().clone().ok_or(RuntimeError::Unmounted)?;
                    let status = self.status.clone();
                    let endpoint = endpoint.clone();
                    let audio = commands.preferences.audio.clone();
                    cx.defer(move |ui| audio.after_stop(ui, move |ui| {
                        let result = (|| {
                            if Some(owner.borrow().core.snapshot().revision()) != expected {
                                return Err(pert_ui::ApplicationError::from("The document changed while Open was pending. Select the project again.").into());
                            }
                            let close = owner.borrow().core.close_intent().map_err(crate::document::app_error)?;
                            let workspace = owner.borrow().core.workspace.clone();
                            let candidate = owner.borrow().core.stage_open(&path).map_err(crate::document::app_error)?;
                            let active_path = Some(path);
                            let id = candidate.id.clone();
                            workspace.with_candidate(&id, false, || {
                                let key = format!("studio-{}", candidate.snapshot().revision().instance());
                                let song = Song::from_document(candidate)?;
                                super::mount_with_commands(ui,Rc::new(RefCell::new(song)),active_path,endpoint,key,commands,Some((&previous,close)))?;
                                Ok(())
                            }).map_err(crate::document::app_error)?;
                            Ok::<_, RuntimeError>(())
                        })();
                        if let Err(error) = result {
                            status.error(format!("Open failed: {error}"))?;
                        }
                        Ok(())
                    }))?;
                }
                Ok(())
            });
        Element::new(key, dialog)
    }
}

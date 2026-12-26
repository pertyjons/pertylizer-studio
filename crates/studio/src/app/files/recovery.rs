//! Recovery commands act on a single explicitly selected filesystem offer.
use crate::app::*;
use crate::{document::Error, song::Song};
use perty_project::authoring::save::RecoveryOpenMode;
use std::cell::RefCell;

pub(in crate::app) fn menu(
    owner: &SongOwner,
    root: &Rc<RefCell<Option<WidgetId>>>,
    endpoint: Option<Rc<crate::mcp::Endpoint>>,
    status: &crate::console::Status,
    registry: &commands::Commands,
) -> MenuItem {
    type Command = fn(&crate::document::Document) -> Result<String, Error>;
    let commands: [(&str, &str, Command); 6] = [
        ("find", "Find or inspect recovery file", |doc| {
            doc.workspace.find_recovery()
        }),
        ("checkpoint", "Save recovery copy now", |doc| {
            doc.recovery_checkpoint()
        }),
        ("discard", "Discard selected recovery file", |doc| {
            doc.workspace.discard_offer()
        }),
        ("leave", "Leave selected recovery on disk", |doc| {
            doc.workspace.leave_offer()
        }),
        ("cleanup", "Retry pending cleanup", |doc| {
            doc.workspace.retry_cleanup()
        }),
        ("retry-allocation", "Retry recovery allocation", |doc| {
            doc.retry_recovery_allocation()
        }),
    ];
    let mut items: Vec<_> = commands
        .into_iter()
        .map(|(key, label, command)| {
            let owner = owner.clone();
            let status = status.clone();
            MenuItem::new(key, label, move |_| match command(&owner.borrow().core) {
                Ok(message) => status.set(message),
                Err(error) => status.error(format!("Recovery: {error}")),
            })
        })
        .collect();
    for (key, label, mode) in [
        (
            "reconnect",
            "Replace current edits with selected recovery",
            RecoveryOpenMode::Reconnect,
        ),
        (
            "detached",
            "Replace current edits with an unsaved recovery copy",
            RecoveryOpenMode::Unsaved,
        ),
    ] {
        let owner = owner.clone();
        let root = root.clone();
        let endpoint = endpoint.clone();
        let status = status.clone();
        let registry = registry.clone();
        items.push(MenuItem::new(key, label, move |cx| {
            let registry = registry.clone();
            let close = owner
                .borrow()
                .core
                .close_intent()
                .map_err(crate::document::app_error)?;
            let workspace = owner.borrow().core.workspace.clone();
            let previous = root.borrow().clone().ok_or(RuntimeError::Unmounted)?;
            let status = status.clone();
            let endpoint = endpoint.clone();
            let audio = registry.preferences.audio.clone();
            let selected = workspace.selected();
            let current = owner.clone();
            let expected = owner.borrow().core.snapshot().revision();
            cx.defer(move |ui| {
                audio.after_stop(ui, move |ui| {
                    let result = (|| -> Result<(), Error> {
                        if current.borrow().core.snapshot().revision() != expected {
                            return Err(
                                "The project changed while recovery was waiting for audio.".into(),
                            );
                        }
                        if workspace.selected()? != selected? {
                            return Err(
                                "The selected recovery file changed while waiting for audio."
                                    .into(),
                            );
                        }
                        let (document, warning) = workspace.recover(&close.id, mode)?;
                        let id = document.id.clone();
                        workspace.with_candidate(&id, true, || {
                            let path = document.active_path()?;
                            let key =
                                format!("studio-{}", document.snapshot().revision().instance());
                            let successor = Rc::new(RefCell::new(Song::from_document(document)?));
                            mount_with_commands(
                                ui,
                                successor.clone(),
                                path,
                                endpoint,
                                key,
                                registry,
                                Some((&previous, close)),
                            )?;
                            if let Some(warning) = warning {
                                successor.borrow().core.report_status(warning);
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })();
                    if let Err(error) = result {
                        status.error(format!("Recovery open failed: {error}"))?;
                    }
                    Ok(())
                })
            })?;
            Ok(())
        }));
    }
    MenuItem::submenu("recovery", "Recovery", items)
}

/// Own the timer independently of the visible tab. Only the UI mailbox touches
/// the document. Dropping the workspace view disconnects the sleeping worker.
pub(in crate::app) struct Autosave {
    _ticks: pert_ui::Mailbox<()>,
}
impl Autosave {
    pub fn start(
        ui: &Runtime,
        owner: &SongOwner,
        status: &crate::console::Status,
    ) -> Result<Option<Self>, RuntimeError> {
        if !owner.borrow().core.workspace.has_recovery() {
            return Ok(None);
        }
        let owner = Rc::downgrade(owner);
        let status = status.clone();
        let (stop, receiver) = std::sync::mpsc::channel::<()>();
        let mut stop = Some(stop);
        let mut last_saved = None;
        let ticks = ui.mailbox(pert_ui::Capacity::new(1)?, move |_, ()| {
            let Some(owner) = owner.upgrade() else {
                return Ok(());
            };
            let song = owner.borrow();
            let observed = match song.core.observed() {
                Ok(observed) => observed,
                Err(error)
                    if matches!(
                        error.downcast_ref::<perty_files::native_project::NativeServiceError>(),
                        Some(perty_files::native_project::NativeServiceError::ClosedDocument)
                    ) =>
                {
                    // A retired view may still be mounted after a host cleanup error.
                    drop(stop.take());
                    return status.set("Document closed. Autosave stopped.".into());
                }
                Err(error) => return Err(crate::document::app_error(error)),
            };
            if observed.recovery_blocked_by_offer {
                return status.at(
                    crate::console::Level::Warning,
                    "Autosave paused. Resolve the recovery file in File → Recovery.".into(),
                );
            }
            if observed.recovery_allocation_failed {
                return status
                    .error("Autosave unavailable. Retry allocation in File → Recovery.".into());
            }
            if observed.dirty == perty_project::authoring::save::DirtyState::Clean {
                return status.set(String::new());
            }
            if last_saved == Some(observed.observed_revision) {
                return Ok(());
            }
            match song.core.recovery_checkpoint() {
                Ok(message) => {
                    last_saved = Some(observed.observed_revision);
                    status.set(message)
                }
                Err(error) => status.error(format!("Autosave failed: {error}")),
            }
        })?;
        let sender = ticks.sender();
        std::thread::Builder::new()
            .name("studio-autosave".into())
            .spawn(move || {
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    receiver.recv_timeout(std::time::Duration::from_secs(15))
                {
                    match sender.send(()) {
                        Ok(()) | Err(pert_ui::SendError::Full(())) => {}
                        Err(pert_ui::SendError::Closed(())) => break,
                    }
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        Ok(Some(Self { _ticks: ticks }))
    }
}

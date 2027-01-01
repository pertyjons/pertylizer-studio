//! Recovery commands act on a single explicitly selected filesystem offer.
use super::open::{Opener, Source};
use crate::app::*;
use crate::document::{Error, Offer};
use perty_project::authoring::save::RecoveryOpenMode;

pub(in crate::app) fn menu(
    owner: &SongOwner,
    opener: &Opener,
    status: &crate::console::Status,
) -> MenuItem {
    type Command = fn(&crate::document::Document) -> Result<String, Error>;
    let commands: [(&str, &str, Command); 5] = [
        ("find", "Find or inspect recovery file", |doc| {
            doc.workspace.find_recovery()
        }),
        ("checkpoint", "Save recovery copy now", |doc| {
            doc.recovery_checkpoint()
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
            let (owner, opener, status) = (owner.clone(), opener.clone(), status.clone());
            MenuItem::new(key, label, move |_| {
                let outcome = command(&owner.borrow().core);
                opener.follow_offer()?;
                match outcome {
                    Ok(message) => status.set(message),
                    Err(error) => status.error(format!("Recovery: {error}")),
                }
            })
        })
        .collect();
    let (discard, said) = (opener.clone(), status.clone());
    items.push(MenuItem::new(
        "discard",
        "Discard selected recovery file…",
        move |cx| match discard.offer().get()? {
            Some(offer) => discard.discard_offer(cx, offer),
            None => said.error("Recovery: Select a recovery file first".into()),
        },
    ));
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
        let (opener, status) = (opener.clone(), status.clone());
        items.push(MenuItem::new(key, label, move |cx| {
            let Some(offer) = opener.offer().get()? else {
                return status.error("Recovery: Select a recovery file first".into());
            };
            let source = Source::Recovery(Offer { mode, ..offer });
            opener.open(cx, source, Some(opener.revision()))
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
            if observed.recovery_allocation_failed {
                return status
                    .error("Autosave unavailable. Retry allocation in File → Recovery.".into());
            }
            if !(song.core.has_unsaved_changes()).map_err(crate::document::app_error)? {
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

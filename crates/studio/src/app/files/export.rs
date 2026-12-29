//! Follows a WAV export until it ends, reports the outcome and releases the job.
use crate::app::*;
use std::{
    cell::RefCell,
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    time::Duration,
};

/// What the status bar says until the export reports how far it is.
pub(super) const STARTED: &str = "Exporting WAV…";

/// The ticks run only during an export. Dropping this disconnects their thread.
pub(super) struct Watch {
    ticks: pert_ui::Mailbox<()>,
    stop: Rc<RefCell<Option<Sender<()>>>>,
}

impl Watch {
    /// Also follows an export that started before another project was opened.
    pub fn new(
        ui: &Runtime,
        owner: &SongOwner,
        status: &crate::console::Status,
    ) -> Result<Self, RuntimeError> {
        let workspace = owner.borrow().core.workspace.clone();
        let running = workspace.has_render().map_err(crate::document::app_error)?;
        let stop: Rc<RefCell<Option<Sender<()>>>> = Rc::default();
        let (ending, status) = (stop.clone(), status.clone());
        let mut shown = STARTED.to_owned();
        let current = owner.clone();
        let ticks = ui.mailbox(pert_ui::Capacity::new(1)?, move |_, ()| {
            if ending.borrow().is_none() {
                return Ok(());
            }
            let outcome = match workspace.has_render() {
                // The menu released it first.
                Ok(false) => {
                    ending.take();
                    shown = STARTED.to_owned();
                    return Ok(());
                }
                Ok(true) => workspace.settle_render(current.borrow().core.snapshot().revision()),
                Err(error) => Err(error),
            };
            match outcome {
                Ok(None) => {
                    let next = workspace
                        .render_summary(current.borrow().core.snapshot().revision())
                        .map_err(crate::document::app_error)?;
                    if status.advance(&shown, next.clone())? {
                        shown = next;
                    }
                    Ok(())
                }
                Ok(Some((level, message))) => {
                    ending.take();
                    shown = STARTED.to_owned();
                    status.announce(level, message)
                }
                Err(error) => {
                    ending.take();
                    shown = STARTED.to_owned();
                    status.error(format!("WAV export: {error}"))
                }
            }
        })?;
        let watch = Self { ticks, stop };
        if running {
            watch.start()?;
        }
        Ok(watch)
    }

    pub fn start(&self) -> Result<(), RuntimeError> {
        let (stop, stopped) = channel();
        let sender = self.ticks.sender();
        std::thread::Builder::new()
            .name("studio-wav-export".into())
            .spawn(move || {
                while let Err(RecvTimeoutError::Timeout) =
                    stopped.recv_timeout(Duration::from_millis(100))
                {
                    match sender.send(()) {
                        Ok(()) | Err(pert_ui::SendError::Full(())) => {}
                        Err(pert_ui::SendError::Closed(())) => break,
                    }
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        self.stop.replace(Some(stop));
        Ok(())
    }
}

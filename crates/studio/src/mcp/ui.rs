//! `--mcp-ui`: lets one local client inspect and operate a Studio lab window.
//!
//! pert-ui's tools look at the interface and operate it, and Studio adds what only
//! it knows. The pump thread owns the pipes, the SDK thread waits for the tools and
//! writes files, and the UI thread alone reads or changes the interface. See the lab
//! UI host in `docs/specs/spec-mcp-delivery.md`.
mod activity;
mod capture;
mod layout;
mod measure;
mod playback;
mod server;
mod tools;
mod window;

pub(crate) use capture::{Images, holds};

use super::pipes;
use crate::document::Error;
use pert_ui::{Capacity, Mailbox, Runtime, RuntimeError};
use pert_ui_mcp::ToolSession;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use window::{Command, Window};

/// The longest a request may take. `ui_wait` alone may be asked to take 50 seconds,
/// and every tool answers soon after its own time is up.
const REPLY: Duration = Duration::from_secs(75);
/// The largest reply. The list of tools needs a part of it, and `ui_inspect` ends
/// a page after 60 KB.
const OUTPUT: usize = 128 * 1024;

/// The client's present session, which another one replaces when the window shows
/// another project. Without one, the client may cause no further effect.
#[derive(Clone)]
struct Link(Arc<Mutex<Option<Arc<ToolSession>>>>);

impl Link {
    fn new(session: ToolSession) -> Self {
        Self(Arc::new(Mutex::new(Some(Arc::new(session)))))
    }

    fn session(&self) -> Option<Arc<ToolSession>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn held(&self) -> bool {
        self.session().is_some()
    }

    /// Puts `session` in place of the present one, unless the client has left.
    fn renew(&self, session: ToolSession) {
        let mut present = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(present) = present.as_mut() {
            *present = Arc::new(session);
        }
    }

    /// Withdraws what the client asked for and lets go of what it holds.
    fn end(&self) {
        let present = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(session) = present {
            session.close();
        }
    }
}

/// Why a file could not be made, with a code as pert-ui's tools have.
#[derive(Debug)]
struct Refusal {
    code: &'static str,
    message: String,
}

impl Refusal {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn body(&self) -> Value {
        json!({"error": {"code": self.code, "message": self.message}})
    }
}

/// The window's end of the session. Dropping it closes the queue.
pub(crate) struct Host {
    _commands: Mailbox<Command>,
}

impl Host {
    /// Claims the inherited pipes and starts serving the mounted lab.
    pub(crate) fn start(
        ui: &mut Runtime,
        app: crate::app::Automation,
        pipes: Pipes,
        images: Images,
    ) -> Result<Self, RuntimeError> {
        let taken = measure::Taken::default();
        let (mut window, link) = Window::open(ui, app, pert_ui_mcp::HostKind::Native, &taken)?;
        // One request at a time, and the end of the session.
        let mailbox = ui.mailbox(
            Capacity::new(4)?,
            move |ui: &mut Runtime, command: Command| {
                window.run(ui, command);
                Ok(())
            },
        )?;
        let sender = mailbox.sender();
        let server = server::Server::new(sender.clone(), link.clone(), taken, images);
        std::thread::Builder::new()
            .name("studio-ui-mcp".into())
            .spawn(move || {
                let session = pipes::Session::live(REPLY, OUTPUT, move || {
                    link.end();
                    // A full queue has a request that finds the session ended, and a
                    // closed one has no window.
                    drop(sender.send(Command::Disconnect));
                });
                if let Err(error) = pipes.0.serve(server, session) {
                    eprintln!("Studio UI MCP: {error}");
                }
                // The window stays open, but the client must see the end.
                if let Err(error) = pipes::hang_up() {
                    eprintln!("Studio UI MCP: could not close the pipes. {error}");
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        Ok(Self { _commands: mailbox })
    }
}

/// The process's standard pipes, claimed before a window opens.
pub(crate) struct Pipes(pipes::Connection);

impl Pipes {
    pub(crate) fn claim() -> Result<Self, Error> {
        pipes::Connection::claim().map(Self)
    }
}

#[cfg(test)]
mod tests;

//! `--mcp-ui`: lets one local client inspect and operate a Studio lab window.
//!
//! pert-ui's tools look at the interface and operate it, and Studio adds what only
//! it knows. The pump thread owns the pipes and the SDK thread waits for the tools.
//! The UI thread alone reads or changes the interface, and hands long work to the
//! thread of the call. See the lab UI host in `docs/specs/spec-mcp-delivery.md`.
mod activity;
mod capture;
mod layout;
mod measure;
mod playback;
mod server;
mod tools;

pub(crate) use capture::{Images, holds};

use super::pipes;
use crate::{app::Automation, document::Error};
use pert_ui::{ApplicationError, Capacity, InspectValue, Mailbox, Runtime, RuntimeError, UiSender};
use pert_ui_mcp::{HostKind, ToolGrants, ToolHost, ToolOptions, ToolSession};
use std::{sync::Arc, time::Duration};

/// The longest a request may take. Beside the longest wait it has room for the time
/// that pert-ui gives the window to answer.
const REPLY: Duration = ToolHost::MAX_WAIT.saturating_add(Duration::from_secs(25));
/// The largest reply. The list of tools needs a part of it. `ui_inspect` ends a page
/// after 24 KB, but a single component can have more.
const OUTPUT: usize = 128 * 1024;
/// How long input may stay held after the client's last step.
const HOLD: Duration = Duration::from_secs(60);
/// The client may look at the window and operate it.
const GRANTS: ToolGrants = ToolGrants::new().images(true).input(true);

/// Offers pert-ui's tools and Studio's own for whatever project the window shows.
fn offer(
    ui: &mut Runtime,
    app: &Automation,
    kind: HostKind,
    images: &Images,
) -> Result<ToolHost, RuntimeError> {
    let options = ToolOptions::new("Pertylizer Studio", kind)
        .grants(GRANTS)
        .hold_timeout(HOLD);
    let host = ToolHost::attach(ui, options)?;
    let shown = app.clone();
    host.set_application(move || {
        let revision = shown.revision().unwrap_or_else(|e| e.to_string());
        [("revision".into(), InspectValue::Text(revision))].into()
    });
    for tool in tools::all(app, images) {
        host.add_tool(tool).map_err(ApplicationError::new)?;
    }
    Ok(host)
}

/// Lets one client in. Once its session is closed, it causes no further effect.
fn admit(host: &ToolHost) -> Result<Arc<ToolSession>, RuntimeError> {
    let session = host.client().open_session(GRANTS);
    Ok(Arc::new(session.map_err(ApplicationError::new)?))
}

/// Tells the window that the client has left, which it does once.
struct Left;

/// Stops playback when the client has left. Everything else stays as it is.
fn farewell(ui: &Runtime, app: Automation) -> Result<Mailbox<Left>, RuntimeError> {
    ui.mailbox(Capacity::new(1)?, move |_: &mut Runtime, Left| {
        if let Err(error) = app.stop() {
            eprintln!("Studio UI MCP: could not stop playback. {error}");
        }
        Ok(())
    })
}

/// What ends with the connection, whoever closed it.
fn leave(session: Arc<ToolSession>, window: UiSender<Left>) -> impl FnOnce() + Send {
    move || {
        session.close();
        // Without a window there is no playback to stop.
        drop(window.send(Left));
    }
}

/// The window's end of the session. Dropping it ends the session.
pub(crate) struct Host {
    _tools: ToolHost,
    _left: Mailbox<Left>,
}

impl Host {
    /// Claims the inherited pipes and starts serving the mounted lab.
    pub(crate) fn start(
        ui: &mut Runtime,
        app: Automation,
        pipes: Pipes,
        images: Images,
    ) -> Result<Self, RuntimeError> {
        let host = offer(ui, &app, HostKind::Native, &images)?;
        let session = admit(&host)?;
        let left = farewell(ui, app)?;
        let server = server::Server::new(session.clone(), images);
        let leave = leave(session, left.sender());
        std::thread::Builder::new()
            .name("studio-ui-mcp".into())
            .spawn(move || {
                let session = pipes::Session::live(REPLY, OUTPUT, leave);
                if let Err(error) = pipes.0.serve(server, session) {
                    eprintln!("Studio UI MCP: {error}");
                }
                // The window stays open, but the client must see the end.
                if let Err(error) = pipes::hang_up() {
                    eprintln!("Studio UI MCP: could not close the pipes. {error}");
                }
            })
            .map_err(ApplicationError::new)?;
        Ok(Self {
            _tools: host,
            _left: left,
        })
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

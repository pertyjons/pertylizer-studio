//! The UI thread's half: offers the tools for whatever project the window shows.
use super::{Link, measure::Taken, tools};
use crate::app::Automation;
use pert_ui::{ApplicationError, InspectValue, Runtime, RuntimeError, WidgetId};
use pert_ui_mcp::{HostKind, ToolGrants, ToolHost, ToolOptions, ToolSession};
use std::time::Duration;
use tokio::sync::oneshot;

/// How long input may stay held after the client's last step.
const HOLD: Duration = Duration::from_secs(60);

pub(super) enum Command {
    /// Answers once the session fits what the window shows.
    Follow(oneshot::Sender<Result<(), RuntimeError>>),
    /// Stops playback after the client left.
    Disconnect,
}

pub(super) struct Window {
    app: Automation,
    kind: HostKind,
    taken: Taken,
    link: Link,
    /// What `_host` was attached to.
    root: WidgetId,
    _host: ToolHost,
    ended: bool,
}

impl Window {
    pub(super) fn open(
        ui: &mut Runtime,
        app: Automation,
        kind: HostKind,
        taken: &Taken,
    ) -> Result<(Self, Link), RuntimeError> {
        let root = app.root()?;
        let (host, session) = offer(ui, &root, &app, kind, taken)?;
        let link = Link::new(session);
        let window = Self {
            app,
            kind,
            taken: taken.clone(),
            link: link.clone(),
            root,
            _host: host,
            ended: false,
        };
        Ok((window, link))
    }

    pub(super) fn run(&mut self, ui: &mut Runtime, command: Command) {
        // A full queue can lose the disconnect, but not every command before it.
        if !self.link.held() && !self.ended {
            self.ended = true;
            if let Err(error) = self.app.stop() {
                eprintln!("Studio UI MCP: could not stop playback. {error}");
            }
        }
        if let Command::Follow(ready) = command {
            // The client may have gone meanwhile. Nothing is lost.
            drop(ready.send(self.follow(ui)));
        }
    }

    /// Opening a project replaces the whole interface, and pert-ui's tools can only
    /// reveal what is below the root they were attached to.
    fn follow(&mut self, ui: &mut Runtime) -> Result<(), RuntimeError> {
        let root = self.app.root()?;
        if root != self.root && self.link.held() {
            let (host, session) = offer(ui, &root, &self.app, self.kind, &self.taken)?;
            self.link.renew(session);
            self.root = root;
            self._host = host;
        }
        Ok(())
    }
}

fn offer(
    ui: &mut Runtime,
    root: &WidgetId,
    app: &Automation,
    kind: HostKind,
    taken: &Taken,
) -> Result<(ToolHost, ToolSession), RuntimeError> {
    let grants = ToolGrants::new().images(true).input(true);
    let options = ToolOptions::new("Pertylizer Studio", kind)
        .grants(grants)
        .hold_timeout(HOLD);
    let host = ToolHost::attach(ui, root, options)?;
    let shown = app.clone();
    host.set_application(move || {
        let revision = shown.revision().unwrap_or_else(|e| e.to_string());
        [("revision".into(), InspectValue::Text(revision))].into()
    });
    for tool in tools::all(app, taken) {
        host.add_tool(tool).map_err(ApplicationError::new)?;
    }
    let session = host
        .client()
        .open_session(grants)
        .map_err(ApplicationError::new)?;
    Ok((host, session))
}

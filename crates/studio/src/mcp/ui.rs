//! `--mcp-ui`: lets one local client inspect and operate a Studio lab window.
//!
//! The pump thread owns the pipes, the SDK thread decodes requests and encodes
//! images, and the UI thread alone reads or changes the interface. See the lab
//! UI host in `docs/specs/spec-mcp-delivery.md`.
mod activity;
mod capture;
mod check;
mod input;
mod inspect;
mod keys;
mod owner;
mod playback;
mod request;
mod server;

pub(crate) use capture::{Images, holds};

use super::pipes;
use crate::document::Error;
use owner::{Command, Owner};
use pert_ui::{Capacity, Mailbox, Runtime, RuntimeError};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// The longest a request may take. A capture alone may take five seconds.
const REPLY: Duration = Duration::from_secs(15);
/// The largest result text. The frame around it, its request ID and the
/// error form need the rest of the 16 KiB frame.
const RESULT: usize = 15 * 1024;

/// The bytes a result needs as text inside a JSON frame, with its escapes.
fn encoded(value: &Value) -> usize {
    Value::String(value.to_string()).to_string().len()
}

/// Whether the client may still cause effects. It never becomes true again.
#[derive(Clone)]
struct Lease(Arc<AtomicBool>);

impl Lease {
    fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
    fn revoke(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
    fn held(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Why a tool did not do what it was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Code {
    InvalidRequest,
    StaleTarget,
    TargetUnavailable,
    BlockedByDialog,
    StaleRevision,
    InputFailed,
    NotSettled,
    CaptureFailed,
    CaptureLimit,
    Unavailable,
}

impl Code {
    fn name(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::StaleTarget => "stale_target",
            Self::TargetUnavailable => "target_unavailable",
            Self::BlockedByDialog => "blocked_by_dialog",
            Self::StaleRevision => "stale_revision",
            Self::InputFailed => "input_failed",
            Self::NotSettled => "not_settled",
            Self::CaptureFailed => "capture_failed",
            Self::CaptureLimit => "capture_limit",
            Self::Unavailable => "unavailable",
        }
    }
}

/// A refusal with its code and an explanation for the client.
#[derive(Debug)]
struct Refusal {
    code: Code,
    message: String,
    /// What happened before the refusal, when that is not nothing.
    details: Option<Value>,
}

impl Refusal {
    fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }
    fn result(self) -> CallToolResult {
        // Causes can be long. The reply has to fit beside its details.
        let message: String = self.message.chars().take(400).collect();
        let mut body = json!({"code":self.code.name(),"message":message});
        if let Some(details) = self.details {
            body["details"] = details;
        }
        CallToolResult::error(vec![ContentBlock::text(body.to_string())])
    }
}

impl From<RuntimeError> for Refusal {
    fn from(error: RuntimeError) -> Self {
        Self::new(Code::Unavailable, error.to_string())
    }
}

type Reply = Result<Value, Refusal>;

/// The window's end of the session. Dropping it closes the queue.
pub(crate) struct Host {
    _commands: Mailbox<Command>,
}

impl Host {
    /// Claims the inherited pipes and starts serving the mounted lab.
    pub(crate) fn start(
        ui: &Runtime,
        app: crate::app::Automation,
        pipes: Pipes,
        images: Images,
    ) -> Result<Self, RuntimeError> {
        let lease = Lease::new();
        let (watch, expiry) = std::sync::mpsc::channel();
        let mut owner = Owner::new(app, lease.clone(), pipes::peer_present, watch);
        // One request at a time, one expiry and the final revocation.
        let mailbox = ui.mailbox(
            Capacity::new(4)?,
            move |ui: &mut Runtime, command: Command| {
                owner.run(ui, command);
                Ok(())
            },
        )?;
        let sender = mailbox.sender();
        let expire = mailbox.sender();
        std::thread::Builder::new()
            .name("studio-ui-hold".into())
            .spawn(move || owner::expire(&expiry, &expire))
            .map_err(pert_ui::ApplicationError::new)?;
        let server = server::Server::new(sender.clone(), lease.clone(), images);
        std::thread::Builder::new()
            .name("studio-ui-mcp".into())
            .spawn(move || {
                let session = pipes::Session::live(REPLY, move || {
                    lease.revoke();
                    // Only wakes the owner, which acts on the revoked lease. A
                    // full queue wakes it too, and a closed one has no window.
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

//! One request at a time. Only this pump owns framing and output custody.
//! The SDK runs separately and cannot prefetch a pipeline or block on stdout.
use crate::document::Error;
use rmcp::{
    RoleServer, ServerHandler, ServiceExt,
    model::{
        ClientJsonRpcMessage as Input, ClientRequest, GetMeta, ProtocolVersion, RequestId,
        ServerJsonRpcMessage as Output,
    },
    transport::Transport,
};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    pipe::fcntl_getpipe_size,
};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    os::fd::AsFd,
    sync::{
        OnceLock,
        mpsc::{SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{Receiver, channel};

const INPUT: usize = 64 * 1024;
const OUTPUT: usize = 16 * 1024;
const STALL: Duration = Duration::from_secs(5);

/// How long a session may take to answer, and what ends with it.
pub(super) struct Session {
    /// The longest a request may run before the connection closes.
    reply: Duration,
    /// The largest reply. A larger one is replaced by an error.
    output: usize,
    /// How often a hangup is looked for while a request runs.
    watch: Duration,
    /// Withdraws queued work. Runs once, before the worker is joined.
    revoke: Box<dyn FnOnce() + Send>,
}

impl Session {
    /// An immutable snapshot has no queued effect to withdraw.
    pub(super) fn snapshot() -> Self {
        Self {
            reply: STALL,
            output: OUTPUT,
            watch: STALL,
            revoke: Box::new(|| {}),
        }
    }

    /// A session whose requests change a live window.
    pub(super) fn live(
        reply: Duration,
        output: usize,
        revoke: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            reply,
            output,
            watch: Duration::from_millis(50),
            revoke: Box::new(revoke),
        }
    }
}

pub(super) struct Connection {
    input: BufReader<File>,
    output: File,
}

pub(super) fn peer_present() -> bool {
    let input = io::stdin();
    let output = io::stdout();
    let mut fds = [
        PollFd::new(&input, PollFlags::empty()),
        PollFd::new(&output, PollFlags::empty()),
    ];
    matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0))
}

/// Closes the inherited pipes of a process that lives on, so that the client
/// reads the end of the stream. Later use of either finds the null device.
pub(super) fn hang_up() -> io::Result<()> {
    let null = File::options().read(true).write(true).open("/dev/null")?;
    rustix::stdio::dup2_stdin(&null)?;
    Ok(rustix::stdio::dup2_stdout(&null)?)
}

fn prepare(fd: &impl AsFd) -> Result<(), Error> {
    if fcntl_getpipe_size(fd)? > 1 << 20 {
        return Err("Pipe exceeds the local MCP budget".into());
    }
    fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?;
    Ok(())
}

impl Connection {
    pub(super) fn claim() -> Result<Self, Error> {
        static CLAIM: OnceLock<()> = OnceLock::new();
        CLAIM
            .set(())
            .map_err(|()| "Local MCP connection already claimed")?;
        // Only anonymous pipes from the launcher. Reject redirected files,
        // terminals, named FIFOs and a loopback pair before opening a project.
        let input = std::fs::read_link("/proc/self/fd/0")?;
        let output = std::fs::read_link("/proc/self/fd/1")?;
        if input == output
            || ![input, output]
                .iter()
                .all(|p| p.as_os_str().as_encoded_bytes().starts_with(b"pipe:["))
        {
            return Err("Local MCP requires two independent anonymous pipes".into());
        }
        let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        prepare(&input)?;
        prepare(&output)?;
        Ok(Self {
            input: BufReader::with_capacity(4096, input),
            output,
        })
    }

    fn wait(
        &self,
        read: PollFlags,
        write: PollFlags,
        timeout: Option<Duration>,
    ) -> io::Result<bool> {
        let mut fds = [
            PollFd::new(self.input.get_ref(), read),
            PollFd::new(&self.output, write),
        ];
        let timeout = timeout
            .map(Timespec::try_from)
            .transpose()
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        poll(&mut fds, timeout.as_ref())?;
        Ok(fds.iter().all(|fd| {
            !fd.revents()
                .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL)
        }))
    }

    fn connected(&self) -> io::Result<bool> {
        self.wait(PollFlags::empty(), PollFlags::empty(), Some(Duration::ZERO))
    }

    fn frame(&mut self, line: &mut Vec<u8>) -> Result<bool, Error> {
        line.clear();
        loop {
            let remaining = INPUT - line.len();
            if remaining == 0 {
                return Err("Oversized local MCP frame".into());
            }
            match (&mut self.input)
                .take(u64::try_from(remaining)?)
                .read_until(b'\n', line)
            {
                Ok(0) => return Ok(false),
                Ok(_) if line.last() == Some(&b'\n') => return Ok(self.connected()?),
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if !self.wait(PollFlags::IN, PollFlags::empty(), None)? {
                        return Ok(false);
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn write(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        let mut deadline: Option<Instant> = None;
        while !bytes.is_empty() {
            if let Some(end) = deadline {
                let left = end
                    .checked_duration_since(Instant::now())
                    .ok_or("Local MCP output stalled")?;
                if !self.wait(PollFlags::empty(), PollFlags::OUT, Some(left))? {
                    return Err("MCP peer disconnected".into());
                }
                if Instant::now() >= end {
                    return Err("Local MCP output stalled".into());
                }
            }
            match self.output.write(bytes) {
                Ok(0) => return Err("Local MCP output closed".into()),
                Ok(sent) => bytes = &bytes[sent..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e.into()),
            }
            deadline.get_or_insert_with(|| Instant::now() + STALL);
        }
        Ok(())
    }

    /// Waits for the reply to the request in flight, looking for a hangup.
    fn answer(
        &self,
        results: &std::sync::mpsc::Receiver<Output>,
        session: &Session,
    ) -> Result<Output, Error> {
        use std::sync::mpsc::RecvTimeoutError::Timeout;
        let start = Instant::now();
        loop {
            let left = session.reply.saturating_sub(start.elapsed());
            match results.recv_timeout(left.min(session.watch)) {
                Ok(output) => return Ok(output),
                Err(Timeout) if start.elapsed() < session.reply => {
                    if !self.connected()? {
                        return Err("MCP peer disconnected".into());
                    }
                }
                Err(_) => return Err("Local MCP reply unavailable".into()),
            }
        }
    }

    pub(super) fn serve<S>(mut self, reader: S, session: Session) -> Result<(), Error>
    where
        S: ServerHandler,
    {
        let supported = reader.supported_protocol_versions();
        let (submit, requests) = channel(1);
        let (replies, results) = sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("v2-mcp-reader".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async move {
                    let service = match reader.serve(Bridge { requests, replies }).await {
                        Ok(service) => service,
                        Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => {
                            return Ok::<_, Error>(());
                        }
                        Err(_) => return Err("Local MCP initialization failed".into()),
                    };
                    if let rmcp::service::QuitReason::JoinError(error) = service.waiting().await? {
                        return Err(error.into());
                    }
                    Ok(())
                })
            })?;
        let mut totals = Totals::default();
        let mut line = Vec::with_capacity(INPUT);
        let pump = (|| -> Result<(), Error> {
            let mut active = false;
            while self.frame(&mut line)? {
                let Some((id, message)) = decode(&line)? else {
                    continue;
                };
                if !self.connected()? {
                    break;
                }
                let Input::Request(req) = &message else {
                    return Err("Expected request".into());
                };
                line.clear();
                totals.pending = true;
                let initialize = matches!(req.request, ClientRequest::InitializeRequest(_));
                if active && initialize {
                    let denied = Output::error(
                        rmcp::ErrorData::invalid_request("Session already initialized", None),
                        Some(id.clone()),
                    );
                    totals.deliver(&mut self, denied, id, session.output)?;
                    continue;
                }
                // rmcp commits an inline session before dispatch, even if the
                // first tool returns a protocol error. Probes do not commit.
                if !active
                    && !matches!(
                        req.request,
                        ClientRequest::PingRequest(_) | ClientRequest::DiscoverRequest(_)
                    )
                {
                    let meta = req.request.get_meta();
                    active = initialize
                        || (meta
                            .missing_required_keys(&ProtocolVersion::V_2026_07_28)
                            .is_empty()
                            && meta
                                .protocol_version()
                                .is_some_and(|v| supported.contains(&v)));
                }
                submit
                    .blocking_send(message)
                    .map_err(|_| "Local MCP service stopped")?;
                let output = self.answer(&results, &session)?;
                totals.deliver(&mut self, output, id, session.output)?;
            }
            Ok(())
        })();
        (session.revoke)();
        drop(submit);
        drop(results);
        let shutdown = worker
            .join()
            .unwrap_or_else(|_| Err("Local MCP worker failed".into()));
        let abandoned = !line.is_empty();
        let outcome = match (pump, shutdown) {
            (Err(primary), Err(worker)) => {
                Err(format!("{primary}. Worker shutdown failed: {worker}").into())
            }
            (pump, shutdown) => pump.and(shutdown),
        };
        if outcome.is_err() || totals.pending || abandoned {
            let summary = format!(
                "Local MCP closed. Delivered {}, refused {}, denied {}, stale or invalid {}, undelivered {}, abandoned staging {}",
                totals.delivered,
                totals.refused,
                totals.denied,
                totals.invalid,
                u8::from(totals.pending),
                u8::from(abandoned)
            );
            if let Err(error) = outcome {
                return Err(format!("{summary}. {error}").into());
            }
            writeln!(io::stderr(), "{summary}")?;
        }
        Ok(())
    }
}

// Only one request can be pending. A session whose requests have effects
// withdraws that one through `Session::revoke` after a disconnect.
#[derive(Default)]
struct Totals {
    pending: bool,
    delivered: u64,
    refused: u64,
    denied: u64,
    invalid: u64,
}

impl Totals {
    fn deliver(
        &mut self,
        connection: &mut Connection,
        output: Output,
        id: RequestId,
        limit: usize,
    ) -> Result<(), Error> {
        match &output {
            Output::Error(r) if r.error.message == "tool not found" => {
                self.denied = self.denied.saturating_add(1)
            }
            Output::Error(_) => self.refused = self.refused.saturating_add(1),
            Output::Response(r) => {
                if let rmcp::model::ServerResult::CallToolResult(tool) = &r.result
                    && tool.is_error == Some(true)
                {
                    // The lab UI host sends its body only as text.
                    let text = tool.content.first().and_then(|c| c.as_text());
                    let body = tool
                        .structured_content
                        .clone()
                        .or_else(|| serde_json::from_str(&text?.text).ok());
                    let error = body.as_ref().map(|v| v.get("error").unwrap_or(v));
                    // The lab host tells more about its own errors in `reason`.
                    let code =
                        error.and_then(|error| error.get("reason").or(error.get("code"))?.as_str());
                    if matches!(
                        code,
                        Some(
                            "invalid_cursor"
                                | "invalid_selection"
                                | "invalid_arguments"
                                | "expired_cursor"
                                | "expired_observation"
                                | "gone"
                        )
                    ) {
                        self.invalid = self.invalid.saturating_add(1);
                    } else {
                        self.refused = self.refused.saturating_add(1);
                    }
                }
            }
            _ => return Err("Unexpected server message".into()),
        }
        let bytes = encode(output, id, limit)?;
        if !connection.connected()? {
            return Err("MCP peer disconnected".into());
        }
        connection.write(&bytes)?;
        self.pending = false;
        self.delivered = self.delivered.saturating_add(1);
        Ok(())
    }
}

// Bound collection sizes before serde builds the SDK model. This conservative
// budget includes punctuation inside strings as well as structural bytes.
fn decode(line: &[u8]) -> Result<Option<(RequestId, Input)>, Error> {
    if line
        .iter()
        .filter(|b| matches!(b, b'[' | b'{' | b',' | b':'))
        .count()
        > 1024
    {
        return Err("Local MCP frame too complex".into());
    }
    let msg: Input = serde_json::from_slice(line).map_err(|_| "Invalid local MCP frame")?;
    match &msg {
        Input::Request(req) => {
            if matches!(&req.id, RequestId::String(s) if s.len()>128) {
                return Err("Local MCP request ID too long".into());
            }
            Ok(Some((req.id.clone(), msg)))
        }
        // There is no outstanding request between reads. No subscription,
        // progress handler or client-side operation needs notification delivery.
        Input::Notification(_) => Ok(None),
        _ => Err("Unexpected client reply".into()),
    }
}

fn encode(message: Output, id: RequestId, limit: usize) -> Result<Vec<u8>, Error> {
    let matches = match &message {
        Output::Response(r) => r.id == id,
        Output::Error(r) => r.id.as_ref() == Some(&id),
        _ => false,
    };
    if !matches {
        return Err("Unexpected local MCP outcome".into());
    }
    let mut bytes = vec![0; limit];
    let mut writer = io::Cursor::new(&mut bytes[..limit - 1]);
    if let Err(error) = serde_json::to_writer(&mut writer, &message) {
        if !error.is_io() {
            return Err(error.into());
        }
        writer.set_position(0);
        serde_json::to_writer(
            &mut writer,
            &Output::error(
                rmcp::ErrorData::internal_error("Reply exceeds local limit", None),
                Some(id),
            ),
        )?;
    }
    let size = usize::try_from(writer.position())?;
    bytes[size] = b'\n';
    bytes.truncate(size + 1);
    Ok(bytes)
}

struct Bridge {
    requests: Receiver<Input>,
    replies: SyncSender<Output>,
}

impl Transport<RoleServer> for Bridge {
    type Error = io::Error;
    fn send(&mut self, item: Output) -> impl Future<Output = io::Result<()>> + Send + 'static {
        std::future::ready(
            self.replies
                .try_send(item)
                .map_err(|_| io::ErrorKind::BrokenPipe.into()),
        )
    }
    async fn receive(&mut self) -> Option<Input> {
        self.requests.recv().await
    }
    async fn close(&mut self) -> io::Result<()> {
        self.requests.close();
        Ok(())
    }
}

#[cfg(test)]
mod tests;

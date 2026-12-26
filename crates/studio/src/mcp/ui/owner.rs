//! The UI thread's half: the only place that reads or changes the interface.
use super::{
    Code, Lease, Refusal, Reply, capture, input,
    inspect::{self, Issued},
    request::{Activity, Capture, Check, Input, Inspect},
};
use crate::app::Automation;
use pert_ui::{KeyCode, Runtime, RuntimeError, SendError, host::HostIntegration};
use std::{
    collections::BTreeSet,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender},
    time::{Duration, Instant},
};

/// How long input may stay held after the request that pressed it.
const HOLD: Duration = Duration::from_secs(60);

pub(super) enum Command {
    Activity(Activity, SyncSender<Reply>),
    Inspect(Inspect, SyncSender<Reply>),
    Input(Input, SyncSender<Reply>),
    /// An input request that could not be read. It ends held input too.
    Unreadable(String, SyncSender<Reply>),
    /// The time is when the client stops waiting.
    Capture(Capture, Instant, SyncSender<Result<capture::Shot, Refusal>>),
    /// Takes the audio that Analyze shows, for another thread to measure.
    Interval(SyncSender<Result<crate::app::Interval, Refusal>>),
    /// Reads how long the latest playback took to render.
    Playback(SyncSender<Reply>),
    /// Reads what the development checks found in the shown layout.
    Check(Check, SyncSender<Reply>),
    /// Wakes the owner after the lease was revoked.
    Disconnect,
    /// Reads the document revision after an image was taken.
    Revision(SyncSender<Reply>),
    /// The hold with this number has lasted long enough.
    Expire(u64),
}

/// Tells the timer when a numbered hold ends.
pub(super) type Hold = (u64, Instant);

pub(super) struct Owner {
    pub(super) app: Automation,
    pub(super) issued: Issued,
    /// Keys this session pressed and has not released.
    pub(super) held: BTreeSet<KeyCode>,
    activity: super::activity::Snapshot,
    lease: Lease,
    present: fn() -> bool,
    timer: Sender<Hold>,
    hold: u64,
    /// Whether a key was pressed when none was held, which starts a new hold.
    pub(super) fresh: bool,
    /// Input requests that changed the document, and those the end cut off.
    committed: u64,
    cancelled: u64,
    /// Whether the end of the session has been handled.
    ended: bool,
}

impl Owner {
    pub(super) fn new(
        app: Automation,
        lease: Lease,
        present: fn() -> bool,
        timer: Sender<Hold>,
    ) -> Self {
        Self {
            app,
            issued: Issued::default(),
            activity: super::activity::Snapshot::default(),
            held: BTreeSet::new(),
            lease,
            present,
            timer,
            hold: 0,
            fresh: false,
            committed: 0,
            cancelled: 0,
            ended: false,
        }
    }

    /// Whether the client may still cause an effect.
    pub(super) fn connected(&self) -> Result<(), Refusal> {
        if self.lease.held() && (self.present)() {
            return Ok(());
        }
        Err(Refusal::new(Code::Unavailable, "The client disconnected"))
    }

    pub(super) fn run(&mut self, ui: &mut Runtime, command: Command) {
        // A full queue can lose the disconnect, but not every command before it.
        let ending = !self.lease.held() && !self.ended;
        let input = matches!(command, Command::Input(..));
        if ending {
            self.ended = true;
            report("end input", self.abort(ui));
            report("stop playback", self.app.stop());
        }
        match command {
            Command::Activity(request, reply) => {
                let page = self.connected().and_then(|()| {
                    if request.offset == 0 {
                        self.activity = super::activity::Snapshot::new(self.app.activity()?);
                    }
                    self.activity.page(request.offset)
                });
                answer(&reply, page);
            }
            Command::Inspect(request, reply) => {
                answer(&reply, inspect::run(self, ui, &request));
            }
            Command::Input(request, reply) => {
                let before = self.app.revision().ok();
                let result = self.input(ui, &request);
                if self.app.revision().ok() != before {
                    self.committed = self.committed.saturating_add(1);
                }
                if matches!(&result, Err(refusal) if refusal.code == Code::Unavailable) {
                    self.cancelled = self.cancelled.saturating_add(1);
                }
                answer(&reply, result);
            }
            Command::Unreadable(cause, reply) => {
                report("end input", self.abort(ui));
                answer(&reply, Err(Refusal::new(Code::InvalidRequest, cause)));
            }
            Command::Capture(request, end, reply) => {
                answer(&reply, capture::request(self, ui, &request, end));
            }
            Command::Interval(reply) => {
                let shown = self.connected().and_then(|()| {
                    self.app.interval()?.ok_or_else(|| {
                        let message = "Analyze has no audio. Open it, then play something";
                        Refusal::new(Code::TargetUnavailable, message)
                    })
                });
                answer(&reply, shown);
            }
            Command::Check(request, reply) => {
                answer(&reply, super::check::run(self, ui, &request));
            }
            Command::Playback(reply) => {
                let read = self.connected().and_then(|()| {
                    let latest = self.app.playback()?;
                    latest.map(super::playback::describe).ok_or_else(|| {
                        let message = "Nothing has played. Start playback first";
                        Refusal::new(Code::TargetUnavailable, message)
                    })
                });
                answer(&reply, read);
            }
            Command::Revision(reply) => {
                answer(
                    &reply,
                    self.app.revision().map(Into::into).map_err(Into::into),
                );
            }
            Command::Expire(hold) if hold == self.hold && !self.held.is_empty() => {
                report("end held input", self.abort(ui));
            }
            Command::Expire(_) => {}
            // The revoked lease was handled above.
            Command::Disconnect => {}
        }
        // Tells the operator what remains, also for input that was still queued.
        if ending || (self.ended && input) {
            eprintln!(
                "Studio UI MCP: input requests that changed the document {}, cancelled {}",
                self.committed, self.cancelled
            );
        }
    }

    fn input(&mut self, ui: &mut Runtime, request: &Input) -> Reply {
        self.connected()?;
        // The person at the window, or a focus change, can have ended a hold.
        self.held.retain(|&code| ui.keyboard().is_pressed(code));
        self.fresh = false;
        let window = ui.current_window();
        let mut result = input::run(self, ui, request);
        // A native event selects its own window. Leave the selection as it was
        // unless the input closed that window.
        if ui.contains_window(&window)
            && let Err(error) = ui.select_window(&window)
        {
            result = Err(error.into());
        }
        if let Err(refusal) = &mut result {
            if let Err(error) = self.abort(ui) {
                refusal.message =
                    format!("{}. Input could not be released: {error}", refusal.message);
            }
        } else if self.fresh && !self.held.is_empty() {
            self.hold += 1;
            if self.timer.send((self.hold, Instant::now() + HOLD)).is_err() {
                self.abort(ui)?;
                return Err(Refusal::new(Code::Unavailable, "Held input has no timer"));
            }
        }
        result
    }

    /// Ends held input in every window as a cancellation, never as a release.
    fn abort(&mut self, ui: &mut Runtime) -> Result<(), RuntimeError> {
        self.held.clear();
        let window = ui.current_window();
        let mut first = Ok(());
        for each in ui.native_windows() {
            let ended = ui.select_window(&each).and_then(|()| ui.cancel_input());
            first = first.and(ended);
        }
        if ui.contains_window(&window) {
            first = first.and(ui.select_window(&window));
        }
        first = first.and(input::report_modifiers(ui));
        first.and(ui.flush_windows(ui.now()).map(drop))
    }
}

/// The client may have gone while the UI thread worked. Nothing is lost.
fn answer<T>(reply: &SyncSender<T>, result: T) {
    drop(reply.try_send(result));
}

fn report(action: &str, result: Result<(), RuntimeError>) {
    if let Err(error) = result {
        eprintln!("Studio UI MCP: could not {action}. {error}");
    }
}

/// Waits for holds to end. Returns when the window or the session is gone.
pub(super) fn expire(holds: &Receiver<Hold>, commands: &pert_ui::UiSender<Command>) {
    let mut next: Option<Hold> = None;
    loop {
        let hold = match next {
            None => holds.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some((_, end)) => holds.recv_timeout(end.saturating_duration_since(Instant::now())),
        };
        match (hold, next) {
            (Ok(hold), _) => next = Some(hold),
            (Err(RecvTimeoutError::Timeout), Some((number, _))) => {
                next = match commands.send(Command::Expire(number)) {
                    Ok(()) => None,
                    // The window is busy. Try again soon.
                    Err(SendError::Full(_)) => {
                        Some((number, Instant::now() + Duration::from_millis(50)))
                    }
                    Err(SendError::Closed(_)) => return,
                };
            }
            (Err(_), _) => return,
        }
    }
}

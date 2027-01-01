//! One ALSA input for this Studio session. Each connection owns its mailboxes.
mod linux;
mod monitor;
mod pedal;
pub(super) use monitor::Destination;
use pedal::Mode;
mod route;
use super::*;
use crate::app::Session;
use linux::{Port, Reader};
use perty_engine::midi_input::Midi1Input;
use std::time::Instant;

#[derive(Clone, Copy, Default)]
struct Counts {
    unsupported: u64,
    invalid: u64,
}

use perty_core::midi::MidiChannel;
use perty_render::owned_patch::jobs::CaptureSourceEvent;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Message {
    Key(Midi1Input),
    Control(MidiChannel, CaptureSourceEvent),
}

use perty_render::owned_patch::jobs::MidiExpression;
fn expression(event: CaptureSourceEvent) -> Option<MidiExpression> {
    if let CaptureSourceEvent::UnsupportedMidi {
        status,
        data1,
        data2,
    } = event
    {
        MidiExpression::from_bytes([status, data1, data2])
    } else {
        None
    }
}

type Pending = Arc<std::sync::Mutex<Option<Vec<MidiExpression>>>>;
struct Note {
    controls: Vec<MidiExpression>,
    pending: Option<Pending>,
    pedal: bool,
    monitored: Option<&'static str>,
    input: Message,
    at: Instant,
    counts: Counts,
}

struct Connection {
    port: Port,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    _notes: Mailbox<Note>,
    _fault: Mailbox<String>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            if worker.join().is_err() {
                eprintln!("MIDI input worker panicked");
            }
        }
    }
}

pub(in crate::app) struct Midi {
    connection: RefCell<Option<Connection>>,
    held: RefCell<route::Held>,
    status: Signal<String>,
    activity: Signal<String>,
}

impl Midi {
    pub(in crate::app) fn new(ui: &Runtime) -> Rc<Self> {
        Rc::new(Self {
            connection: RefCell::default(),
            held: RefCell::default(),
            status: ui.signal("MIDI input off".to_owned()),
            activity: ui.signal(String::new()),
        })
    }

    fn disconnect(&self, reason: String) -> Result<(), RuntimeError> {
        self.connection.take();
        self.held.borrow_mut().clear();
        self.activity.set(String::new())?;
        self.status.set(reason)
    }

    fn control(
        &self,
        channel: MidiChannel,
        event: CaptureSourceEvent,
        pending: Option<Pending>,
    ) -> Result<(), RuntimeError> {
        let message = pending.and_then(|pending| {
            pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        });
        if let Some(messages) = message {
            for message in messages {
                if !self.held.borrow_mut().expression(message) {
                    return self.disconnect("MIDI controller queue full · Reconnect".into());
                }
            }
            self.activity
                .set(format!("Ch {} · Controller", channel.as_u8()))?;
        }
        if let Some(mode) = Mode::from_event(event) {
            self.held.borrow_mut().mode(channel, mode);
            self.activity
                .set(format!("Ch {} · {mode}", channel.as_u8()))?;
        }
        Ok(())
    }

    fn connect(
        self: &Rc<Self>,
        ui: &Runtime,
        port: &Port,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + 'static,
    ) -> Result<(), RuntimeError> {
        if session()?.audition.taking() {
            return self
                .activity
                .set("Stop recording before changing MIDI input".into());
        }
        let reader = match Reader::open(port) {
            Ok(reader) => reader,
            Err(error) => {
                return self
                    .activity
                    .set(format!("Cannot open MIDI input · {error}"));
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let owner = Rc::downgrade(self);
        let session = Rc::new(session);
        let destination = session()?.audition.coordinator.midi.clone();
        let notes = ui.mailbox(Capacity::new(128)?, move |_, note: Note| {
            if !stopped.load(Ordering::Acquire)
                && let Some(midi) = owner.upgrade()
            {
                let current = session()?;
                if let Some(report) = note.monitored {
                    return midi.activity.set(report.into());
                }
                if note.at.elapsed() > std::time::Duration::from_secs(1) {
                    current.audition.midi_lost();
                    return midi.disconnect("MIDI delivery stalled · Reconnect".into());
                }
                let input = match note.input {
                    Message::Key(input) => input,
                    Message::Control(channel, event) => {
                        return midi.control(channel, event, note.pending);
                    }
                };
                let message =
                    midi.held
                        .borrow_mut()
                        .play(&current, input, note.pedal, &note.controls)?;
                let Some(message) = message else {
                    current.audition.midi_lost();
                    return midi.disconnect("MIDI key capacity exceeded · Reconnect".into());
                };
                let counts = note.counts;
                midi.activity.set(format!(
                    "Ch {} · {message} · {} ignored · {} invalid",
                    input.channel().as_u8(),
                    counts.unsupported,
                    counts.invalid
                ))?;
            }
            Ok(())
        })?;
        let owner = Rc::downgrade(self);
        let generation = stop.clone();
        let fault = ui.mailbox(Capacity::new(1)?, move |_, cause: String| {
            if let Some(midi) = owner.upgrade()
                && midi
                    .connection
                    .borrow()
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(&generation, &c.stop))
            {
                midi.disconnect(format!("{cause} · Reconnect"))?;
            }
            Ok(())
        })?;
        let events = notes.sender();
        let failure = fault.sender();
        let cancelled = stop.clone();
        let (activate, ready) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("studio-midi".into())
            .spawn(move || {
                // Only one reader may deliver to the loop, including during port changes.
                if ready.recv().is_err() {
                    return;
                }
                let mut monitor = monitor::Monitor::default();
                if let Err(reason) = reader.run(&cancelled, &events, &destination, &mut monitor) {
                    monitor.lost(&destination);
                    cancelled.store(true, Ordering::Release);
                    // Only one error per connection. A closed mailbox belongs to a retired input.
                    match failure.send(reason) {
                        Ok(())
                        | Err(pert_ui::SendError::Closed(_) | pert_ui::SendError::Full(_)) => {}
                    }
                }
                monitor.reset(&destination);
            })
            .map_err(pert_ui::ApplicationError::new)?;
        let connection = Connection {
            port: port.clone(),
            stop,
            worker: Some(worker),
            _notes: notes,
            _fault: fault,
        };
        if let Err(error) = self.disconnect(format!("Connected · {}", port.label)) {
            drop(activate);
            return Err(error);
        }
        if activate.send(()).is_err() {
            return self.status.set("MIDI reader could not start".into());
        }
        self.connection.replace(Some(connection));
        Ok(())
    }

    pub(in crate::app) fn controls(
        self: &Rc<Self>,
        ui: &Runtime,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + Clone + 'static,
    ) -> Result<Element, RuntimeError> {
        use pert_ui::{PickChoice, PickItem, QuickPick, QuickPickController};
        let picker = QuickPickController::new(ui);
        let open = picker.clone();
        let choices = Rc::new(RefCell::new(Vec::new()));
        let ports = choices.clone();
        let owner = self.clone();
        let active = session.clone();
        let refresh = Button::new("Connect MIDI…", move |_| {
            if active()?.audition.taking() {
                return owner
                    .activity
                    .set("Stop recording before changing MIDI input".into());
            }
            match linux::ports() {
                Ok(list) if list.is_empty() => owner.activity.set("No MIDI inputs found".into()),
                Ok(list) => {
                    let items = list
                        .iter()
                        .map(|p| PickItem::new(p.label.clone(), p.label.clone()))
                        .collect();
                    ports.replace(list);
                    open.open(items)
                }
                Err(error) => owner
                    .activity
                    .set(format!("Cannot list MIDI inputs · {error}")),
            }
        })
        .key("refresh-midi");
        let owner = self.clone();
        let current = session.clone();
        let pick = QuickPick::new(picker, refresh, move |cx, item| {
            if let Some(port) = choices
                .borrow()
                .iter()
                .find(|p| p.label == item.key)
                .cloned()
            {
                let owner = owner.clone();
                let session = current.clone();
                cx.defer(move |ui| owner.connect(ui, &port, session))?;
            }
            Ok(PickChoice::Done)
        })
        .name("MIDI input")
        .key("input");
        let owner = self.clone();
        let clear = self.clone();
        let active = session.clone();
        let reset = Button::new("Reset MIDI", move |cx| {
            let port = clear
                .connection
                .borrow()
                .as_ref()
                .map(|connection| connection.port.clone());
            if let Some(port) = port {
                let owner = clear.clone();
                let session = active.clone();
                cx.defer(move |ui| owner.connect(ui, &port, session))?;
            }
            Ok(())
        })
        .key("reset-midi");
        let off = Button::new("Disconnect", move |_| {
            if session()?.audition.taking() {
                return owner
                    .activity
                    .set("Stop recording before disconnecting MIDI".into());
            }
            owner.disconnect("MIDI input off".into())
        })
        .key("disconnect");
        Ok(Column::new([
            Row::new([pick, reset, off]).gap(6).key("ports"),
            Label::new(self.status.read_only()).key("connection"),
            Label::new(self.activity.read_only()).key("activity"),
        ])
        .gap(4)
        .key("midi"))
    }
}

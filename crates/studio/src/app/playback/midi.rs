//! One ALSA input for this Studio session. Each connection owns its mailboxes.
mod linux;
mod monitor;
mod pedal;
mod route;
use super::*;
use crate::app::Session;
use linux::{Port, Reader};
pub(super) use monitor::Destination;
use pedal::{Hold, Holds, Mode};
use perty_core::midi::MidiChannel;
use perty_project::{document::MidiChannelSelection, notes::NoteVelocity};
use perty_render::owned_patch::jobs::{CaptureSourceEvent, Controllers, MidiExpression};
use std::{
    sync::{Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default)]
struct Counts {
    unsupported: u64,
    invalid: u64,
}

/// A key press, or a release when there is no velocity.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyEdge {
    channel: MidiChannel,
    key: MidiNote,
    velocity: Option<NoteVelocity>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Message {
    Key(KeyEdge),
    Control(MidiChannel, CaptureSourceEvent),
}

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

/// What plays the keys, and the channels that it takes them from.
type Target = (Weak<Press>, MidiChannelSelection);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Controllers on their way to a preview. The reader adds to them until they are taken, so
/// a sweep does not fill the mailbox.
#[derive(Clone)]
struct Pending(Arc<Mutex<Option<Vec<MidiExpression>>>>);
impl Pending {
    fn new(message: MidiExpression) -> Self {
        Self(Arc::new(Mutex::new(Some(vec![message]))))
    }
    /// Returns false when they have been taken.
    fn merge(&self, message: MidiExpression) -> bool {
        let mut waiting = locked(&self.0);
        if let Some(batch) = waiting.as_mut() {
            sequence::merge(batch, message);
        }
        waiting.is_some()
    }
    fn take(&self) -> Option<Vec<MidiExpression>> {
        locked(&self.0).take()
    }
}

/// What the reader leaves to the user interface.
enum Delivery {
    /// The loop has the message, which only shows as activity.
    Report(&'static str),
    Key {
        edge: KeyEdge,
        pedal: bool,
        /// The controllers that a new preview starts with.
        controls: Vec<MidiExpression>,
    },
    Control {
        channel: MidiChannel,
        /// With whether the pedal is down after it.
        mode: Option<(Mode, bool)>,
        pending: Option<Pending>,
    },
}

struct Note {
    delivery: Delivery,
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
    ports: Signal<Vec<Port>>,
    /// The input that is connected.
    chosen: Signal<Option<Port>>,
    activity: Signal<String>,
}

impl Midi {
    pub(in crate::app) fn new(ui: &Runtime) -> Rc<Self> {
        Rc::new(Self {
            connection: RefCell::default(),
            held: RefCell::default(),
            ports: ui.signal(Vec::new()),
            chosen: ui.signal(None),
            activity: ui.signal(String::new()),
        })
    }

    fn disconnect(&self, reason: String) -> Result<(), RuntimeError> {
        self.connection.take();
        self.held.borrow_mut().clear();
        self.chosen.set(None)?;
        self.activity.set(reason)
    }

    /// Plays a message through a preview.
    fn receive(&self, session: &Session, note: Note) -> Result<(), RuntimeError> {
        let stalled = note.at.elapsed() > Duration::from_secs(1);
        match note.delivery {
            Delivery::Report(report) => self.activity.set(report.into()),
            _ if stalled => {
                session.audition.midi_lost();
                self.disconnect("MIDI delivery stalled · Choose the input again".into())
            }
            Delivery::Control {
                channel,
                mode,
                pending,
            } => self.control(channel, mode, pending),
            Delivery::Key {
                edge,
                pedal,
                controls,
            } => {
                let played = self
                    .held
                    .borrow_mut()
                    .play(session, edge, pedal, &controls)?;
                let Some(played) = played else {
                    session.audition.midi_lost();
                    return self
                        .disconnect("MIDI key capacity exceeded · Choose the input again".into());
                };
                self.activity.set(format!(
                    "Ch {} · {played} · {} ignored · {} invalid",
                    edge.channel.as_u8(),
                    note.counts.unsupported,
                    note.counts.invalid
                ))
            }
        }
    }

    fn control(
        &self,
        channel: MidiChannel,
        mode: Option<(Mode, bool)>,
        pending: Option<Pending>,
    ) -> Result<(), RuntimeError> {
        if let Some(messages) = pending.and_then(|pending| pending.take()) {
            for message in messages {
                if !self.held.borrow_mut().expression(message) {
                    return self
                        .disconnect("MIDI controller queue full · Choose the input again".into());
                }
            }
            self.activity
                .set(format!("Ch {} · Controller", channel.as_u8()))?;
        }
        if let Some((mode, pedal)) = mode {
            self.held.borrow_mut().mode(channel, mode, pedal);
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
        let current = session()?;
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
        let notes = ui.mailbox(Capacity::new(128)?, move |_, note: Note| {
            if !stopped.load(Ordering::Acquire)
                && let Some(midi) = owner.upgrade()
            {
                midi.receive(&*session()?, note)?;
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
                midi.disconnect(format!("{cause} · Choose the input again"))?;
            }
            Ok(())
        })?;
        let events = notes.sender();
        let failure = fault.sender();
        let cancelled = stop.clone();
        let destination = current.audition.coordinator.midi.clone();
        let (activate, ready) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("studio-midi".into())
            .spawn(move || {
                // Only one reader may deliver to the loop, including during port changes.
                if ready.recv().is_ok() {
                    read(reader, &cancelled, &events, &failure, &destination);
                }
            })
            .map_err(pert_ui::ApplicationError::new)?;
        let connection = Connection {
            port: port.clone(),
            stop,
            worker: Some(worker),
            _notes: notes,
            _fault: fault,
        };
        if let Err(error) = self.disconnect("Connected".into()) {
            drop(activate);
            return Err(error);
        }
        if activate.send(()).is_err() {
            return self.activity.set("MIDI reader could not start".into());
        }
        self.connection.replace(Some(connection));
        Ok(())
    }

    /// Lists the inputs that can be chosen now.
    pub(in crate::app) fn refresh(&self) -> Result<(), RuntimeError> {
        match linux::ports() {
            Ok(list) => self.ports.set(list),
            Err(error) => self
                .activity
                .set(format!("Cannot list MIDI inputs · {error}")),
        }
    }

    /// Connects what the user chose. The choice then shows what is connected.
    fn choose(
        self: &Rc<Self>,
        ui: &Runtime,
        port: Option<&Port>,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + 'static,
    ) -> Result<(), RuntimeError> {
        if session()?.audition.taking() {
            self.activity
                .set("Stop recording before changing MIDI input".into())?;
        } else if let Some(port) = port {
            self.connect(ui, port, session)?;
        } else {
            self.disconnect(String::new())?;
        }
        let connected = self.connection.borrow().as_ref().map(|c| c.port.clone());
        self.chosen.set(connected)
    }

    pub(in crate::app) fn controls(
        self: &Rc<Self>,
        ui: &Runtime,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + Clone + 'static,
    ) -> Result<Element, RuntimeError> {
        use crate::components::panels;
        use pert_ui::{Choice, Property, PropertyGrid, Select};
        self.refresh()?;
        let choices = self.ports.map(|ports| {
            std::iter::once(Choice::new(None, "None"))
                .chain(ports.iter().map(|p| Choice::new(Some(p.clone()), &p.label)))
                .collect::<Vec<_>>()
        })?;
        let (owner, current) = (self.clone(), session.clone());
        let input = Select::bound(ui, self.chosen.clone(), choices).on_change(move |cx, port| {
            let (owner, port, session) = (owner.clone(), port.clone(), current.clone());
            cx.defer(move |ui| owner.choose(ui, port.as_ref(), session))?;
            Ok(())
        });
        let owner = self.clone();
        let refresh = Button::new("Refresh inputs", move |_| owner.refresh());
        let owner = self.clone();
        let reset = Button::new("Reset MIDI", move |cx| {
            let (owner, session) = (owner.clone(), session.clone());
            cx.defer(move |ui| {
                let port = owner.chosen.get()?;
                owner.choose(ui, port.as_ref(), session)
            })?;
            Ok(())
        })
        .enabled(self.chosen.map(Option::is_some)?);
        Ok(panels::titled(
            "midi",
            "MIDI input",
            [
                PropertyGrid::new([Property::new("input", "Input", input.key("midi-input"))])
                    .resizable(false)
                    .persist(false)
                    .key("ports"),
                panels::note("midi-activity", &self.activity.read_only())?,
                Row::new([refresh.key("refresh-midi"), reset.key("reset-midi")])
                    .gap(6)
                    .key("midi-actions"),
            ],
        ))
    }
}

/// Reads one connection until it is cancelled or lost, and releases what it holds.
fn read(
    reader: Reader,
    cancelled: &AtomicBool,
    events: &pert_ui::UiSender<Note>,
    failure: &pert_ui::UiSender<String>,
    destination: &Destination,
) {
    let mut monitor = monitor::Monitor::default();
    if let Err(reason) = reader.run(cancelled, events, destination, &mut monitor) {
        monitor.lost(destination);
        cancelled.store(true, Ordering::Release);
        // Only one error per connection. A closed mailbox belongs to a retired input.
        match failure.send(reason) {
            Ok(()) | Err(pert_ui::SendError::Closed(_) | pert_ui::SendError::Full(_)) => {}
        }
    }
    monitor.reset(destination);
}

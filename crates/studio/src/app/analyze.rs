//! Document-local observation. Only the analysis worker owns the telemetry reader.
mod arming;
use crate::components::status::Message;
use arming::{Arming, Choice};
mod capture;
mod detail;
mod display;
mod measure;
#[cfg(target_os = "linux")]
pub(crate) use measure::{Interval, STEPS};
pub(super) mod monitor;
mod plots;
mod readings;
mod render;
mod sources;
mod traces;
pub(super) use render::Excerpt;
#[cfg(test)]
pub(super) mod tests;

use capture::Feed;
pub(super) use capture::{Clock, Replacement};
use pert_ui::{Capacity, Mailbox, SendError, UiSender, prelude::*};
use perty_core::units::DeviceSampleRate;
use perty_engine::quantities::TapCount;
use perty_engine::time::FrameCount;
use perty_render::{
    analysis::*,
    owned_patch::jobs::{LiveObservationHub, ObservationTarget, audition::Audition},
    viz::*,
};
use sources::{Source, Sources};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};

fn residual(b: [f32; 2], a: [f32; 2]) -> [f32; 2] {
    [b[0] - a[0], b[1] - a[1]]
}

type Error = Box<dyn std::error::Error>;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Channel {
    Left,
    Right,
    #[default]
    Mid,
    Side,
}

impl Channel {
    fn value(self, [l, r]: [f32; 2]) -> f32 {
        match self {
            Self::Left => l,
            Self::Right => r,
            Self::Mid => (l + r) * 0.5,
            Self::Side => (l - r) * 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Position {
    Start,
    Middle,
    #[default]
    End,
}

#[derive(Default)]
struct Settings {
    range: Option<std::ops::Range<usize>>,
    pinned_range: Option<std::ops::Range<usize>>,
    frozen: Option<Arc<Clip>>,
    reference: Option<Arc<Clip>>,
    pinned: Position,
    pinned_channel: Channel,
    channel: Channel,
    delta: bool,
    position: Position,
}

#[derive(Clone, Debug, PartialEq)]
struct SourceId {
    capture: Option<(
        perty_engine::plan::PlanId,
        perty_engine::observe::ObservationGeneration,
    )>,
    target: ObservationTarget,
    key: Option<perty_core::midi::MidiNote>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Live,
    Release,
    Held,
    Interrupted,
    Limited,
    Silent,
    Render,
}
/// Where rendered bars are in the arrangement.
#[derive(Debug, PartialEq)]
pub(super) struct Song {
    /// The first bar, counted from 1.
    first: u32,
    /// The frame where each bar starts in the capture.
    starts: Vec<usize>,
}
pub(super) struct Clip {
    song: Option<Song>,
    loop_range: Option<(FrameCount, FrameCount)>,
    sample_revision: Option<perty_project::authoring::revision::ProjectRevision>,
    sample: Option<crate::app::samples::AnalysisSource>,
    mono: bool,
    receipt: Option<render::Receipt>,
    label: String,
    rate: DeviceSampleRate,
    samples: Vec<[f32; 2]>,
    state: Phase,
    source: Option<SourceId>,
    missed: FrameCount,
    truncated: bool,
}

#[derive(Default)]
struct View {
    status_target: Option<ObservationTarget>,
    position: Position,
    channel: Channel,
    inspection: Option<detail::Selection>,
    reference: Option<Arc<Clip>>,
    clip: Option<Arc<Clip>>,
    status: String,
    scenes: Vec<VizScene>,
    details: String,
    has_reference: bool,
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "only automation reads it")
    )]
    against: Option<Arc<detail::Selection>>,
    sources: Arc<[Source]>,
    /// The source that live audio comes from, or will.
    listening: Option<ObservationTarget>,
}

#[derive(Clone)]
struct Frame(Arc<View>);
impl PartialEq for Frame {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

pub(super) struct Editor {
    panels: pert_ui::ToolWindowController,
    modes: std::cell::RefCell<std::collections::BTreeMap<ObservationTarget, Signal<bool>>>,
    arming: Arming,
    sources: Sources,
    detail: detail::Inspector,
    opened: std::rc::Rc<std::cell::Cell<bool>>,
    enabled: Arc<AtomicBool>,
    frame: Signal<Frame>,
    actions: SyncSender<Action>,
    jobs: render::Jobs,
    pub(super) revision: Signal<Option<perty_project::authoring::revision::ProjectRevision>>,
    message: crate::console::EditorStatus,
    _updates: Mailbox<()>,
}

#[derive(Clone)]
pub(super) struct Input {
    arming: Arming,
    pending: Arc<Mutex<Option<Result<Feed, String>>>>,
    enabled: Arc<AtomicBool>,
    thread: Arc<std::sync::OnceLock<std::thread::Thread>>,
}

enum Action {
    Inspect(Excerpt),
    Load(Arc<Clip>, Arc<AtomicBool>),
    Freeze(Option<Arc<Clip>>),
    Pin(Frame),
    Channel(Channel),
    Delta,
    Target,

    At(Position),
}

struct Worker {
    input: Input,
    actions: Receiver<Action>,
    updates: UiSender<()>,
    latest: Arc<Mutex<Option<Frame>>>,
    settings: Settings,
}

impl Editor {
    pub(super) fn new(
        ui: &Runtime,
        console: &crate::console::Console,
    ) -> Result<(Self, Input), RuntimeError> {
        let frame = ui.signal(Frame(Arc::new(View {
            status: "Live · Play a key to inspect the instrument channel".into(),
            ..View::default()
        })));
        let (detail, mut request) = detail::Inspector::new(ui)?;
        let sources = Sources::new(ui)?;
        let tree = sources.clone();
        let latest = Arc::new(Mutex::new(None::<Frame>));
        let out = frame.clone();
        let slot = latest.clone();
        let updates = ui.mailbox(Capacity::new(1)?, move |_, ()| {
            let pending = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(next) = pending {
                tree.show(&next.0)?;
                request(&next)?;
                out.set(next)?;
            }
            Ok(())
        })?;
        let (actions, rx) = mpsc::sync_channel(16);
        let input = Input {
            arming: Arming::default(),
            pending: Arc::default(),
            enabled: Arc::default(),
            thread: Arc::default(),
        };
        let message =
            crate::console::EditorStatus::new(ui, Some(console), crate::console::Source::Audio);
        let jobs = render::Jobs::new(ui, actions.clone(), message.clone())?;
        let worker = Worker {
            input: input.clone(),
            actions: rx,
            updates: updates.sender(),
            latest,
            settings: Settings::default(),
        };
        std::thread::Builder::new()
            .name("studio-analysis".into())
            .spawn(move || worker.run())
            .map_err(pert_ui::ApplicationError::new)?;
        Ok((
            Self {
                panels: pert_ui::ToolWindowController::new(),
                arming: input.arming.clone(),
                sources,
                modes: Default::default(),
                detail,
                opened: Default::default(),
                enabled: input.enabled.clone(),
                frame,
                actions,
                jobs,
                revision: ui.signal(None),
                message,
                _updates: updates,
            },
            input,
        ))
    }
}

impl Editor {
    /// Follows the project from when it is opened.
    pub(super) fn changed(
        &self,
        snapshot: &perty_project::authoring::revision::ProjectSnapshot,
    ) -> Result<(), RuntimeError> {
        self.sources.follow(snapshot);
        self.revision.set(Some(snapshot.revision()))
    }
}

fn is_probe(target: &ObservationTarget) -> bool {
    matches!(
        target,
        ObservationTarget::VoiceObserverNode { .. }
            | ObservationTarget::ObserverNode { .. }
            | ObservationTarget::InstrumentVoiceOutput { .. }
    )
}

/// Whether a target is a control signal, whose values are not heard.
fn is_control(target: &ObservationTarget) -> bool {
    matches!(target, ObservationTarget::ModGridSignal { .. })
}

impl Clip {
    fn control(&self) -> bool {
        self.source.as_ref().is_some_and(|s| is_control(&s.target))
    }
}

impl Worker {
    fn publish(&self, view: View) {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(Frame(Arc::new(view)));
        match self.updates.send(()) {
            Ok(()) | Err(SendError::Full(())) => {} // A queued wake reads the newest frame.
            Err(SendError::Closed(())) => {}        // Document closed.
        }
    }

    /// The chosen source, or the one that playback starts with. That stays after its end.
    fn listening(
        &self,
        active: Option<&Feed>,
        before: Option<ObservationTarget>,
    ) -> Option<ObservationTarget> {
        match (self.input.arming.current(), active) {
            (Choice::Rewired(_), _) => None,
            (Choice::Selected(target), Some(feed)) if !feed.accepts(&target) => {
                Some(feed.target.clone())
            }
            (Choice::Selected(target), _) => Some((*target).clone()),
            (Choice::Automatic, Some(feed)) => feed.lost.is_none().then(|| feed.target.clone()),
            (Choice::Automatic, None) => before,
        }
    }

    fn run(mut self) {
        self.input.thread.get_or_init(std::thread::current);
        let mut active: Option<Feed> = None;
        let mut sources: Arc<[_]> = Arc::default();
        let mut listening = None;
        let mut live = None;
        let mut wait_for_plan = false;
        let mut status_target = None;
        let mut status = String::from("Waiting for audio");
        let mut last = Instant::now();
        let mut dirty = false;
        while !self.updates.is_closed() {
            let pending = self
                .input
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(next) = pending {
                wait_for_plan = false;
                live = None;
                if self.settings.frozen.is_none() {
                    self.settings.position = Position::End;
                }
                sources = Arc::default();
                active = match next {
                    Ok(feed) => {
                        sources = feed.sources().into();
                        status_target = feed.status_target.clone();
                        status = feed
                            .lost
                            .clone()
                            .unwrap_or_else(|| format!("Waiting · {}", feed.label));
                        Some(feed)
                    }
                    Err(reason) => {
                        status_target = None;
                        status = reason;
                        None
                    }
                };
                dirty = true;
            }
            if let Some(feed) = &mut active {
                match feed.reconcile() {
                    Ok(true) => {
                        sources = feed.sources().into();
                        feed.clear_lost(&self.input.arming, Choice::Rewired);
                        live = None;
                        dirty = true;
                        if wait_for_plan {
                            match self.input.arming.current() {
                                Choice::Selected(target) if feed.available(&target) => {
                                    feed.arm(&self.input.arming, target);
                                    wait_for_plan = false;
                                }
                                Choice::Selected(target) => {
                                    status_target = Some((*target).clone());
                                }
                                Choice::Rewired(target) => {
                                    status_target = Some((*target).clone());
                                    status = "Patch changed · select the source again".into();
                                }
                                Choice::Automatic => {
                                    wait_for_plan = false;
                                }
                            }
                        }
                        if !wait_for_plan {
                            status_target = feed.status_target.clone();
                            status = feed
                                .lost
                                .clone()
                                .unwrap_or_else(|| format!("Resuming · {}", feed.label));
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        active = None;
                        sources = Arc::default();
                        live = None;
                        dirty = true;
                        status = e.to_string();
                    }
                }
            }
            if let Some(feed) = &mut active {
                let ended = feed.poll();
                if ended || last.elapsed() >= Duration::from_millis(33) {
                    live = if wait_for_plan {
                        None
                    } else {
                        feed.clip(ended)
                    };
                    if ended && !wait_for_plan && live.is_none() && feed.lost.is_none() {
                        status = format!("No signal · {}", feed.label);
                    }
                    last = Instant::now();
                    dirty |= self.settings.frozen.is_none();
                    if ended {
                        active = None;
                    }
                }
            }
            while let Ok(action) = self.actions.try_recv() {
                match action {
                    Action::Inspect(excerpt) => {
                        self.settings.range = Some(excerpt.bounds);
                        self.settings.frozen = Some(excerpt.clip);
                        self.settings.position = Position::Start;
                    }
                    Action::Load(clip, token) => {
                        if token.load(Ordering::Acquire) {
                            continue;
                        }
                        self.settings.frozen = Some(clip);
                        self.settings.range = None;
                        self.settings.position = Position::Start;
                    }
                    Action::Freeze(clip) => {
                        if !self
                            .settings
                            .frozen
                            .as_ref()
                            .zip(clip.as_ref())
                            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                        {
                            self.settings.range = None;
                        }
                        self.settings.frozen = clip;
                        if self.settings.frozen.is_none() {
                            self.settings.position = Position::End;
                        }
                    }
                    Action::Pin(frame) => {
                        self.settings.reference = frame.0.clip.clone();
                        self.settings.pinned_range =
                            frame.0.inspection.as_ref().map(|s| s.bounds.clone());
                        self.settings.pinned = frame.0.position;
                        self.settings.pinned_channel = frame.0.channel;
                    }
                    Action::Target => {
                        let Choice::Selected(target) = self.input.arming.current() else {
                            continue;
                        };
                        if active.as_ref().is_some_and(|feed| !feed.accepts(&target)) {
                            continue;
                        }
                        self.settings.frozen = None;
                        self.settings.range = None;
                        self.settings.position = Position::End;
                        if live
                            .as_ref()
                            .and_then(|clip| clip.source.as_ref())
                            .is_none_or(|s| s.target != *target)
                        {
                            live = None;
                        }
                        status_target = Some((*target).clone());
                        status = if let Some(feed) = &mut active {
                            // A card can belong to another instrument or a newer patch.
                            // Leave its selection armed for the next prepared feed.
                            wait_for_plan = !feed.available(&target);
                            if wait_for_plan {
                                status = "Source armed · start its instrument or restart playback"
                                    .into();
                                dirty = true;
                                continue;
                            }
                            feed.arm(&self.input.arming, target);
                            feed.lost
                                .clone()
                                .unwrap_or_else(|| format!("Waiting · {}", feed.label))
                        } else {
                            "Source armed · start playback or play a key".into()
                        };
                    }
                    Action::Channel(c) => self.settings.channel = c,
                    Action::Delta => self.settings.delta = !self.settings.delta,
                    Action::At(at) => self.settings.position = at,
                }
                dirty = true;
            }
            if dirty {
                let clip = self.settings.frozen.clone().or_else(|| live.clone());
                let mut view = match clip {
                    Some(c) => plots::build(c, &self.settings).unwrap_or_else(|e| View {
                        status: e.to_string(),
                        ..View::default()
                    }),
                    None => View {
                        status_target: status_target.clone(),
                        status: status.clone(),
                        ..View::default()
                    },
                };
                listening = self.listening(active.as_ref(), listening);
                view.listening = listening.clone();
                view.sources = sources.clone();
                view.reference = self.settings.reference.clone();
                self.publish(view);
                dirty = false;
            }
            std::thread::park_timeout(Duration::from_millis(if active.is_some() { 3 } else { 30 }));
        }
    }
}

//! Cold preview worker only. The device callback continues to consume stereo frames.
use super::super::phrase::Bar;
use super::capture::{Active, Arm};
use perty_core::midi::MidiNote;
use perty_engine::time::{FrameCount, SampleTime};
use perty_project::notes::{ClipTick, NoteVelocity};
use perty_project::{
    authoring::{
        presentation::{node_title, note_grid},
        revision::{ProjectRevision, ProjectSnapshot},
    },
    identity::PatternId,
    note_grid::NoteGridConfig,
    note_script::NoteScriptDiagnostic,
};
use perty_render::owned_patch::jobs::settings::take_settings;
use perty_render::owned_patch::jobs::{JobError, JobStage};
use perty_render::owned_patch::jobs::{
    MonitorDispatchOutcome, OverlayNote, OverlayTakeId, PatternLoopPlayback,
    PatternPlaybackDiagnostic, PatternUpdateOutcome, PatternUpdateReport, RenderDeadlineCheck,
};
use perty_script::span::LineCol;
mod input;
pub(super) use input::{Heard, Played};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Notes of a take that sound with the loop before they are applied.
pub(super) type Layer = Arc<Vec<OverlayNote>>;

#[derive(Clone)]
struct Next {
    bar: Arc<Bar>,
    revision: ProjectRevision,
    layer: Option<Layer>,
    /// This revision contains the notes that the layer had.
    applied: bool,
}

/// A request to record that the worker has not taken yet.
#[derive(Default)]
struct Waiting {
    /// Boxed, so that a loop is not much larger than the other gestures.
    arm: Option<Box<Arm>>,
    /// Why no request can be taken any more, once the worker has let go of the loop.
    closed: Option<&'static str>,
}

pub(super) struct Sequence {
    id: PatternId,
    pub(super) monitor: Keys,
    #[cfg(target_os = "linux")]
    pub frozen_channel: Mutex<Option<perty_project::document::MidiChannelSelection>>,
    pub played: Played,
    seek: Mutex<Option<perty_project::notes::ClipTick>>,
    next: Mutex<Next>,
    /// The next revision contains the notes of the layer.
    settling: AtomicBool,
    arm: Mutex<Waiting>,
    /// From the request to record until the take has ended.
    taking: AtomicBool,
    pub click: Arc<AtomicBool>,
}
impl Sequence {
    pub fn new(
        bar: Bar,
        revision: ProjectRevision,
        layer: Option<Layer>,
        click: Arc<AtomicBool>,
    ) -> Self {
        Self {
            id: bar.id,
            monitor: Default::default(),
            #[cfg(target_os = "linux")]
            frozen_channel: Default::default(),
            played: Played::default(),
            seek: Default::default(),
            next: Mutex::new(Next {
                bar: Arc::new(bar),
                revision,
                layer,
                applied: false,
            }),
            settling: AtomicBool::new(false),
            arm: Mutex::default(),
            taking: AtomicBool::new(false),
            click,
        }
    }

    /// Asks the worker to record. The request waits until the loop sounds.
    pub fn arm(&self, arm: Arm) -> Result<(), JobError> {
        self.taking.store(true, Ordering::Release);
        #[cfg(any(test, target_os = "linux"))]
        self.monitor.reset_expression();
        let mut waiting = self.arm.lock().map_err(|_| JobError::Poisoned)?;
        if let Some(reason) = waiting.closed {
            drop(waiting);
            arm.handoff.refuse(reason);
        } else {
            waiting.arm = Some(Box::new(arm));
        }
        Ok(())
    }
    pub fn is_taking(&self) -> bool {
        self.taking.load(Ordering::Acquire)
    }
    /// The take has ended, so the pattern can have any notes again.
    pub fn recorded(&self) {
        self.taking.store(false, Ordering::Release);
    }
    /// Ends the recording. The loop plays on. A request that still waits is
    /// withdrawn, because the worker may never take it.
    pub fn disarm(&self) {
        // The worker begins a take under the lock of the keys. A request that is gone by
        // now has either begun or was withdrawn here.
        self.withdraw("Recording cancelled before the loop started", false);
        self.monitor.stop_recording();
    }
    /// The worker lets go of the loop, so a waiting request ends with `reason`.
    pub fn close(&self, reason: &'static str) {
        self.withdraw(reason, true);
    }
    fn withdraw(&self, reason: &'static str, close: bool) {
        let mut waiting = (self.arm.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        if close {
            waiting.closed = Some(reason);
        }
        let arm = waiting.arm.take();
        drop(waiting);
        if let Some(arm) = arm {
            arm.handoff.refuse(reason);
        }
    }
    /// Begins a take, with what waited before it. Those steps do not belong to the take.
    /// A seek that still waits comes first, since a take drops it.
    pub fn take_arm(&self) -> Result<Option<(Arm, Vec<Step>, bool)>, JobError> {
        let mut queue = self.monitor.0.lock().map_err(|_| JobError::Poisoned)?;
        let mut waiting = self.arm.lock().map_err(|_| JobError::Poisoned)?;
        // Read under the lock of the request, so a seek made before it is always seen.
        if self.seek.lock().map_err(|_| JobError::Poisoned)?.is_some() {
            return Ok(None);
        }
        Ok(waiting.arm.take().map(|arm| {
            queue.recording = true;
            (*arm, std::mem::take(&mut queue.steps), queue.sustain)
        }))
    }

    /// Takes what waits for the worker, and counts it.
    #[cfg(test)]
    pub fn drain(&self) -> Result<usize, JobError> {
        Ok(self.monitor.take()?.len())
    }

    pub fn layer(&self, layer: Option<Layer>) -> Result<(), JobError> {
        let mut next = self.next.lock().map_err(|_| JobError::Poisoned)?;
        next.applied &= layer.is_none();
        next.layer = layer;
        Ok(())
    }
    /// Whether the next note update replaces the layer, so no note sounds twice.
    pub fn settle(&self, on: bool) {
        self.settling.store(on, Ordering::Release);
    }

    pub fn seek(&self, at: perty_project::notes::ClipTick) -> Result<(), JobError> {
        *self.seek.lock().map_err(|_| JobError::Poisoned)? = Some(at);
        Ok(())
    }
    pub fn id(&self) -> PatternId {
        self.id
    }
    pub fn pending(&self, revision: ProjectRevision) -> Result<bool, JobError> {
        Ok(self.next.lock().map_err(|_| JobError::Poisoned)?.revision != revision)
    }

    // Accept note edits, Note Grid edits, settings, lane hints and new identities. Keep
    // transport changes out.
    pub fn update(
        &self,
        before: &ProjectSnapshot,
        after: &ProjectSnapshot,
    ) -> Result<(), &'static str> {
        if before.revision().instance() != after.revision().instance()
            || !before
                .assets()
                .iter()
                .map(|a| (a.id(), a.encoding()))
                .eq(after.assets().iter().map(|a| (a.id(), a.encoding())))
        {
            return Err("Document or assets changed");
        }
        let bar = if self.is_taking() {
            Bar::recordable(after, self.id)?
        } else {
            Bar::read(after, self.id)?
        };
        let mut prior = before.document().candidate();
        let data = after.document().data();
        take_settings(&mut prior, data);
        // Which Note Grids other patterns use does not concern this loop.
        for (old, new) in prior.patterns.iter_mut().zip(&data.patterns) {
            if old.id == new.id && old.id != self.id {
                old.note_graph = new.note_graph;
                for (old, new) in old.notes.iter_mut().zip(&new.notes) {
                    if old.id == new.id {
                        old.note_graph = new.note_graph;
                    }
                }
            }
        }
        let Some(old) = prior.patterns.iter_mut().find(|p| p.id == self.id) else {
            return Err("Playing pattern missing");
        };
        let Some(new) = data.patterns.iter().find(|p| p.id == self.id) else {
            return Err("Playing pattern removed");
        };
        if old.length != new.length {
            return Err("Playing pattern length changed");
        }
        old.notes.clone_from(&new.notes);
        old.note_order.clone_from(&new.note_order);
        old.note_graph = new.note_graph;
        prior.seed = data.seed;
        // Core leaves the notes alone when the pattern does not use the changed grid.
        prior.note_graphs.clone_from(&data.note_graphs);
        if &prior != data {
            return Err("Project changed outside the playing notes");
        }
        let Ok(mut next) = self.next.lock() else {
            return Err("Loop update lock poisoned");
        };
        next.bar = Arc::new(bar);
        next.revision = after.revision();
        // It stays until the worker has seen it, also when more changes come before that.
        let settled = self.settling.swap(false, Ordering::AcqRel);
        next.applied |= settled;
        // The layer sounds beside plain notes only, so it leaves with the first other one.
        if settled || Bar::recordable(after, self.id).is_err() {
            next.layer = None;
        }
        Ok(())
    }
}

const MONITOR_CAPACITY: usize = 128;

/// Why a take ends when it has recorded its last pass.
pub(super) const PASSES_USED: &str = "All passes are used. Recording stopped";

/// One concurrent physical press. Reuse its slot only after key-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(super) struct MidiLane(u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(super) struct MidiSlot(MidiLane, perty_core::midi::MidiChannel);
impl MidiSlot {
    pub const fn channel(self) -> perty_core::midi::MidiChannel {
        self.1
    }
    pub const fn with_channel(self, ch: perty_core::midi::MidiChannel) -> Self {
        Self(self.0, ch)
    }
    pub const fn source(self) -> MidiLane {
        self.0
    }
}

#[cfg(any(test, target_os = "linux"))]
impl MidiSlot {
    pub const fn preview(channel: perty_core::midi::MidiChannel) -> Self {
        Self(MidiLane(0), channel)
    }
    pub fn available(mut used: impl FnMut(Self) -> bool) -> Option<Self> {
        (0..=u8::MAX)
            .take(MONITOR_CAPACITY)
            .map(|n| Self(MidiLane(n), perty_core::midi::MidiChannel::CH1))
            .find(|slot| !used(*slot))
    }
}

/// One key press, or a release when there is no velocity.
pub(super) struct Input {
    pub lane: Option<MidiSlot>,
    pub key: MidiNote,
    pub velocity: Option<NoteVelocity>,
    /// The loop frames played when the key arrived, if a loop was sounding.
    pub at: Option<FrameCount>,
}

/// What waits for the worker, in the order in which it happened.
pub(super) enum Step {
    Key(Input),
    Expression(Vec<perty_render::owned_patch::jobs::MidiExpression>),
    /// With the loop frames played when it was asked for, as in [`Input::at`].
    ReleaseAll(Option<FrameCount>),
    /// Keys were lost, so every key is released. With the time of the first of them.
    Overflow(Option<FrameCount>),
    #[cfg(any(test, target_os = "linux"))]
    Control(
        perty_render::owned_patch::jobs::CaptureSourceEvent,
        Option<FrameCount>,
    ),
    #[cfg(any(test, target_os = "linux"))]
    MidiLost,
    /// The recording ends here.
    Stop,
}

#[derive(Default)]
struct Queue {
    steps: Vec<Step>,
    /// A take has begun and no stop has been asked for.
    recording: bool,
    retired: bool,
    sustain: bool,
    #[cfg(any(test, target_os = "linux"))]
    adjacent: bool,
    #[cfg(any(test, target_os = "linux"))]
    touched: BTreeSet<perty_core::midi::MidiChannel>,
}

/// Keys played beside a loop or a first key, on their way to the worker.
#[derive(Default)]
pub(super) struct Keys(Mutex<Queue>);

#[cfg(any(test, target_os = "linux"))]
pub(super) fn merge(
    batch: &mut Vec<perty_render::owned_patch::jobs::MidiExpression>,
    message: perty_render::owned_patch::jobs::MidiExpression,
) {
    use perty_render::owned_patch::jobs::MidiExpression;
    batch.retain(|m| {
        if message == MidiExpression::reset(message.channel()) {
            m.channel() != message.channel()
        } else {
            !message.replaces(*m)
        }
    });
    batch.push(message);
}

#[cfg(any(test, target_os = "linux"))]
impl Queue {
    fn expression(&mut self, message: perty_render::owned_patch::jobs::MidiExpression) -> bool {
        if matches!(self.steps.last(), Some(Step::Overflow(_))) {
            return false;
        }
        if self.adjacent
            && let Some(Step::Expression(batch)) = self.steps.last_mut()
        {
            merge(batch, message);
        } else if self.steps.len() < MONITOR_CAPACITY / 2 {
            self.steps.push(Step::Expression(vec![message]));
        } else {
            return false;
        }
        self.touched.insert(message.channel());
        self.adjacent = true;
        true
    }
}

impl Keys {
    pub fn reusable(&self) -> bool {
        !self.queue().retired
    }
    #[cfg(target_os = "linux")]
    pub fn retire(&self) {
        self.queue().retired = true;
    }
    #[cfg(any(test, target_os = "linux"))]
    pub fn expression(&self, message: perty_render::owned_patch::jobs::MidiExpression) -> bool {
        self.queue().expression(message)
    }
    #[cfg(any(test, target_os = "linux"))]
    pub fn barrier(&self) {
        self.queue().adjacent = false;
    }
    #[cfg(any(test, target_os = "linux"))]
    pub fn reset_expression(&self) {
        use perty_render::owned_patch::jobs::MidiExpression;
        let mut q = self.queue();
        if q.touched.is_empty() {
            return;
        }
        let resets: Vec<_> = std::mem::take(&mut q.touched)
            .into_iter()
            .map(MidiExpression::reset)
            .collect();
        let before = q.steps.len() - usize::from(matches!(q.steps.last(), Some(Step::Overflow(_))));
        if before < q.steps.len()
            && let Some(Step::Expression(batch)) = q.steps[..before].last_mut()
        {
            for reset in resets {
                merge(batch, reset);
            }
        } else {
            q.steps.insert(before, Step::Expression(resets));
        }
        q.adjacent = false;
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The event is made while the queue is held. Otherwise the worker could end a take
    /// between the time of a key and its arrival here.
    pub fn push(&self, event: impl FnOnce() -> Input) {
        let steps = &mut self.queue().steps;
        let event = event();
        let open = after_stop(steps);
        if matches!(steps.last(), Some(Step::Overflow(_))) {
            return;
        }
        if steps.len() - open >= MONITOR_CAPACITY {
            let first = steps[open..].iter().find_map(|step| match step {
                Step::Key(key) => key.at,
                Step::ReleaseAll(at) => *at,
                #[cfg(any(test, target_os = "linux"))]
                Step::Control(_, at) => *at,
                _ => None,
            });
            retain_controls(steps, open);
            steps.push(Step::Overflow(first.or(event.at)));
        } else {
            steps.push(Step::Key(event));
        }
    }

    /// Releases every key. Keys that still wait stay silent, unless a take needs them.
    pub fn release(&self, at: impl FnOnce() -> Option<FrameCount>) {
        let mut queue = self.queue();
        let at = at();
        let recording = queue.recording;
        let steps = &mut queue.steps;
        let open = after_stop(steps);
        if matches!(steps.last(), Some(Step::Overflow(_))) {
            return;
        }
        if !recording {
            let mut index = 0;
            steps.retain(|step| {
                let keep = index < open
                    || matches!(
                        step,
                        Step::Key(Input { lane: Some(_), .. }) | Step::Expression(_)
                    );
                index += 1;
                keep
            });
        }
        if !matches!(steps.last(), Some(Step::ReleaseAll(_))) {
            steps.push(Step::ReleaseAll(at));
        }
    }

    /// The keys that wait now belong to the take, and later ones do not. Without a take
    /// there is nothing to stop.
    fn stop_recording(&self) {
        let mut queue = self.queue();
        if std::mem::take(&mut queue.recording) {
            queue.steps.push(Step::Stop);
        }
    }

    /// The take ended by itself.
    fn recording_ended(&self) {
        self.queue().recording = false;
    }

    pub fn take(&self) -> Result<Vec<Step>, JobError> {
        let mut queue = self.0.lock().map_err(|_| JobError::Poisoned)?;
        Ok(std::mem::take(&mut queue.steps))
    }
}

fn retain_controls(steps: &mut Vec<Step>, open: usize) {
    #[cfg(any(test, target_os = "linux"))]
    {
        let mut index = 0;
        let mut latest = Vec::new();
        steps.retain(|step| {
            let keep = index < open || matches!(step, Step::Control(..));
            if !keep && let Step::Expression(batch) = step {
                for &message in batch {
                    merge(&mut latest, message);
                }
            }
            index += 1;
            keep
        });
        if !latest.is_empty() {
            steps.push(Step::Expression(latest));
        }
    }
    #[cfg(not(any(test, target_os = "linux")))]
    steps.truncate(open);
}

/// Where the steps after a stop begin. What the stop has closed off is safe from them.
fn after_stop(steps: &[Step]) -> usize {
    steps
        .iter()
        .rposition(|step| match step {
            Step::Stop => true,
            #[cfg(any(test, target_os = "linux"))]
            Step::MidiLost => true,
            _ => false,
        })
        .map_or(0, |stop| stop + 1)
}

impl Sequence {
    pub fn monitor(
        &self,
        key: MidiNote,
        velocity: Option<NoteVelocity>,
        device: Option<&super::output::Gate>,
    ) {
        self.monitor.push(|| Input {
            lane: None,
            key,
            velocity,
            at: self.played.now(device),
        });
    }

    #[cfg(any(test, target_os = "linux"))]
    pub fn midi(
        &self,
        lane: MidiSlot,
        key: MidiNote,
        velocity: Option<NoteVelocity>,
        device: Option<&super::output::Gate>,
    ) {
        self.monitor.push(|| Input {
            lane: Some(lane),
            key,
            velocity,
            at: self.played.now(device),
        });
    }
    #[cfg(any(test, target_os = "linux"))]
    pub fn live_expression(
        &self,
        message: perty_render::owned_patch::jobs::MidiExpression,
    ) -> bool {
        let mut queue = self.monitor.queue();
        self.is_taking() || queue.recording || queue.expression(message)
    }
    #[cfg(any(test, target_os = "linux"))]
    pub fn controller(
        &self,
        event: perty_render::owned_patch::jobs::CaptureSourceEvent,
        device: Option<&super::output::Gate>,
    ) {
        let mut queue = self.monitor.queue();
        if let perty_render::owned_patch::jobs::CaptureSourceEvent::SustainPedal { pressed } = event
        {
            queue.sustain = pressed;
        }
        if !queue.recording || matches!(queue.steps.last(), Some(Step::Overflow(_))) {
            return;
        }
        let open = after_stop(&queue.steps);
        let at = self.played.now(device);
        let full = queue.steps.len() - open >= MONITOR_CAPACITY;
        if full {
            retain_controls(&mut queue.steps, open);
        }
        queue.steps.push(Step::Control(event, at));
        if full {
            queue.steps.push(Step::Overflow(at));
        }
    }
    #[cfg(any(test, target_os = "linux"))]
    pub fn midi_lost(&self) {
        self.withdraw("MIDI input lost before recording", false);
        let mut queue = self.monitor.queue();
        if std::mem::take(&mut queue.recording) {
            queue.steps.push(Step::MidiLost);
        }
    }

    pub fn release_keys(&self, device: Option<&super::output::Gate>) {
        self.monitor.release(|| self.played.now(device));
    }
}

/// Distinct reasons that wait for delivery. Labels are finite, and reasons are not.
const WARNING_CAPACITY: usize = 64;
/// Stands for every reason beyond those.
const MORE: &str = "There were more warnings";

// The limit bounds memory even when the UI mailbox stays full. Coalesce
// repeated warnings without letting a new snapshot erase an undelivered one.
#[derive(Clone, Default)]
pub(super) struct Warnings(BTreeSet<Cow<'static, str>>);
impl Warnings {
    fn insert(&mut self, warning: impl Into<Cow<'static, str>>) {
        let warning = warning.into();
        if self.0.len() < WARNING_CAPACITY {
            self.0.insert(warning);
        } else if !self.0.contains(&warning) {
            self.0.insert(MORE.into());
        }
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn schedule(
        &mut self,
        diagnostics: &[PatternPlaybackDiagnostic],
        snapshot: &ProjectSnapshot,
    ) {
        use PatternPlaybackDiagnostic::*;
        for problem in diagnostics {
            self.insert(match problem {
                PassPreparationFailed { message, .. } => {
                    self.insert(format!("The notes are silent in this pass · {message}"));
                    continue;
                }
                SilentVelocity { .. } => "Zero velocity is silent",
                ZeroDuration { .. } | CollapsedToZeroFrames { .. } => "Note shorter than one frame",
                ImplicitDurationUntilLoopEnd { .. } => "Automatic length ends at loop boundary",
                OutsideLoopWindow { .. } => "Note outside loop",
                KeyOutsideInstrumentRange { .. } | TransposedKeyOutOfRange { .. } => {
                    "Note outside instrument range"
                }
                PitchReachesNyquist { .. } => "Pitch too high for playback rate",
                OverhangClippedAtLoopEnd { .. } => "Playback ends at loop boundary",
                RetriggerWithinQuantum { .. } => "Repeated key within one engine quantum",
                NoteStreamRejected { .. } => "Note lies outside stream boundary",
                ScriptDiagnostic(found) => {
                    self.insert(script(snapshot, found));
                    continue;
                }
                ScriptRejections { count } => {
                    let notes = if count.get() == 1 { "note" } else { "notes" };
                    self.insert(format!("Note Grid Scripts removed {} {notes}", count.get()));
                    continue;
                }
                InvalidArticulation { .. } => "Invalid note articulation",
            });
        }
    }
    pub fn summary(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| {
            self.0
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>()
                .join(" · ")
        })
    }
}

/// What the compiler says about a Script, and where.
fn script(snapshot: &ProjectSnapshot, found: &NoteScriptDiagnostic) -> String {
    let text = &found.diagnostic.message;
    let grids = &snapshot.document().data().note_graphs;
    let place = grids
        .iter()
        .find(|grid| grid.id == found.graph)
        .and_then(|grid| {
            let node = grid.nodes.iter().find(|node| node.id == found.node)?;
            let NoteGridConfig::Script { source } = &node.config else {
                return None;
            };
            let title = node_title(note_grid::module(&node.config)?.short_name, node.id);
            let at = LineCol::resolve(source, found.diagnostic.span.start);
            Some(format!(
                "{title} in {} · line {}, column {}",
                grid.name, at.line, at.col
            ))
        });
    let place = place.unwrap_or_else(|| "Note Grid Script".into());
    format!("{place}: {text}")
}

/// A revision that the loop could not take over, and why.
struct Refused {
    revision: ProjectRevision,
    reason: String,
}

/// What the reports about a loop depend on. A change calls for a new report.
#[derive(Clone, PartialEq)]
pub(super) struct Standing {
    pub installed: ProjectRevision,
    pub refused: Option<ProjectRevision>,
    /// Why the notes are silent in this pass.
    silent: Option<String>,
    /// What these notes and this instrument call for as they are now.
    notes: Option<String>,
}

pub(super) struct Cursor {
    installed: ProjectSnapshot,
    refused: Option<Refused>,
    pub sought: bool,
    warnings: Warnings,
    keys: input::Placement,
    /// Keys that are down, whether or not they have a place in the loop.
    /// With the time of the press, where it is known.
    down: BTreeMap<(Option<MidiSlot>, MidiNote), Option<FrameCount>>,
    layer: Option<Layer>,
    /// The next notes take the place of the layer.
    adopting: bool,
    /// Why a pass was silent, until it has been told.
    failed: BTreeSet<String>,
    pub recording: Option<Active>,
}

impl Cursor {
    pub fn new(snapshot: &ProjectSnapshot) -> Self {
        Self {
            installed: snapshot.clone(),
            refused: None,
            sought: false,
            warnings: Warnings::default(),
            keys: input::Placement::default(),
            down: BTreeMap::new(),
            layer: None,
            adopting: false,
            failed: BTreeSet::new(),
            recording: None,
        }
    }

    pub fn standing(&self, plan: &PatternLoopPlayback) -> Standing {
        use PatternPlaybackDiagnostic::PassPreparationFailed;
        let problems = plan.diagnostics();
        let mut notes = Warnings::default();
        if let Some(parameter) = plan.parameter_warning() {
            notes.insert(parameter.to_owned());
        }
        notes.schedule(problems, &self.installed);
        Standing {
            installed: plan.snapshot_revision(),
            refused: self.refused.as_ref().map(|refused| refused.revision),
            silent: problems.iter().find_map(|problem| match problem {
                PassPreparationFailed { message, .. } => Some(message.clone()),
                _ => None,
            }),
            notes: notes.summary(),
        }
    }

    /// Whether something waits to be told that does not show in the standing.
    pub fn has_news(&self) -> bool {
        !self.warnings.is_empty() || !self.failed.is_empty() || self.keys.lost
    }

    /// The last report was delivered.
    pub fn told(&mut self) {
        self.warnings = Warnings::default();
        self.failed.clear();
        self.keys.lost = false;
    }

    /// The report of the loop as it stands, with every warning that waits.
    pub fn event(&self, standing: &Standing) -> super::press::Event {
        let refused = self.refused.as_ref();
        let join = |parts: Vec<Option<String>>| {
            let parts: Vec<_> = parts.into_iter().flatten().collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        };
        let news = |known: Option<&String>| {
            let failed = self.failed.iter().filter(|message| Some(*message) != known);
            join(vec![
                join(failed.cloned().map(Some).collect())
                    .map(|failed| format!("The notes were silent in one pass · {failed}")),
                self.warnings.summary(),
                (self.keys.lost).then(|| "Some played keys are not shown".to_owned()),
            ])
        };
        let text = join(vec![
            refused.map(|refused| refused.reason.clone()),
            standing.notes.clone(),
            // While the notes are still silent, the standing gives the reason.
            news(standing.silent.as_ref()),
        ]);
        match refused {
            // The part that is told once stands alone, in case the rest is out of date.
            Some(refused) => super::press::Event::BarRefused(
                refused.revision,
                text.unwrap_or_default(),
                news(None),
            ),
            None => super::press::Event::Bar(standing.installed, text),
        }
    }

    /// Ends the recording and hands the take over. The loop plays on.
    pub fn finish(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        reason: &str,
    ) -> Result<(), JobError> {
        let Some(active) = self.recording.take() else {
            return Ok(());
        };
        // Before the take is handed over, so that whoever hears of its end finds none.
        source.monitor.recording_ended();
        active.finish(plan, reason)
    }

    /// Plays one key, and records it while a take is open.
    fn key(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        event: &Input,
    ) -> Result<(), JobError> {
        // Place the key first. A silent key was still played.
        self.keys.place(plan.clock(), event);
        if event.velocity.is_some() {
            self.down.insert((event.lane, event.key), event.at);
        } else {
            self.down.remove(&(event.lane, event.key));
        }
        let result = if let Some(active) = &mut self.recording {
            let (sounded, end) = active.key(plan, event)?;
            if let Some(reason) = end {
                self.finish(source, plan, reason)?;
            }
            sounded
        } else {
            Some(match event.velocity {
                Some(v) => plan.monitor_channel_on(event.lane.map(MidiSlot::channel), event.key, v),
                None => plan.monitor_channel_off(event.lane.map(MidiSlot::channel), event.key),
            })
        };
        if let Some(MonitorDispatchOutcome::Refused(reason)) = result {
            use perty_render::owned_patch::jobs::MonitorRefusalReason::*;
            self.warnings.insert(match reason {
                KeyOutsideInstrumentRange(_) | TransposedKeyOutOfRange(_) => {
                    "Monitor key outside instrument range"
                }
                PitchReachesNyquist(_) => "Monitor pitch too high for playback rate",
                SilentVelocity => "Monitor velocity is silent",
                StreamCapacity => "Monitor event queue full",
                // An overflow reset or refused onset already reported why the key is silent.
                UnmatchedRelease => return Ok(()),
                EngineError(_) => "Monitor event refused by engine",
            });
        }
        Ok(())
    }

    /// Replaces the notes of a take that sound with the loop.
    fn set_layer(
        &mut self,
        plan: &mut PatternLoopPlayback,
        next: Option<Layer>,
    ) -> Result<(), JobError> {
        let same = match (&self.layer, &next) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let id = OverlayTakeId::try_new(1)?;
            match &next {
                Some(notes) => {
                    // Its diagnostics are those of the plan, which the standing reads.
                    let _report = plan.set_take_overlay(id, notes.to_vec())?;
                }
                None => plan.clear_take_overlay(id)?,
            }
            self.layer = next;
        }
        Ok(())
    }

    /// The next key played over the loop, until its delivery is confirmed.
    pub fn heard(&self) -> Option<Heard> {
        self.keys.next()
    }
    pub fn heard_delivered(&mut self) {
        self.keys.delivered();
    }

    pub fn consumed(
        plan: &mut PatternLoopPlayback,
        queued: FrameCount,
    ) -> Result<Option<ClipTick>, JobError> {
        let consumed = plan
            .clock()
            .rendered_frames()
            .as_u64()
            .checked_sub(queued.as_u64())
            .ok_or(JobError::State)?;
        // Only the clock, not `PatternLoopPlayback::record_consumed_frames`: that can end the
        // take at its last pass while keys of the take still wait. The next render ends it,
        // after those keys.
        plan.clock_mut()
            .record_consumed_frames(FrameCount::new(consumed))?;
        Ok(plan.clock().audible_position()?.map(|p| p.tick()))
    }

    /// Moves the loop to the notes of `after`, or leaves it as it is and says why.
    fn take_over(
        &mut self,
        plan: &mut PatternLoopPlayback,
        after: &ProjectSnapshot,
        withdrawn: bool,
    ) -> Result<PatternUpdateReport, JobError> {
        let id = OverlayTakeId::try_new(1)?;
        let update = if self.adopting {
            // The applied notes replace the layer in one step, so what sounds goes on.
            plan.commit_overlay_revision(&self.installed, after, id)?
        } else {
            if withdrawn {
                self.set_layer(plan, None)?;
            }
            plan.apply_snapshot_update(&self.installed, after)?
        };
        match update.outcome {
            // Left to the caller, which has to end this program.
            PatternUpdateOutcome::RequiresRecompile { .. } => {}
            _ => {
                if std::mem::take(&mut self.adopting) {
                    self.layer = None;
                }
            }
        }
        Ok(update)
    }

    /// Keeps the reason of a pass that failed, until it has been told.
    fn passes(&mut self, problems: &[PatternPlaybackDiagnostic]) {
        for problem in problems {
            if let PatternPlaybackDiagnostic::PassPreparationFailed { message, .. } = problem {
                let full = self.failed.len() >= WARNING_CAPACITY;
                let more = full && !self.failed.contains(message);
                (self.failed).insert(if more { MORE.into() } else { message.clone() });
            }
        }
    }

    /// Plays, and records, every key that waits.
    pub fn input(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
    ) -> Result<(), JobError> {
        if self.recording.is_some() && !plan.is_recording_armed() {
            self.finish(source, plan, "All passes are used. Recording stopped")?;
        }
        self.steps(source, source.monitor.take()?, plan)
    }

    /// Begins a take after everything that was played before the request.
    pub fn begin(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
    ) -> Result<(), JobError> {
        if self.recording.is_some() {
            return Ok(());
        }
        // A seek that is not heard yet would lose the keys played before it.
        if !plan.clock().hears_latest_segment() {
            return Ok(());
        }
        if let Some((arm, before, sustain)) = source.take_arm()? {
            self.steps(source, before, plan)?;
            self.recording = Active::start(
                arm,
                plan,
                &self.installed,
                source.id(),
                (self.down.keys().copied().collect(), sustain),
                || source.monitor.recording_ended(),
            );
        }
        Ok(())
    }

    fn steps(
        &mut self,
        source: &Sequence,
        steps: Vec<Step>,
        plan: &mut PatternLoopPlayback,
    ) -> Result<(), JobError> {
        let released = steps
            .iter()
            .rposition(|step| matches!(step, Step::ReleaseAll(_) | Step::Overflow(_)))
            .unwrap_or(0);
        let reset_all = matches!(steps.get(released), Some(Step::Overflow(_)));
        for (index, step) in steps.into_iter().enumerate() {
            if let Step::Key(Input {
                velocity: Some(_),
                at,
                ..
            }) = &step
            {
                // The end of the take must not release a key that it does not hold.
                self.end_passes_before(source, plan, *at)?;
                // The take can end while its keys wait. A press that is released again
                // already is then for nobody, and a one-shot sound would not stop with the key.
                if index < released
                    && self.recording.is_none()
                    && (matches!(&step, Step::Key(Input { lane: None, .. })) || reset_all)
                {
                    continue;
                }
            }
            if let Err(error) = self.step(source, step, plan) {
                // The steps after this one are gone too.
                if let Some(active) = &mut self.recording {
                    active.lost_input();
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn step(
        &mut self,
        source: &Sequence,
        step: Step,
        plan: &mut PatternLoopPlayback,
    ) -> Result<(), JobError> {
        match step {
            Step::Expression(batch) => {
                for message in batch {
                    if !plan.monitor_expression(message)? {
                        self.warnings.insert("Monitor controller refused");
                    }
                }
                Ok(())
            }
            Step::Key(event) => self.key(source, plan, &event),
            Step::ReleaseAll(at) => self.release_all(source, plan, at, false),
            Step::Overflow(first) => {
                self.end_passes_before(source, plan, first)?;
                // Before the releases, which must not end the take as complete.
                if let Some(active) = &mut self.recording {
                    active.lost_input();
                    self.finish(source, plan, "Keys were lost. Recording stopped")?;
                }
                self.warnings
                    .insert("Monitor input full · released all keys");
                self.release_all(source, plan, None, true)
            }
            #[cfg(any(test, target_os = "linux"))]
            Step::Control(event, at) => {
                self.end_passes_before(source, plan, at)?;
                if let Some(active) = &mut self.recording
                    && active.control(plan, event, at)?
                {
                    self.warnings.insert("Controller data blocks Apply");
                }
                Ok(())
            }
            #[cfg(any(test, target_os = "linux"))]
            Step::MidiLost => {
                if let Some(active) = &mut self.recording {
                    active.lost_input();
                    self.finish(source, plan, "MIDI input lost. Recording stopped")?;
                }
                Ok(())
            }
            Step::Stop => self.finish(source, plan, ""),
        }
    }

    /// Ends the take if its passes were over before `at`. Every key of it came earlier.
    fn end_passes_before(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        at: Option<FrameCount>,
    ) -> Result<(), JobError> {
        if let Some(at) = at
            && plan.end_recording_passes_before(SampleTime::new(at.as_u64()))?
        {
            self.finish(source, plan, PASSES_USED)?;
        }
        Ok(())
    }

    fn release_all(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        at: Option<FrameCount>,
        panic_all: bool,
    ) -> Result<(), JobError> {
        if panic_all {
            self.keys.end(plan.clock())?;
        }
        for ((lane, key), pressed) in std::mem::take(&mut self.down) {
            if !panic_all && lane.is_some() {
                self.down.insert((lane, key), pressed);
                continue;
            }
            let release = Input {
                lane,
                key,
                velocity: None,
                // The clock here can be behind the press, or ahead of the same key played
                // again. The time of the request is between them.
                at: at.max(pressed),
            };
            self.key(source, plan, &release)?;
        }
        if self.down.is_empty() {
            plan.monitor_panic()?;
        }
        Ok(())
    }

    /// Playback has ended. The keys that wait belong to the take, and whatever ended
    /// it, the keys recorded so far are kept.
    pub fn close(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        ended: Result<(), JobError>,
    ) -> Result<(), JobError> {
        let ended = if self.recording.is_some() {
            ended.and(self.input(source, plan))
        } else {
            ended
        };
        let kept = self.finish(
            source,
            plan,
            if ended.is_err() {
                "Playback failed. The take ends there"
            } else {
                ""
            },
        );
        ended.and(kept)
    }

    /// Takes over what changed since the last block. New settings end the values of the
    /// live lane, so this comes before them.
    pub fn follow(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
    ) -> Result<(), JobError> {
        let Next {
            bar,
            revision,
            layer,
            applied,
        } = {
            let mut next = source.next.lock().map_err(|_| JobError::Poisoned)?;
            let taken = next.clone();
            next.applied = false;
            taken
        };
        self.adopting = (self.adopting || applied) && self.layer.is_some() && layer.is_none();
        let tried = self.refused.as_ref().map(|refused| refused.revision);
        if self.installed.revision() != revision && tried != Some(revision) {
            match self.take_over(plan, &bar.source, layer.is_none()) {
                Ok(update) => {
                    if let PatternUpdateOutcome::RequiresRecompile { reason } = update.outcome {
                        return Err(JobError::Execution {
                            stage: JobStage::Preparation,
                            message: format!("{reason} · Press again to rebuild"),
                        });
                    }
                    self.installed = bar.source.clone();
                    self.refused = None;
                    if update
                        .deadlines
                        .iter()
                        .any(|d| matches!(d, RenderDeadlineCheck::MissedCurrentPass { .. }))
                    {
                        self.warnings
                            .insert("Attack already rendered · scheduled for next pass");
                    }
                }
                // Core prepares the notes before it changes anything. The loop goes on with
                // the notes it has, and tries again when the project changes.
                Err(error) if plan.snapshot_revision() == self.installed.revision() => {
                    self.refused = Some(Refused {
                        revision,
                        reason: error.to_string(),
                    });
                }
                Err(error) => return Err(error),
            }
        }
        // A refused Apply is tried again with the next change, and the layer sounds until then.
        if !self.adopting {
            self.set_layer(plan, layer)?;
        }
        self.sought = false;
        // A take needs an unbroken loop, so a move while recording is dropped.
        if let Some(tick) = source.seek.lock().map_err(|_| JobError::Poisoned)?.take()
            && self.recording.is_none()
        {
            self.keys.end(plan.clock())?;
            plan.seek(tick)?;
            self.sought = true;
        }
        Ok(())
    }

    pub fn render(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        samples: &mut [f32],
    ) -> Result<(), JobError> {
        self.input(source, plan)?;
        let progress = plan.render(samples)?;
        self.passes(&progress.pass_diagnostics);
        for problem in progress.event_diagnostics {
            use perty_render::owned_patch::jobs::LoopEventReason::*;
            self.warnings.insert(match problem.reason {
                EngineRefused(_) => "Loop event refused by engine",
                UnsupportedMidi => "Unsupported MIDI event",
                UnmatchedRelease => "Unmatched loop key release",
                VoiceLimitNotSounded => "Voice limit reached",
                Cancelled => "Loop event cancelled",
                SameFrameQuotaReached => "Too many events at the same frame",
                StreamCapacity => "Loop event queue full",
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

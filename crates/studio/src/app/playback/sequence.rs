//! Cold preview worker only. The device callback continues to consume stereo frames.
use super::super::phrase::Bar;
use super::capture::{Active, Arm};
use perty_core::MidiNote;
use perty_engine::time::FrameCount;
use perty_project::notes::{ClipTick, NoteVelocity};
use perty_project::{
    authoring::{
        jobs::JobError,
        revision::{ProjectRevision, ProjectSnapshot},
    },
    identity::PatternId,
};
use perty_render::owned_patch::jobs::{
    MonitorDispatchOutcome, OverlayNote, OverlayTakeId, PatternLoopPlayback, PatternUpdateOutcome,
    RenderDeadlineCheck,
};
mod input;
pub(super) use input::{Heard, Played};
use std::{
    collections::BTreeSet,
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
    monitor: Keys,
    pub played: Played,
    seek: Mutex<Option<perty_project::notes::ClipTick>>,
    next: Mutex<Next>,
    /// The next revision contains the notes of the layer.
    settling: AtomicBool,
    arm: Mutex<Waiting>,
    disarm: AtomicBool,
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
            played: Played::default(),
            seek: Default::default(),
            next: Mutex::new(Next {
                bar: Arc::new(bar),
                revision,
                layer,
            }),
            settling: AtomicBool::new(false),
            arm: Mutex::default(),
            disarm: AtomicBool::new(false),
            click,
        }
    }

    /// Asks the worker to record. The request waits until the loop sounds.
    pub fn arm(&self, arm: Arm) -> Result<(), JobError> {
        self.disarm.store(false, Ordering::Release);
        let mut waiting = self.arm.lock().map_err(|_| JobError::Poisoned)?;
        if let Some(reason) = waiting.closed {
            drop(waiting);
            arm.handoff.refuse(reason);
        } else {
            waiting.arm = Some(Box::new(arm));
        }
        Ok(())
    }
    /// Ends the recording. The loop plays on. A request that still waits is
    /// withdrawn, because the worker may never take it.
    pub fn disarm(&self) {
        self.disarm.store(true, Ordering::Release);
        self.withdraw("Recording cancelled before the loop started", false);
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
    pub fn take_arm(&self) -> Result<Option<Arm>, JobError> {
        Ok(self
            .arm
            .lock()
            .map_err(|_| JobError::Poisoned)?
            .arm
            .take()
            .map(|arm| *arm))
    }
    pub fn take_disarm(&self) -> bool {
        self.disarm.swap(false, Ordering::AcqRel)
    }

    pub fn layer(&self, layer: Option<Layer>) -> Result<(), JobError> {
        self.next.lock().map_err(|_| JobError::Poisoned)?.layer = layer;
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

    // Accept note edits, lane hints and new note identities. Keep graph and transport changes out.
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
        let bar = Bar::read(after, self.id)?;
        let mut prior = before.document().candidate();
        let data = after.document().data();
        let Some(old) = prior.patterns.iter_mut().find(|p| p.id == self.id) else {
            return Err("Playing pattern missing");
        };
        let Some(new) = data.patterns.iter().find(|p| p.id == self.id) else {
            return Err("Playing pattern removed");
        };
        if old.length != new.length {
            return Err("Playing pattern length changed");
        }
        prior.editor.clone_from(&data.editor);
        old.notes.clone_from(&new.notes);
        old.note_order.clone_from(&new.note_order);
        prior.allocation.clone_from(&data.allocation);
        if &prior != data {
            return Err("Project changed outside the playing notes");
        }
        let Ok(mut next) = self.next.lock() else {
            return Err("Loop update lock poisoned");
        };
        next.bar = Arc::new(bar);
        next.revision = after.revision();
        if self.settling.swap(false, Ordering::AcqRel) {
            next.layer = None;
        }
        Ok(())
    }
}

const MONITOR_CAPACITY: usize = 128;

/// One key press, or a release when there is no velocity.
pub(super) struct Input {
    pub key: MidiNote,
    pub velocity: Option<NoteVelocity>,
    /// The loop frames played when the key arrived, if a loop was sounding.
    pub at: Option<FrameCount>,
}

#[derive(Default)]
pub(super) struct Monitor {
    pub events: Vec<Input>,
    pub reset: bool,
    pub overflow: bool,
}

/// Keys played beside a loop or a first key, on their way to the worker.
#[derive(Default)]
pub(super) struct Keys(Mutex<Monitor>);

impl Keys {
    pub fn push(&self, event: Input) {
        let mut input = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if input.events.len() >= MONITOR_CAPACITY {
            input.events.clear();
            input.reset = true;
            input.overflow = true;
        } else if !input.overflow {
            input.events.push(event);
        }
    }

    pub fn release(&self) {
        let mut input = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        input.events.clear();
        input.reset = true;
    }

    pub fn take(&self) -> Result<Monitor, JobError> {
        Ok(std::mem::take(
            &mut *self.0.lock().map_err(|_| JobError::Poisoned)?,
        ))
    }
}

impl Sequence {
    pub fn monitor(
        &self,
        key: MidiNote,
        velocity: Option<NoteVelocity>,
        device: Option<&super::output::Gate>,
    ) {
        self.monitor.push(Input {
            key,
            velocity,
            at: self.played.now(device),
        });
    }

    pub fn release_keys(&self) {
        self.monitor.release();
    }
}

// Finite labels bound memory even when the UI mailbox stays full. Coalesce
// repeated warnings without letting a new snapshot erase an undelivered one.
#[derive(Default)]
pub(super) struct Warnings(BTreeSet<&'static str>);
impl Warnings {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn schedule(
        &mut self,
        diagnostics: &[perty_render::owned_patch::jobs::PatternPlaybackDiagnostic],
    ) {
        use perty_render::owned_patch::jobs::PatternPlaybackDiagnostic::*;
        for problem in diagnostics {
            self.0.insert(match problem {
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
                ScriptDiagnostic(_) | ScriptRejections { .. } => "Note Grid script diagnostic",
                PassPreparationFailed { .. } => "Loop pass preparation failed",
                InvalidArticulation { .. } => "Invalid note articulation",
            });
        }
    }
    pub fn summary(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| self.0.iter().copied().collect::<Vec<_>>().join(" · "))
    }
}

pub(super) struct Cursor {
    installed: ProjectSnapshot,
    pub sought: bool,
    pub warnings: Warnings,
    keys: input::Placement,
    /// Keys that are down, whether or not they have a place in the loop.
    down: BTreeSet<MidiNote>,
    layer: Option<Layer>,
    pub recording: Option<Active>,
}

impl Cursor {
    pub fn new(snapshot: &ProjectSnapshot) -> Self {
        Self {
            installed: snapshot.clone(),
            sought: false,
            warnings: Warnings::default(),
            keys: input::Placement::default(),
            down: BTreeSet::new(),
            layer: None,
            recording: None,
        }
    }

    pub fn arm(&mut self, arm: Arm, plan: &mut PatternLoopPlayback, pattern: PatternId) {
        self.recording = Active::start(arm, plan, &self.installed, pattern, self.down.clone());
    }

    /// Ends the recording and hands the take over. The loop plays on.
    pub fn finish(&mut self, plan: &mut PatternLoopPlayback, reason: &str) -> Result<(), JobError> {
        self.recording
            .take()
            .map_or(Ok(()), |active| active.finish(plan, reason))
    }

    /// Plays one key, and records it while a take is open.
    fn key(&mut self, plan: &mut PatternLoopPlayback, event: &Input) -> Result<(), JobError> {
        // Place the key first. A silent key was still played.
        self.keys.place(plan.clock(), event);
        if event.velocity.is_some() {
            self.down.insert(event.key);
        } else {
            self.down.remove(&event.key);
        }
        let result = if let Some(active) = &mut self.recording {
            let (sounded, end) = active.key(plan, event.key, event.velocity, event.at)?;
            if let Some(reason) = end {
                self.finish(plan, reason)?;
            }
            sounded
        } else {
            Some(match event.velocity {
                Some(v) => plan.monitor_note_on(event.key, v),
                None => plan.monitor_note_off(event.key),
            })
        };
        if let Some(MonitorDispatchOutcome::Refused(reason)) = result {
            use perty_render::owned_patch::jobs::MonitorRefusalReason::*;
            self.warnings.0.insert(match reason {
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
                    let report = plan.set_take_overlay(id, notes.to_vec())?;
                    self.warnings.schedule(&report.diagnostics);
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
        plan.clock_mut()
            .record_consumed_frames(FrameCount::new(consumed))?;
        Ok(plan.clock().audible_position()?.map(|p| p.tick()))
    }

    pub fn render(
        &mut self,
        source: &Sequence,
        plan: &mut PatternLoopPlayback,
        samples: &mut [f32],
    ) -> Result<(), JobError> {
        let Next {
            bar,
            revision,
            layer,
        } = source.next.lock().map_err(|_| JobError::Poisoned)?.clone();
        if self.installed.revision() != revision {
            // Controller::changed stops playback on structural edits. Live instrument
            // edits travel independently through controls.submit on this same worker.
            let update = if self.layer.is_some() && layer.is_none() {
                // The applied notes replace the layer in one step.
                let id = OverlayTakeId::try_new(1)?;
                let update = plan.commit_overlay_revision(&self.installed, &bar.source, id)?;
                self.layer = None;
                update
            } else {
                plan.apply_sequencer_update(&self.installed, &bar.source)?
            };
            if let PatternUpdateOutcome::RequiresRecompile { reason } = update.outcome {
                return Err(JobError::Limit(reason));
            }
            self.installed = bar.source.clone();
            self.warnings.schedule(&update.diagnostics);
            if update
                .deadlines
                .iter()
                .any(|d| matches!(d, RenderDeadlineCheck::MissedCurrentPass { .. }))
            {
                self.warnings
                    .0
                    .insert("Attack already rendered · scheduled for next pass");
            }
        }
        self.set_layer(plan, layer)?;
        self.sought = false;
        // A take needs an unbroken loop, so a move while recording is dropped.
        if let Some(tick) = source.seek.lock().map_err(|_| JobError::Poisoned)?.take()
            && self.recording.is_none()
        {
            self.keys.end(plan.clock())?;
            plan.seek(tick)?;
            self.sought = true;
        }
        let input = source.monitor.take()?;
        if input.reset {
            self.keys.end(plan.clock())?;
            for key in std::mem::take(&mut self.down) {
                let release = Input {
                    key,
                    velocity: None,
                    at: None,
                };
                self.key(plan, &release)?;
            }
            plan.monitor_panic()?;
        }
        if input.overflow {
            if let Some(active) = &mut self.recording {
                active.lost_input();
            }
            self.warnings
                .0
                .insert("Monitor input full · released all keys");
        }
        for event in input.events {
            self.key(plan, &event)?;
        }
        let progress = plan.render(samples)?;
        for problem in progress.event_diagnostics {
            use perty_render::owned_patch::jobs::LoopEventReason::*;
            self.warnings.0.insert(match problem.reason {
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

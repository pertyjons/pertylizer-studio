//! Document-owned audition. Each accepted gesture has a unique shared allocation.
//! Release and cancellation never need another slot in the command queue.
use perty_render::owned_patch::jobs::arrangement_playback::MixerLevels;
pub(in crate::app) mod calibration;
mod coordinator;
pub(in crate::app) use coordinator::Operation;
pub(in crate::app) mod settings;
pub(crate) use coordinator::Coordinator;
mod capture;
mod changes;
mod levels;
mod load;
mod metronome;
mod press;
mod preview;
mod receive;
mod record;
mod start;
mod state;
mod stop;
mod underrun;
mod updates;
pub(super) use capture::{Arm, Live, PASSES, TAKE_NOTES, TakeSource, handoff, parts};
use changes::{has_placed_pattern, sounds_the_same};
pub(super) use levels::MeterWindow;
use load::Load;
#[cfg(target_os = "linux")]
pub(crate) use load::PlaybackReading;
use press::{Event, Press, Report, Request, Source};
use preview::Draft;
pub(super) use record::Kept;
use state::State;
pub(super) use take::{Part, Take};
use underrun::format_underrun;
pub(super) use underrun::{ActiveUnderrun, RenderBudgetTenths, UnderrunReport};
pub(super) use updates::ArrangementUpdates;
mod device;
mod live_edit;
mod output;
mod sequence;
mod take;
mod worker;
use perty_project::{automation::SongTick, identity::PatternId, notes::ClipTick};

#[cfg(test)]
pub(super) static DEVICE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

use pert_ui::{Capacity, Mailbox, prelude::*};
use perty_core::MidiNote;
use perty_engine::{quantities::VoiceCount, time::FrameCount};
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot, RevisionOrdinal},
    identity::{InstrumentId, SampleId},
    sampling::{SampleFrame, SampleRegion},
};
use perty_render::owned_patch::jobs::{LiveParameterTarget, LoopPassIndex, ParameterValue};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
};

pub(super) struct Controller {
    pub(super) analyze: super::analyze::Editor,
    coordinator: Rc<Coordinator>,
    stop_token: RefCell<Rc<()>>,
    state: Rc<State>,
    summary: ReadSignal<String>,
    requests: SyncSender<Request>,
    _reports: Mailbox<Report>,
    resets: Mailbox<()>,
}

/// A stale key-up must never release a replacement preview of the same pitch.
pub(super) struct KeyOwner(std::sync::Weak<Press>);

impl KeyOwner {
    pub(super) fn active(&self, player: &Controller) -> bool {
        player
            .state
            .current
            .borrow()
            .as_ref()
            // A rejected patch can retire before its physical key is released.
            .map_or_else(
                || {
                    player.state.physical.get().is_some()
                        && self.0.ptr_eq(&player.state.failed_key.borrow())
                },
                |p| self.0.ptr_eq(&Arc::downgrade(p)),
            )
    }
}

impl Controller {
    pub(super) fn key_owner(&self) -> Option<KeyOwner> {
        self.state
            .current
            .borrow()
            .as_ref()
            .map(|p| KeyOwner(Arc::downgrade(p)))
    }

    #[cfg(test)]
    pub(super) fn new(
        ui: &Runtime,
        snapshot: ProjectSnapshot,
        console: &crate::console::Console,
    ) -> Result<Rc<Self>, RuntimeError> {
        Self::with_output(ui, snapshot, Coordinator::new(ui, console.clone()), console)
    }

    pub(super) fn with_output(
        ui: &Runtime,
        snapshot: ProjectSnapshot,
        coordinator: Rc<Coordinator>,
        console: &crate::console::Console,
    ) -> Result<Rc<Self>, RuntimeError> {
        let state = Rc::new(State {
            current: RefCell::default(),
            cancelled: RefCell::default(),
            rejection: console
                .status(ui, crate::console::Source::Audio)
                .with_level(crate::console::Level::Warning),
            rejected: RefCell::default(),
            physical: Cell::default(),
            failed_key: RefCell::default(),
            hold: ui.signal(false),
            repeat: ui.signal(false),
            sample_head: ui.signal(Vec::new()),
            preview_loop: ui.signal(None),
            position: ui.signal(None),
            meters: ui.signal(None),
            loop_at: ui.signal(None),
            audio: coordinator.enabled.clone(),
            status: console.status(ui, crate::console::Source::Audio),
            live: ui.signal(String::new()),
            heard: ui.signal(String::new()),
            recent: ui.signal(Vec::new()),
            take: ui.signal(Take::default()),
            recording: ui.signal(None),
            kept: ui.signal(None),
            layer: RefCell::default(),
            metronome: Arc::default(),
            warning: console
                .status(ui, crate::console::Source::Audio)
                .with_level(crate::console::Level::Warning),
            underrun: ui.signal(String::new()),
            load: ui.signal(String::new()),
            latest: RefCell::default(),
            underrun_missing: Cell::new(FrameCount::ZERO),
            underrun_detailed: Cell::new(false),
            last_underrun_log: Cell::new(None),
            previous: ui.signal(String::new()),
            waiting: Cell::new(None),
            updating: Cell::new(false),
            deferred: RefCell::default(),
            plan: Cell::new(None),
            plan_warning: RefCell::default(),
            refused: Cell::new(None),
            drafts: RefCell::default(),
            rate: Cell::new(perty_core::DeviceSampleRate::DVD_QUALITY),
            available: RefCell::default(),
            snapshot: RefCell::new(snapshot),
            running_snapshot: RefCell::default(),
            pending_committed: RefCell::default(),
            arrangement_synced_ordinal: Cell::new(0),
            settled: Cell::new(false),
        });
        let diagnostics = ReadSignal::combine(
            (&state.underrun, &state.previous),
            |(underrun, previous)| {
                [underrun.as_str(), previous.as_str()]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            },
        )?;
        let summary = ReadSignal::combine(
            (
                &state.status.binding(),
                &state.live,
                &state.heard,
                &state.warning.binding(),
                &state.rejection.binding(),
                &diagnostics,
            ),
            |(status, live, heard, warning, rejection, diagnostics)| {
                [
                    status.as_str(),
                    live.as_str(),
                    heard.as_str(),
                    warning.as_str(),
                    rejection.as_str(),
                    diagnostics.as_str(),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
            },
        )?;
        let receiver = state.clone();
        // Per press: preparation, one cutoff wake, silence, signal, release and end.
        // Wait for the UI's release receipt before retriggering. A previous tail
        // may still have queued its last cutoff wake and terminal report.
        let reports = ui.mailbox(Capacity::new(8)?, move |_, report| receiver.receive(report))?;
        let reset = state.clone();
        let resets = ui.mailbox(Capacity::new(1)?, move |_, ()| {
            reset.finish_cancel(false)?;
            reset.show_rejections()
        })?;
        let (analyze, input) = super::analyze::Editor::new(ui)?;
        analyze.changed(&state.snapshot.borrow())?;
        let sender = reports.sender();
        let (requests, incoming) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("studio-audition".into())
            .spawn(move || worker::run(incoming, sender, input))
            .map_err(pert_ui::ApplicationError::new)?;
        Ok(Rc::new(Self {
            coordinator,
            state,
            summary,
            requests,
            analyze,
            _reports: reports,
            resets,
            stop_token: RefCell::default(),
        }))
    }

    #[cfg(test)]
    pub(super) fn simulate_sample_head(
        &self,
        at: Option<(SampleId, SampleFrame)>,
    ) -> Result<(), RuntimeError> {
        self.state.sample_head.set(at.into_iter().collect())
    }

    #[cfg(test)]
    pub(super) fn simulate_meters(&self, levels: MixerLevels) -> Result<(), RuntimeError> {
        let window = MeterWindow::after(None, Arc::new(levels));
        self.state.meters.set(Some(Rc::new(window)))
    }

    #[cfg(test)]
    pub(super) fn simulate_preview_rate(&self, rate: perty_core::DeviceSampleRate) {
        self.state.rate.set(rate);
    }

    #[cfg(test)]
    pub(super) fn awaiting_cutoff(&self) -> bool {
        self.state.waiting.get().is_some()
    }

    pub(super) fn audio(&self) -> Signal<bool> {
        self.state.audio.clone()
    }
    pub(super) fn hold(&self) -> Signal<bool> {
        self.state.hold.clone()
    }
    pub(super) fn status(&self) -> ReadSignal<String> {
        self.summary.clone()
    }
    pub(super) fn held(&self) -> Option<(InstrumentId, MidiNote)> {
        self.state.physical.get().or_else(|| {
            self.state
                .current
                .borrow()
                .as_ref()
                .filter(|p| matches!(p.source, Source::Key(..)) && !p.released() && !p.stopped())
                .and_then(|p| p.source.patch())
        })
    }

    /// The latest played keys, oldest first.
    pub(super) fn recent(&self) -> Signal<Vec<super::keyboard::Recent>> {
        self.state.recent.clone()
    }

    /// The keys played over the running loop.
    pub(super) fn take(&self) -> ReadSignal<Take> {
        self.state.take.read_only()
    }

    pub(super) fn loop_position(&self) -> ReadSignal<Option<(PatternId, LoopPassIndex, ClipTick)>> {
        self.state.loop_at.read_only()
    }
    pub(super) fn seek_song(&self, at: SongTick) -> Result<bool, RuntimeError> {
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Arrangement { seek, updates, .. } = &press.source
        {
            let mut slot = seek.lock().map_err(|_| {
                pert_ui::ApplicationError::new(std::io::Error::other("Playback seek unavailable"))
            })?;
            *slot = Some(at);
            updates.advance_seek();
            drop(slot);
            self.state.meters.set(None)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn seek_loop(&self, id: PatternId, at: ClipTick) -> Result<bool, RuntimeError> {
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Pattern(_, _, sequence) = &press.source
            && sequence.id() == id
        {
            if self.recording().get()?.is_some() {
                self.state
                    .warning
                    .set("Stop recording before moving in the loop".into())?;
                return Ok(true);
            }
            sequence.seek(at).map_err(pert_ui::ApplicationError::new)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn meters(&self) -> ReadSignal<Option<Rc<MeterWindow>>> {
        self.state.meters.read_only()
    }

    pub(super) fn preview_loop(&self) -> ReadSignal<Option<(SampleId, SampleRegion)>> {
        self.state.preview_loop.read_only()
    }

    #[cfg(test)]
    pub(super) fn simulate_preview_loop(
        &self,
        region: Option<(SampleId, SampleRegion)>,
    ) -> Result<(), RuntimeError> {
        self.state.preview_loop.set(region)
    }

    pub(super) fn sample_head(&self) -> ReadSignal<Vec<(SampleId, SampleFrame)>> {
        self.state.sample_head.read_only()
    }
    pub(super) fn position(&self) -> ReadSignal<Option<SongTick>> {
        self.state.position.read_only()
    }
    pub(super) fn repeat(&self) -> Signal<bool> {
        self.state.repeat.clone()
    }
    pub(super) fn repeat_changed(&self, on: bool) {
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Arrangement { repeat, .. } = &press.source
        {
            repeat.store(on, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub(super) fn running_revision(&self) -> Option<ProjectRevision> {
        self.state
            .running_snapshot
            .borrow()
            .as_ref()
            .map(ProjectSnapshot::revision)
    }

    pub(super) fn playing_arrangement(&self) -> bool {
        self.state
            .current
            .borrow()
            .as_ref()
            .is_some_and(|p| matches!(p.source, Source::Arrangement { .. }))
    }

    fn wake_ui(&self) {
        // Signal writes are forbidden in some teardown phases. The mailbox
        // outlives the widget. Full coalesces resets, closed means no UI.
        match self.resets.sender().send(()) {
            Ok(()) | Err(pert_ui::SendError::Full(()) | pert_ui::SendError::Closed(())) => {}
        }
    }
    pub(super) fn output_changed(&self) -> Result<(), RuntimeError> {
        self.coordinator.cancel();
        self.state.finish_cancel(false)?;
        if let Some(press) = self.invalidate() {
            // Hold may already be armed for the next key during this tail.
            self.state
                .cancelled
                .replace(Some((press, "Preview stopped".into())));
            self.state.finish_cancel(false)?;
        }
        Ok(())
    }

    pub(super) fn stop_token(&self) -> Rc<()> {
        self.stop_token.borrow().clone()
    }
    pub(super) fn monitor(
        &self,
        pitch: MidiNote,
        velocity: Option<perty_project::notes::NoteVelocity>,
    ) {
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Pattern(_, _, sequence) = &press.source
        {
            sequence.monitor(pitch, velocity, press.output.as_deref());
        }
    }
    pub(super) fn release_monitor(&self) {
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Pattern(_, _, sequence) = &press.source
        {
            sequence.release_keys(press.output.as_deref());
        }
    }
    pub(super) fn looping(&self) -> bool {
        self.state
            .current
            .borrow()
            .as_ref()
            .is_some_and(|p| matches!(p.source, Source::Pattern(..)))
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _retired = self.invalidate();
    }
}

#[cfg(test)]
mod tests;

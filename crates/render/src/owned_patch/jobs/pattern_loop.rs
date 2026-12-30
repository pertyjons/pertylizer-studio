//! Shared project-tempo pattern loop playback, authoritative audible clock,
//! mid-pass schedule splicing, live monitoring, and temporary take overlay handoff.
//!
//! Designed as the canonical Core runtime for Tracker T4–T5 and Piano Roll so both
//! views share one tempo-exact clock, one full-pattern reader, and one audio session
//! without artificial gate shortening or double playback across take commits.
//!
//! **Threading contract:** [`PatternLoopPlayback`] is a **cold producer-thread owner**
//! (like [`super::arrangement_playback::ArrangementPlayback`] and [`super::audition::Audition`]).
//! It is never called on the real-time hardware audio callback thread; the producer thread
//! renders blocks into a lock-free ring buffer drained by the device callback.
mod classify;
mod clock;
mod continuity;
mod monitor;
mod parameters;
mod position;
mod prepare;
mod queue;
mod recording;
mod render;
mod report;
mod schedule;
mod transport;
mod update;
use classify::{InstrumentUpdates, classify_update, pattern_is_pass_varying};
pub use classify::{
    PatternUpdateClassification, classify_pattern_update, instrument_compiles_seed,
};
pub use clock::LoopClock;
pub use position::{
    LoopPassIndex, LoopPosition, LoopWrapCount, MappedInputPosition, PatternLoopWindow,
    RenderDeadlineCheck,
};
use queue::{EventSerial, PendingOutcome, QueueOutcome};
use report::monitor_refusal_from_diag;
pub use report::{
    ArticulationRejectionReason, LoopEventDiagnostic, LoopEventReason, LoopEventSource,
    MonitorDispatchOutcome, MonitorRefusalReason, OverlayUpdateReport, PatternLoopProgress,
    PatternPlaybackDiagnostic, PatternUpdateOutcome, PatternUpdateReport,
};
use schedule::{
    ArticulationKey, CompiledInterval, CompiledSchedule, ScheduleContext, ScheduledEdge,
    SoundingSeqNote, compile_overlay_only_schedule, compile_schedule, mapped_key_for_note,
};
pub use schedule::{OverlayNote, OverlayTakeId};

use super::{
    MidiVelocityByte, grid_refusal,
    live_parameters::{LiveParameterTable, LiveParameterTarget, ParameterValue},
    loop_record::{
        ActiveLoopRecorder, CaptureEventDisposition, CaptureSourceEvent, CaptureSourceInitialState,
        CapturedInputOutcome, LiveTakePreview, LoopRecordConfig, LoopRecordSealReason,
        RecordingSourceId, SealedLoopTake,
    },
    observation::ObservationMap,
    offline_export, preparation,
};
use crate::owned_patch::{GraphRoute, MixPolicy, NativeLimits, compile_route, sources};
use perty_core::{DeviceSampleRate, MidiNote, Semitones};
use perty_engine::{
    articulation::{
        ArticulationError, GlideInterpolation, GlideSource, NoteArticulation,
        PreparedVoiceArticulation, VibratoShape,
    },
    host::{
        ConnectionGeneration,
        live::{AuditionId, AuditionOutcome, LiveInputError, LiveInputStream, UpdateVersion},
    },
    midi_input::Midi1Input,
    observe::{ObservationSubscriptions, TelemetryConsumer, TelemetryTransport},
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{
        ChannelLayout, EventCount, PreparedBytes, ProjectionTickCount, SampleRate, TapCount,
        VoiceCount,
    },
    render::AudioBlockMut,
    tempo::{MusicalTick, TempoMap},
    tick_projection::ProjectionTable,
    time::{FrameCount, FrameDelta, PlanPosition, QUANTUM_FRAMES, SampleTime},
};
use perty_project::{
    authoring::{
        jobs::{JobError, JobStage},
        operations::NoteCommitMode,
        recording::{
            LoopCommitDraft, LoopCommitPreview, OwnedLoopNoteProjection, RecordingLimits,
            preview_loop_commit,
        },
        revision::{ProjectRevision, ProjectSnapshot},
    },
    automation::SongTick,
    identity::{GraphId, InstrumentId, NoteId, PatternId},
    note_grid::NoteGridConfig,
    note_intervals::{NoteIntervalDisposition, NoteIntervalRelease, NoteIntervalSuppression},
    note_script::NoteScriptDiagnostic,
    note_transforms::NoteMaterialCount,
    notes::{ClipTick, NoteVelocity, TickSpan},
    occurrence::{LocalNoteTick, LogicalNoteOccurrence, NoteOrigin, TransportPass},
    pattern_source::PatternSourceRequest,
    patterns::{ClipLength, Pattern},
    placement_source::NoteStreamBoundary,
    sampling::KeyRange,
};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

const HOST_BYTES: PreparedBytes = PreparedBytes::measured(128 << 20);
const LIVE_EVENT_QUOTA: EventCount = EventCount::measured(128);
const MAX_PROJECTION_TICKS: ProjectionTickCount = ProjectionTickCount::measured(1_048_576);
const PROJECTION_TABLE_BYTES: PreparedBytes = PreparedBytes::measured(16 << 20);

fn rendering(reason: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: reason.to_string(),
    }
}

/// Shared project-tempo pattern loop player with live monitoring, mid-pass splicing,
/// temporary take overlays, canonical Note Grid / ornament / expression evaluation,
/// and exact authored retrigger timing.
///
/// Cold producer-thread owner only; never call on the hardware audio callback thread.
#[must_use]
pub struct PatternLoopPlayback {
    stream: LiveInputStream,
    plan: CompiledPlan,
    host: HostProfile,
    limits: NativeLimits,
    observation: ObservationMap,
    observers: Option<ObservationSubscriptions>,
    snapshot: ProjectSnapshot,
    pattern: PatternId,
    instrument: InstrumentId,
    clock: LoopClock,
    pass_varying: bool,
    prepared_pass: LoopPassIndex,
    range: KeyRange,
    transpose: Semitones,
    tuning: perty_engine::tuning::PreparedTuning,
    voices: VoiceCount,
    params: LiveParameterTable,
    param_warning: Option<String>,
    version: Option<UpdateVersion>,
    active_overrides: BTreeMap<LiveParameterTarget, ParameterValue>,
    active_recording: Option<ActiveLoopRecorder>,
    sealed_recording: Option<SealedLoopTake>,
    next_recording_source_gen: u64,
    seq_source: ConnectionGeneration,
    monitor_source: ConnectionGeneration,
    seq_serial: EventSerial,
    monitor_serial: EventSerial,
    pending_outcomes: Vec<PendingOutcome>,
    pending_seq_releases: Vec<SoundingSeqNote>,
    pending_monitor_releases: Vec<MidiNote>,
    overlays: BTreeMap<OverlayTakeId, Vec<OverlayNote>>,
    intervals: Vec<CompiledInterval>,
    edges: Vec<ScheduledEdge>,
    diagnostics: Vec<PatternPlaybackDiagnostic>,
    chase_after_seek: bool,
    /// The time of the first notes of the last seek. Until the stream has passed it, none of
    /// them has sounded.
    chased_at: Option<SampleTime>,
    /// The stream time of the next loop frame.
    ///
    /// The renderer computes whole quanta, so its clock can be ahead of the frames that were
    /// handed out, by a different amount for each block. The sequenced events follow this
    /// time instead. It never goes back and keeps every distance between two events, and all
    /// events of earlier frames are before it.
    next_frame_at: SampleTime,
    sounding_seq: Vec<SoundingSeqNote>,
    active_monitor: BTreeMap<MidiNote, usize>,
    playing: bool,
    faulted: bool,
}

impl PatternLoopPlayback {
    pub const fn snapshot_revision(&self) -> ProjectRevision {
        self.snapshot.revision()
    }

    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }

    pub const fn instrument(&self) -> InstrumentId {
        self.instrument
    }

    pub const fn voices(&self) -> VoiceCount {
        self.voices
    }

    pub const fn clock(&self) -> &LoopClock {
        &self.clock
    }

    pub fn clock_mut(&mut self) -> &mut LoopClock {
        &mut self.clock
    }

    #[must_use]
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    pub fn observation(&self) -> &ObservationMap {
        &self.observation
    }

    pub fn diagnostics(&self) -> &[PatternPlaybackDiagnostic] {
        &self.diagnostics
    }

    /// Advance confirmed audio-device consumption and check audible-frontier recording pass
    /// limits (`TAKE-INV-004`). Prefer this over mutating `clock_mut()` directly while armed.
    pub fn record_consumed_frames(&mut self, consumed: FrameCount) -> Result<(), JobError> {
        self.clock.record_consumed_frames(consumed)?;
        self.observe_recording_progress()
    }

    pub const fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn active_sequenced_notes(&self) -> usize {
        self.sounding_seq.len()
    }

    pub fn active_monitored_notes(&self) -> usize {
        self.active_monitor.values().sum()
    }

    pub fn pending_release_count(&self) -> usize {
        self.pending_seq_releases.len() + self.pending_monitor_releases.len()
    }

    /// Arm lock-free cross-thread telemetry streaming over this session's declared taps.
    pub fn enable_telemetry(
        &mut self,
        slot_capacity: TapCount,
    ) -> Result<TelemetryConsumer, JobError> {
        let mut store =
            ObservationSubscriptions::prepare(&self.host, &self.plan).map_err(preparation)?;
        let (producer, consumer) =
            TelemetryTransport::prepare(&self.host, &self.plan, slot_capacity)
                .map_err(preparation)?;
        store.attach_telemetry(producer);
        self.observers = Some(store);
        Ok(consumer)
    }

    /// Terminal cancellation by the sole render owner after stopping its render loop.
    pub fn interrupt(mut self) -> Result<(), JobError> {
        self.cancel_pending()
    }
}

fn mint_loop_sources() -> Result<(ConnectionGeneration, ConnectionGeneration), JobError> {
    Ok((
        ConnectionGeneration::issue().map_err(preparation)?,
        ConnectionGeneration::issue().map_err(preparation)?,
    ))
}

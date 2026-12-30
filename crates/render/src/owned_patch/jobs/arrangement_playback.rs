//! Real-time streaming arrangement playback with live parameter updates and
//! seamless Q-frame crossfade replacement on structural edits.
mod meters;
pub use meters::{MeterInterval, MeterReading, MixerLevels, StereoPeak};
mod parameters;
mod position;
mod program;
mod render;
mod replace;
use parameters::{ActiveOverride, DeferredOverride, next_version};
use program::GridLfos;
pub use program::PreparedArrangementProgram;
pub use render::ArrangementProgress;
use replace::PendingReplacement;
pub use replace::{ReplaceAttempt, ReplaceCompiledAttempt, ReplacementStatus};

use super::live_parameters::{LiveParameterTable, LiveParameterTarget, ParameterValue};
use super::observation::ObservationMap;
use super::{grid_refusal, offline_export, preparation, selected_sources};
use crate::owned_patch::{MixPolicy, NativeProgram, compile, missing, sources};
use perty_core::DeviceSampleRate;
use perty_engine::{
    host::{
        live::{LiveInputError, UpdateStatus, UpdateVersion},
        session::{
            PlaybackState, SessionCommandCapacity, SessionLimits, SessionOutcome,
            transfer::{
                PreparedSessionCommand, SessionAudio, SessionControl, SessionTransferLimits,
                replacement::{
                    ObservationAdmission, PlanReplacementOutcome, PreparedPlanReplacement,
                    RunningEditMode, RunningReplacementRequest,
                },
            },
        },
    },
    ir::NodeId as CoreNode,
    logical::{DerivedNodeIdentity, DerivedNodeRole},
    observe::{ObservationSubscriptions, TelemetryConsumer, TelemetryTransport},
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{ChannelLayout, EventCount, PreparedBytes, TapCount},
    render::AudioBlockMut,
    schedule::exact::AdmittedExactCompiledStream,
    tempo::{MusicalTick, TempoMap},
    time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime},
};
use perty_project::{
    authoring::{
        jobs::{JobError, JobStage},
        revision::ProjectSnapshot,
    },
    automation::SongTick,
};
use std::collections::BTreeMap;

const PARAM_BUDGET: PreparedBytes = PreparedBytes::measured(4 << 20);
const OBSERVATION_HANDOFF_BUDGET: PreparedBytes = PreparedBytes::measured(1 << 20);
const REPLACEMENT_TIMELINE_LIMIT: u32 = 131_072;

fn rendering(reason: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: reason.to_string(),
    }
}

fn align_up_quantum(frames: u64) -> Result<u64, JobError> {
    let q = u64::from(QUANTUM_FRAMES);
    frames
        .checked_add(q - 1)
        .map(|n| (n / q) * q)
        .ok_or(JobError::Limit("playback quantum alignment"))
}

fn session_transfers() -> Result<SessionTransferLimits, JobError> {
    Ok(SessionTransferLimits {
        session: SessionLimits {
            commands: SessionCommandCapacity::new(8).map_err(preparation)?,
            command_bytes: PreparedBytes::limit(1 << 20).map_err(preparation)?,
        },
        control_bytes: PreparedBytes::limit(128 << 20).map_err(preparation)?,
    })
}

/// Live, streaming arrangement owner driven block-by-block on a single cold worker thread.
/// Unlike [`super::ArrangementPreview`], this renders on demand with zero full-song PCM buffer,
/// supports live quantum-rate parameter edits without recompilation, and swaps in compiled
/// structural edits with a one-quantum crossfade while retaining the incumbent plan on error.
#[must_use]
pub struct ArrangementPlayback {
    control: SessionControl,
    audio: SessionAudio,
    plan: std::sync::Arc<CompiledPlan>,
    clock: TempoMap,
    end_tick: SongTick,
    end_frame: FrameCount,
    rate: DeviceSampleRate,
    host: HostProfile,
    transfers: SessionTransferLimits,
    params: LiveParameterTable,
    observation: ObservationMap,
    meters: Option<meters::Meters>,
    lfos: GridLfos,
    observers: Option<ObservationSubscriptions>,
    /// Taps that armed telemetry may still subscribe. Meters leave them free.
    telemetry_taps: Option<TapCount>,
    param_warning: Option<String>,
    version: Option<UpdateVersion>,
    /// Live overrides currently active on the playing session, republished after any
    /// `prepare_play_at` activation (seek or loop wrap) so `catch_up` cannot clobber them.
    active_overrides: BTreeMap<LiveParameterTarget, ActiveOverride>,
    pending_replacement: Option<PendingReplacement>,
    /// Total audio frames pulled from `self.audio` (including discarded loop-overshoot carry).
    /// Satisfies `audio_frames_pulled + carry_frames == audio.clock() + QUANTUM_FRAMES`.
    audio_frames_pulled: u64,
    /// Value of `audio_frames_pulled` where `active_start_frame` begins.
    active_origin_output: u64,
    active_start_frame: u64,
    /// Latest seek requested while transport was busy; coalesces rapid scrubs and dispatches
    /// at the next eligible quantum boundary.
    requested_seek: Option<SongTick>,
    /// Pending jump (seek) scheduled for a future quantum boundary.
    pending_jump: Option<(u64, u64)>,
    finished: bool,
    retired: bool,
}

impl ArrangementPlayback {
    /// Compile and arm a live streaming arrangement starting at bar 1 (`SongTick::new(0)`).
    pub fn prepare(snapshot: &ProjectSnapshot, rate: DeviceSampleRate) -> Result<Self, JobError> {
        let compiled = PreparedArrangementProgram::compile(snapshot, rate)?;
        Self::prepare_compiled(compiled)
    }

    /// Arm a live streaming arrangement from an off-thread [`PreparedArrangementProgram`].
    pub fn prepare_compiled(compiled: Box<PreparedArrangementProgram>) -> Result<Self, JobError> {
        let PreparedArrangementProgram {
            plan,
            stream,
            clock,
            end_tick,
            end_frame,
            mut params,
            observation,
            lfos,
            missing: mut param_warning,
            host,
            rate,
        } = *compiled;
        let transfers = session_transfers()?;
        let active_plan = std::sync::Arc::clone(&plan);
        let (mut control, mut audio) =
            SessionControl::prepare_exact(plan, stream, host, transfers).map_err(preparation)?;

        if !params.is_empty()
            && let Err(error) = audio.prepare_parameters(params.slots(), PARAM_BUDGET)
        {
            params.clear();
            param_warning = Some(format!("Live arrangement parameters unavailable: {error}"));
        }

        let play = control
            .prepare_play(SampleTime::ZERO)
            .map_err(preparation)?;
        audio
            .enqueue(play)
            .map_err(|(_, error)| preparation(error))?;

        Ok(Self {
            control,
            audio,
            plan: active_plan,
            clock,
            end_tick,
            end_frame,
            rate,
            host,
            transfers,
            params,
            observation,
            meters: None,
            lfos,
            observers: None,
            telemetry_taps: None,
            param_warning,
            version: None,
            active_overrides: BTreeMap::new(),
            pending_replacement: None,
            audio_frames_pulled: 0,
            active_origin_output: u64::from(QUANTUM_FRAMES),
            active_start_frame: 0,
            requested_seek: None,
            pending_jump: None,
            finished: false,
            retired: false,
        })
    }

    pub const fn rate(&self) -> DeviceSampleRate {
        self.rate
    }

    pub const fn end_tick(&self) -> SongTick {
        self.end_tick
    }

    pub const fn end_frame(&self) -> FrameCount {
        self.end_frame
    }

    /// Output origin of the current contiguous musical interval. A seek or wrap
    /// changes this when it takes effect, including seeks deferred during a swap.
    pub const fn observation_origin(&self) -> FrameCount {
        FrameCount::new(self.active_origin_output)
    }

    /// Compiled Sound Core plan currently active on this arrangement playback session.
    ///
    /// While a running replacement crossfade is active, returns the incoming successor plan
    /// so new telemetry subscriptions align with the already-switched producer.
    #[must_use]
    pub fn plan(&self) -> &CompiledPlan {
        match &self.pending_replacement {
            Some(pending) if pending.fading => &pending.plan,
            _ => &self.plan,
        }
    }

    /// Resolved authored-to-tap map for the currently active arrangement plan.
    ///
    /// While a running replacement crossfade is active, returns the incoming successor map.
    pub fn observation(&self) -> &ObservationMap {
        match &self.pending_replacement {
            Some(pending) if pending.fading => &pending.observation,
            _ => &self.observation,
        }
    }

    /// Arm lock-free cross-thread telemetry streaming over this session's declared taps.
    ///
    /// Returns the non-real-time [`TelemetryConsumer`] that can subscribe, unsubscribe, and
    /// read decimated tap frames concurrently while [`Self::render`] runs. Survives running
    /// structural plan replacements automatically.
    pub fn enable_telemetry(
        &mut self,
        slot_capacity: TapCount,
    ) -> Result<TelemetryConsumer, JobError> {
        if self.meters.is_some() || self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot enable telemetry while a plan replacement is in flight",
            ));
        }
        let mut store =
            ObservationSubscriptions::prepare(&self.host, &self.plan).map_err(preparation)?;
        let (producer, consumer) =
            TelemetryTransport::prepare(&self.host, &self.plan, slot_capacity)
                .map_err(preparation)?;
        store.attach_telemetry(producer);
        self.observers = Some(store);
        self.telemetry_taps = Some(slot_capacity);
        Ok(consumer)
    }

    fn drain_completed(&mut self) -> Result<(), JobError> {
        while let Some(completed) = self.audio.take_completed() {
            let receipt = self
                .control
                .collect(completed)
                .map_err(|(_, error)| rendering(error))?;
            if let SessionOutcome::Refused(reason) = receipt.outcome {
                return Err(rendering(format!("Session command refused: {reason}")));
            }
        }
        Ok(())
    }

    /// Orderly teardown after rendering stops, reporting any retirement failure.
    pub fn stop(mut self) -> Result<(), JobError> {
        self.retire()
    }

    fn retire(&mut self) -> Result<(), JobError> {
        if self.retired {
            return Ok(());
        }
        self.retired = true;
        let mut first_error: Option<JobError> = None;
        let mut record = |error: JobError| {
            if first_error.is_none() {
                first_error = Some(error);
            }
        };

        if let Some(mut pending) = self.pending_replacement.take() {
            if pending.fading && pending.candidate.outcome().is_none() {
                let interrupt_result = if let Some(observers) = self.observers.as_mut() {
                    self.audio
                        .interrupt_running_reset_observed_after_quiescence(
                            &mut pending.candidate,
                            observers,
                        )
                } else {
                    self.audio
                        .interrupt_running_reset_after_quiescence(&mut pending.candidate)
                };
                if let Err(error) = interrupt_result {
                    record(rendering(error));
                }
                if let Err((_, error)) = self.control.collect_replacement(pending.candidate) {
                    record(rendering(error));
                }
            } else if pending.candidate.outcome().is_some() {
                if let Err((_, error)) = self.control.collect_replacement(pending.candidate) {
                    record(rendering(error));
                }
            } else if let Err((_, error)) = self.control.cancel_replacement(pending.candidate) {
                record(rendering(error));
            }
        }
        if let Some(observers) = self.observers.as_mut() {
            observers.end();
        }
        if let Err(error) = self.audio.close_after_quiescence() {
            record(rendering(error));
        }
        while let Some(completed) = self.audio.take_completed() {
            if let Err((_, error)) = self.control.collect(completed) {
                record(rendering(error));
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for ArrangementPlayback {
    fn drop(&mut self) {
        let _ = self.retire();
    }
}

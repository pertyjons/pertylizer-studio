//! Revision-pinned native render, analysis, WAV export and conversion jobs.
mod grid_refusal;
mod options;
mod velocity;
pub use velocity::MidiVelocityByte;
mod render;
mod result;
use super::*;
#[cfg(test)]
use options::NativeJobProbe;
pub use options::{
    AudioJobKind, NativeAudioOptions, NativeHostSettings, NativeJobOptions, NativeJobRequest,
    ResultQualificationCount,
};
use render::{render_block, run_audio, start_exact};
pub use result::{
    NativeAudioResult, NativeJobOutput, NativeJobResult, OfflineRenderer, SignalMagnitude,
};
pub mod conversion;
pub mod wav;
use perty_core::DeviceSampleRate;
use perty_engine::{
    host::session::transfer::{SessionAudio, SessionControl, SessionTransferLimits},
    render::AudioBlockMut,
    sample::selection::SelectionLimits,
    time::{FrameCount, SampleTime},
};
use perty_project::{
    assets::PcmShape,
    authoring::{
        application::ApplicationService,
        jobs::*,
        revision::{ExpectedRevision, ProjectRevision},
    },
    automation::SongTick,
    identity::PlacementId,
    occurrence::{PlacementPass, TransportPass},
    timeline::Placement,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub type NativeJobs = JobRegistry<(), NativeJobOptions, NativeJobResult>;
type Context = WorkerContext<(), NativeJobOptions, NativeJobResult>;

fn preparation(error: impl std::fmt::Display) -> JobError {
    JobError::Preparation(error.to_string())
}
/// Where one pass of a clip ends in the song, or none when the clip has no such pass.
fn pass_end(
    snapshot: &ProjectSnapshot,
    placement: PlacementId,
    pass: PlacementPass,
) -> std::result::Result<Option<i128>, JobError> {
    match snapshot.document().placement_clock_binding(placement, pass) {
        Ok(binding) if binding.local_end().get() > 0 => Ok(Some(
            binding
                .song_tick(binding.local_end())
                .map_err(preparation)?
                .as_i128(),
        )),
        Err(perty_project::note_placement_clock::PlacementNoteClockError::Unoccupied {
            ..
        }) => Ok(None),
        _ => Err(JobError::Preparation(
            "offline placement clock is invalid".into(),
        )),
    }
}

/// What a Mod Grid can change or listen to while this arrangement plays.
pub fn mod_grid_reach(
    snapshot: &ProjectSnapshot,
) -> std::result::Result<ModGridReach<'_>, JobError> {
    let (_, _, limits) = offline_export::settings(DeviceSampleRate::DVD_QUALITY)?;
    let mut placed = BTreeSet::new();
    for placement in &snapshot.document().data().placements {
        if let Placement::Pattern(placement) = placement
            && pass_end(snapshot, placement.id, PlacementPass::new(0))?.is_some()
        {
            placed.insert(placement.track);
        }
    }
    Ok(ModGridReach::new(snapshot, &placed, &limits))
}

fn selected_sources(
    snapshot: &ProjectSnapshot,
    options: &NativeJobRequest,
) -> std::result::Result<Vec<PlacementSourceRequest>, JobError> {
    let data = snapshot.document().data();
    if data
        .transport
        .loop_region
        .is_some_and(|region| region.enabled)
    {
        return Err(JobError::Preparation(
            "offline transport loops are unsupported".into(),
        ));
    }
    let mut requests = Vec::new();
    for placement in &data.placements {
        let Placement::Pattern(placement) = placement else {
            continue;
        };
        let mut ordinal = 0_u64;
        loop {
            let pass = PlacementPass::new(ordinal);
            let Some(extent) = pass_end(snapshot, placement.id, pass)? else {
                break;
            };
            if requests.len() == options.limits.passes.get() {
                return Err(JobError::Limit("offline placement passes"));
            }
            requests.push(PlacementSourceRequest::new(
                placement.id,
                pass,
                TransportPass::new(0),
                SongTick::new(
                    options
                        .source_stop
                        .as_u64()
                        .max(u64::try_from(extent.max(0)).map_err(preparation)?),
                ),
            ));
            ordinal = ordinal
                .checked_add(1)
                .ok_or(JobError::Limit("placement pass ordinal"))?;
        }
    }
    Ok(requests)
}
pub fn admit<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    options: NativeJobRequest,
) -> std::result::Result<JobId, JobError> {
    match (options.kind, &options.destination) {
        (AudioJobKind::ExportWav | AudioJobKind::ExportNewWav, Some(_))
        | (AudioJobKind::Render | AudioJobKind::Analyze, None) => {}
        _ => {
            return Err(JobError::Preparation(
                "only WAV export requires an output destination".into(),
            ));
        }
    }
    let frames = usize::try_from(options.shape.frames().as_u64())
        .map_err(|_| JobError::Limit("offline frame address"))?;
    let current = service.read();
    let snapshot = current.snapshot();
    if snapshot.revision().expected() != expected {
        return Err(JobError::Revision);
    }
    let host = options.host.prepare(options.shape)?;
    check_pcm_profile(host, &options.limits).map_err(preparation)?;
    let _requests = selected_sources(snapshot, &options)?;
    let map = sources::tempo(snapshot, host, options.limits.clock).map_err(preparation)?;
    let stop = map
        .position_of(perty_engine::tempo::MusicalTick::new(
            options.source_stop.as_u64(),
        ))
        .map_err(preparation)?;
    if stop.as_u64() < options.shape.frames().as_u64() {
        return Err(JobError::Preparation(
            "offline source stop does not cover requested render".into(),
        ));
    }
    let samples = frames
        .checked_mul(2)
        .ok_or(JobError::Limit("offline samples"))?;
    let pcm_bytes = samples
        .checked_mul(size_of::<f32>())
        .ok_or(JobError::Limit("offline PCM bytes"))?;
    if matches!(
        options.kind,
        AudioJobKind::ExportWav | AudioJobKind::ExportNewWav
    ) {
        let riff_bytes = pcm_bytes
            .checked_add(128)
            .ok_or(JobError::Limit("WAV RIFF bytes"))?;
        u32::try_from(riff_bytes).map_err(|_| JobError::Limit("WAV RIFF bytes"))?;
    }
    let qualifications = options
        .qualifications
        .get()
        .checked_mul(size_of::<Disposition>())
        .ok_or(JobError::Limit("native result qualifications"))?;
    let retained = size_of::<NativeJobResult>()
        .checked_add(size_of::<NativeAudioResult>())
        .ok_or(JobError::Limit("offline result bytes"))?
        .checked_add(qualifications)
        .ok_or(JobError::Limit("offline result bytes"))?
        .checked_add(match options.kind {
            AudioJobKind::Render | AudioJobKind::ExportWav | AudioJobKind::ExportNewWav => {
                pcm_bytes
            }
            AudioJobKind::Analyze => 0,
        })
        .ok_or(JobError::Limit("offline result bytes"))?;
    let outputs = options.destination.iter().cloned().collect();
    jobs.admit_canonical(
        service,
        expected,
        JobRequest {
            options: NativeJobOptions::Audio(Box::new(NativeAudioOptions {
                request: options,
                host,
            })),
            result_reservation: JobBytes::new(retained),
            items: WorkCount::new(0),
            frames: WorkCount::new(frames),
            outputs,
        },
        run,
    )
}

fn run(context: Context) -> std::result::Result<NativeJobResult, JobError> {
    context.checkpoint()?;
    let admitted = context.options()?;
    match admitted.as_ref() {
        NativeJobOptions::Audio(options) => {
            run_audio(&context, &options.request, options.host).map(NativeJobResult::Audio)
        }
        NativeJobOptions::WaveConversion(request) => {
            conversion::run(&context, *request).map(NativeJobResult::WaveConversion)
        }
        NativeJobOptions::PatternAnalysis(request) => {
            pattern_jobs::run_pattern_analysis(&context, *request)
                .map(NativeJobResult::PatternAnalysis)
        }
        NativeJobOptions::PatternSvg(request) => {
            pattern_jobs::run_pattern_svg(&context, *request).map(NativeJobResult::PatternSvg)
        }
    }
}

pub mod loop_take;
pub(crate) mod offline_export;
pub use offline_export::admit_arrangement_analysis;
pub use offline_export::{ArrangementPreview, admit_wav, arrangement_end, inspect_arrangement};
pub mod pattern_jobs;
pub use pattern_jobs::{
    MAX_PATTERN_JOB_DIAGNOSTICS, MAX_PATTERN_JOB_FRAMES, MAX_SVG_JOB_BYTES, PatternAudioJobRequest,
    PatternAudioJobResult, PatternJobFrameLimit, PatternSvgJobRequest, PatternSvgJobResult,
    PatternVizView, admit_pattern_analysis, admit_pattern_svg,
};
pub mod live_parameters;
pub use live_parameters::{LiveParameterTarget, ParameterValue, SendParameter};
pub mod observation;
pub use observation::{ObservationMap, ObservationTarget, ObserverNodeIntent, mod_grid_signals};
pub mod observation_hub;
pub use observation_hub::{
    LiveObservationHub, MixerSubscriptionReport, ObservationHubError, PlanSyncReport,
    TargetMeterSnapshot, TargetTelemetryStatus,
};
pub mod arrangement_note;
pub use arrangement_note::{ArrangementNote, ArrangementNoteRequest, needs_arrangement};
pub mod arrangement_playback;
pub use arrangement_playback::{
    ArrangementPlayback, ArrangementProgress, PreparedArrangementProgram, ReplaceAttempt,
    ReplaceCompiledAttempt, ReplacementStatus,
};
pub mod loop_record;
pub use loop_record::{
    CaptureEventDisposition, CaptureSourceEvent, CaptureSourceInitialState, CapturedInputOutcome,
    LiveHeldNote, LiveTakePreview, LoopRecordConfig, LoopRecordSealReason, RecordingSourceId,
    SealedLoopTake,
};
pub mod pattern_loop;
pub use pattern_loop::{
    ArticulationRejectionReason, LoopClock, LoopEventDiagnostic, LoopEventReason, LoopEventSource,
    LoopPassIndex, LoopPosition, LoopWrapCount, MappedInputPosition, MonitorDispatchOutcome,
    MonitorRefusalReason, OverlayNote, OverlayTakeId, OverlayUpdateReport, PatternLoopPlayback,
    PatternLoopProgress, PatternLoopWindow, PatternPlaybackDiagnostic,
    PatternReplaceCompiledAttempt, PatternUpdateClassification, PatternUpdateOutcome,
    PatternUpdateReport, PreparedPatternLoopProgram, RenderDeadlineCheck, classify_pattern_update,
    instrument_compiles_seed,
};

#[cfg(test)]
mod tests;

pub mod audition;

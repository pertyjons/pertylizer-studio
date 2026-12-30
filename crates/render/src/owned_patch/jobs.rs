//! Compiling and playing the arrangement, and exporting it to a WAV file as a job.
mod grid_refusal;
pub(super) use grid_refusal::compilation as explain;
mod options;
mod velocity;
pub use velocity::MidiVelocityByte;
mod render;
mod result;
use super::*;
#[cfg(test)]
use options::NativeJobProbe;
pub use options::{
    NativeAudioOptions, NativeHostSettings, NativeJobRequest, ResultQualificationCount,
};
use render::{render_block, run_audio, start_exact};
pub use result::NativeAudioResult;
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
use std::collections::BTreeSet;

pub type NativeJobs = JobRegistry<NativeAudioOptions, NativeAudioResult>;
type Context = WorkerContext<NativeAudioOptions, NativeAudioResult>;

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
fn admit<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    options: NativeJobRequest,
    destination: std::path::PathBuf,
) -> std::result::Result<JobId, JobError> {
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
    let riff_bytes = pcm_bytes
        .checked_add(128)
        .ok_or(JobError::Limit("WAV RIFF bytes"))?;
    u32::try_from(riff_bytes).map_err(|_| JobError::Limit("WAV RIFF bytes"))?;
    let qualifications = options
        .qualifications
        .get()
        .checked_mul(size_of::<Disposition>())
        .ok_or(JobError::Limit("native result qualifications"))?;
    // The samples are held in memory until the file is written.
    let retained = size_of::<NativeAudioResult>()
        .checked_add(qualifications)
        .and_then(|bytes| bytes.checked_add(pcm_bytes))
        .ok_or(JobError::Limit("offline result bytes"))?;
    jobs.admit_canonical(
        service,
        expected,
        JobRequest {
            options: NativeAudioOptions {
                request: options,
                host,
            },
            result_reservation: JobBytes::new(retained),
            items: WorkCount::new(0),
            frames: WorkCount::new(frames),
            outputs: vec![destination],
        },
        run,
    )
}

fn run(context: Context) -> std::result::Result<NativeAudioResult, JobError> {
    context.checkpoint()?;
    let options = context.options()?;
    run_audio(&context, &options.request, options.host)
}

pub(crate) mod offline_export;
pub use offline_export::{ArrangementPreview, admit_wav, arrangement_end, inspect_arrangement};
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
    PatternLoopProgress, PatternLoopWindow, PatternPlaybackDiagnostic, PatternUpdateClassification,
    PatternUpdateOutcome, PatternUpdateReport, RenderDeadlineCheck, classify_pattern_update,
    instrument_compiles_seed,
};

#[cfg(test)]
mod tests;

pub mod audition;

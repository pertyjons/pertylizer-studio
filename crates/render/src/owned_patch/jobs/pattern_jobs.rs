//! Revision-pinned asynchronous pattern audio analysis and deterministic 2D SVG
//! visualization jobs executed on the shared [`NativeJobs`] registry (`ADR-0028`, `MCP-05`).
mod diagnostics;
mod measure;
mod render;
mod request;
mod result;
use diagnostics::push_bounded_playback_diagnostics;
pub(crate) use diagnostics::{playback_diagnostic_heap_capacity, playback_diagnostic_text_len};
pub(crate) use measure::measure_pattern_pcm;
use measure::measure_pattern_pcm_with_progress;
use render::render_pattern_pcm_cancellable;
pub(crate) use render::render_pattern_svg_from_pcm;
pub use request::{
    PatternAudioJobRequest, PatternJobFrameLimit, PatternSvgJobRequest, PatternVizView,
    admit_pattern_analysis, admit_pattern_svg,
};
pub use result::{PatternAudioJobResult, PatternSvgJobResult};

use super::{Context, NativeJobOptions, NativeJobResult, NativeJobs, preparation};
use crate::{
    analysis::{
        FftSize, LevelMeterAnalyzer, LevelMeterConfig, LevelReading, SpectrumAnalyzer,
        SpectrumConfig, StereoMetrics, TunerAnalyzer, TunerConfig, VectorscopeAnalyzer,
        VectorscopeConfig, WaveformMipmap, WindowFunction,
    },
    owned_patch::jobs::pattern_loop::{PatternLoopPlayback, PatternPlaybackDiagnostic},
    viz::{
        LevelMeterViewSpec, SpectrumViewSpec, VectorscopeViewSpec, VizScene, WaveformBucketCount,
        WaveformChannel, WaveformFrame, WaveformViewSpec, build_level_meter_scene,
        build_spectrum_scene, build_tuner_scene, build_vectorscope_scene,
        build_waveform_overview_scene,
    },
};
use perty_core::{DeviceSampleRate, Hertz};
use perty_engine::{quantities::SampleRateRange, time::FrameCount};
use perty_project::{
    authoring::{
        application::ApplicationService,
        jobs::{
            JobBytes, JobCapture, JobError, JobId, JobMaterial, JobProgress, JobRequest, JobStage,
            OutputDigest, WorkCount, WorkUnit,
        },
        revision::{ExpectedRevision, ProjectRevision, ProjectSnapshot},
    },
    identity::{InstrumentId, PatternId},
};
use sha2::{Digest, Sha256};

/// Maximum frames rendered by a single bounded pattern audio/SVG job (10 s at 48 kHz).
pub const MAX_PATTERN_JOB_FRAMES: usize = 480_000;

/// Maximum playback diagnostics retained in a bounded pattern audio analysis job result.
pub const MAX_PATTERN_JOB_DIAGNOSTICS: usize = 64;

/// Maximum total owned heap string bytes retained across playback diagnostics in a bounded
/// pattern audio analysis job result (`JOB-INV-019`, `MCP-INV-003`).
pub const MAX_PATTERN_JOB_DIAGNOSTIC_TEXT_BYTES: usize = 4_096;

/// Maximum UTF-8 byte length permitted for a bounded deterministic SVG job artifact
/// so every job result (including its envelope and custody metadata) stays strictly inside
/// the 16 KiB local service reply budget (`MCP-INV-003`).
pub const MAX_SVG_JOB_BYTES: usize = 14_848;

/// Chunk size (in stereo frames) between cooperative cancellation checks and progress updates.
const RENDER_CHUNK_FRAMES: usize = 256;

/// Number of discrete analysis stages for `PatternAudioJobRequest` (`JOB-INV-011`).
const PATTERN_ANALYSIS_STEPS: usize = 4;

pub(super) fn run_pattern_analysis(
    context: &Context,
    request: PatternAudioJobRequest,
) -> Result<PatternAudioJobResult, JobError> {
    let capture = context.capture()?;
    let JobCapture::Canonical(snapshot) = capture.as_ref() else {
        return Err(JobError::State);
    };
    let rendered = render_pattern_pcm_cancellable(
        context,
        snapshot,
        request.pattern,
        request.instrument,
        request.sample_rate,
        request.max_frames,
        true,
    )?;
    let measurements =
        measure_pattern_pcm_with_progress(&rendered.pcm, request.sample_rate, Some(context))?;
    let requested_frames = FrameCount::new(
        u64::try_from(request.max_frames.get())
            .map_err(|_| JobError::Limit("requested frame count"))?,
    );
    let rendered_frames = FrameCount::new(
        u64::try_from(rendered.rendered_frames)
            .map_err(|_| JobError::Limit("rendered frame count"))?,
    );
    Ok(PatternAudioJobResult {
        revision: snapshot.revision(),
        pattern: request.pattern,
        instrument: request.instrument,
        sample_rate: request.sample_rate,
        requested_frames,
        rendered_frames,
        pcm_digest: rendered.pcm_digest,
        level: measurements.level,
        stereo: measurements.stereo,
        dominant_frequency: measurements.dominant_frequency,
        estimated_pitch: measurements.estimated_pitch,
        playback_diagnostics: rendered.playback_diagnostics,
        render_event_diagnostic_count: WorkCount::new(rendered.render_event_diagnostic_count),
    })
}

pub(super) fn run_pattern_svg(
    context: &Context,
    request: PatternSvgJobRequest,
) -> Result<PatternSvgJobResult, JobError> {
    let capture = context.capture()?;
    let JobCapture::Canonical(snapshot) = capture.as_ref() else {
        return Err(JobError::State);
    };
    let rendered = render_pattern_pcm_cancellable(
        context,
        snapshot,
        request.pattern,
        request.instrument,
        request.sample_rate,
        request.max_frames,
        false,
    )?;
    context.checkpoint()?;
    context.progress(JobProgress {
        stage: JobStage::Analysis,
        unit: WorkUnit::Items,
        completed: WorkCount::new(0),
        total: Some(WorkCount::new(1)),
    })?;

    let svg = render_pattern_svg_from_pcm(
        &rendered.pcm,
        rendered.rendered_frames,
        request.sample_rate,
        request.view,
    )?;
    context.checkpoint()?;
    context.progress(JobProgress {
        stage: JobStage::Analysis,
        unit: WorkUnit::Items,
        completed: WorkCount::new(1),
        total: Some(WorkCount::new(1)),
    })?;
    let requested_frames = FrameCount::new(
        u64::try_from(request.max_frames.get())
            .map_err(|_| JobError::Limit("requested frame count"))?,
    );
    let rendered_frames = FrameCount::new(
        u64::try_from(rendered.rendered_frames)
            .map_err(|_| JobError::Limit("rendered frame count"))?,
    );
    Ok(PatternSvgJobResult {
        revision: snapshot.revision(),
        pattern: request.pattern,
        instrument: request.instrument,
        sample_rate: request.sample_rate,
        view: request.view,
        requested_frames,
        rendered_frames,
        pcm_digest: rendered.pcm_digest,
        svg,
    })
}

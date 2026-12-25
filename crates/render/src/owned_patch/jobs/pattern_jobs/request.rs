//! Requests for pattern analysis and images.
use super::*;

/// Built-in deterministic 2D visualization view selectable for headless SVG rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternVizView {
    WaveformOverview,
    Spectrum,
    LevelMeter,
    Vectorscope,
    Tuner,
}

/// Validated frame ceiling (`1..=MAX_PATTERN_JOB_FRAMES`) for an async pattern job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct PatternJobFrameLimit(usize);

impl PatternJobFrameLimit {
    pub fn new(frames: usize) -> Result<Self, JobError> {
        if frames == 0 || frames > MAX_PATTERN_JOB_FRAMES {
            return Err(JobError::Limit(
                "pattern job frame limit must be within 1..=480_000",
            ));
        }
        Ok(Self(frames))
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Typed request for a revision-pinned asynchronous pattern audio analysis job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PatternAudioJobRequest {
    pub pattern: PatternId,
    pub instrument: InstrumentId,
    pub sample_rate: DeviceSampleRate,
    pub max_frames: PatternJobFrameLimit,
}

impl JobMaterial for PatternAudioJobRequest {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        Ok(JobBytes::new(size_of::<Self>()))
    }
}

/// Typed request for a revision-pinned asynchronous 2D SVG visualization job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PatternSvgJobRequest {
    pub pattern: PatternId,
    pub instrument: InstrumentId,
    pub sample_rate: DeviceSampleRate,
    pub max_frames: PatternJobFrameLimit,
    pub view: PatternVizView,
}

impl JobMaterial for PatternSvgJobRequest {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        Ok(JobBytes::new(size_of::<Self>()))
    }
}

fn validate_sample_rate(rate: DeviceSampleRate) -> Result<(), JobError> {
    let requested = rate.as_f32();
    let range = SampleRateRange::engine_supported();
    if requested < range.minimum().as_f32() || requested > range.maximum().as_f32() {
        return Err(JobError::Preparation(format!(
            "LIMIT-0004: requested {} Hz; supported range {}..={} Hz",
            rate.as_u32(),
            range.minimum().as_f32(),
            range.maximum().as_f32(),
        )));
    }
    Ok(())
}

fn validate_pattern_targets(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    instrument: InstrumentId,
) -> Result<(), JobError> {
    let data = snapshot.document().data();
    if !data.patterns.iter().any(|p| p.id == pattern) {
        return Err(JobError::Preparation("unknown pattern".into()));
    }
    if !data.instruments.iter().any(|i| i.id == instrument) {
        return Err(JobError::Preparation("unknown instrument".into()));
    }
    Ok(())
}

/// Admit a revision-pinned asynchronous pattern audio analysis job onto `jobs` (`JOB-INV-002`,
/// `JOB-INV-003`, `JOB-INV-020`).
pub fn admit_pattern_analysis<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    request: PatternAudioJobRequest,
) -> Result<JobId, JobError> {
    validate_sample_rate(request.sample_rate)?;
    {
        let read = service.read();
        let snapshot = read.snapshot();
        if snapshot.revision().expected() != expected {
            return Err(JobError::Revision);
        }
        validate_pattern_targets(snapshot, request.pattern, request.instrument)?;
    }
    let diagnostics_bytes = MAX_PATTERN_JOB_DIAGNOSTICS
        .checked_mul(size_of::<PatternPlaybackDiagnostic>())
        .and_then(|v| v.checked_add(MAX_PATTERN_JOB_DIAGNOSTIC_TEXT_BYTES))
        .ok_or(JobError::Limit("pattern diagnostics bytes"))?;
    let retained = size_of::<NativeJobResult>()
        .checked_add(size_of::<PatternAudioJobResult>())
        .and_then(|v| v.checked_add(diagnostics_bytes))
        .ok_or(JobError::Limit("pattern analysis result bytes"))?;
    jobs.admit_canonical(
        service,
        expected,
        JobRequest {
            options: NativeJobOptions::PatternAnalysis(request),
            result_reservation: JobBytes::new(retained),
            items: WorkCount::new(PATTERN_ANALYSIS_STEPS),
            frames: WorkCount::new(request.max_frames.get()),
            outputs: Vec::new(),
        },
        super::super::run,
    )
}

/// Admit a revision-pinned asynchronous 2D SVG visualization job onto `jobs` (`JOB-INV-002`,
/// `JOB-INV-003`, `JOB-INV-020`).
pub fn admit_pattern_svg<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    request: PatternSvgJobRequest,
) -> Result<JobId, JobError> {
    validate_sample_rate(request.sample_rate)?;
    {
        let read = service.read();
        let snapshot = read.snapshot();
        if snapshot.revision().expected() != expected {
            return Err(JobError::Revision);
        }
        validate_pattern_targets(snapshot, request.pattern, request.instrument)?;
    }
    let retained = size_of::<NativeJobResult>()
        .checked_add(size_of::<PatternSvgJobResult>())
        .and_then(|v| v.checked_add(MAX_SVG_JOB_BYTES))
        .ok_or(JobError::Limit("pattern SVG result bytes"))?;
    jobs.admit_canonical(
        service,
        expected,
        JobRequest {
            options: NativeJobOptions::PatternSvg(request),
            result_reservation: JobBytes::new(retained),
            items: WorkCount::new(1),
            frames: WorkCount::new(request.max_frames.get()),
            outputs: Vec::new(),
        },
        super::super::run,
    )
}

//! Results of pattern jobs.
use super::*;

/// Retained terminal result of a revision-pinned pattern audio analysis job.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PatternAudioJobResult {
    pub revision: ProjectRevision,
    pub pattern: PatternId,
    pub instrument: InstrumentId,
    pub sample_rate: DeviceSampleRate,
    pub requested_frames: FrameCount,
    pub rendered_frames: FrameCount,
    /// SHA-256 over interleaved IEEE float32 little-endian stereo samples.
    pub pcm_digest: OutputDigest,
    pub level: LevelReading,
    pub stereo: StereoMetrics,
    pub dominant_frequency: Option<Hertz>,
    pub estimated_pitch: Option<Hertz>,
    pub playback_diagnostics: Vec<PatternPlaybackDiagnostic>,
    /// Count of runtime render-loop event diagnostics (e.g. `StreamCapacity` or
    /// `SameFrameQuotaReached`) observed during pattern rendering.
    pub render_event_diagnostic_count: WorkCount,
}

impl JobMaterial for PatternAudioJobResult {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        let mut diag_strings = 0usize;
        for diag in &self.playback_diagnostics {
            diag_strings = diag_strings
                .checked_add(playback_diagnostic_heap_capacity(diag))
                .ok_or(JobError::Limit("pattern audio job diagnostic text bytes"))?;
        }
        self.playback_diagnostics
            .capacity()
            .checked_mul(size_of::<PatternPlaybackDiagnostic>())
            .and_then(|bytes| bytes.checked_add(diag_strings))
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .map(JobBytes::new)
            .ok_or(JobError::Limit("pattern audio job result bytes"))
    }
}

/// Retained terminal result of a revision-pinned 2D SVG visualization job.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PatternSvgJobResult {
    pub revision: ProjectRevision,
    pub pattern: PatternId,
    pub instrument: InstrumentId,
    pub sample_rate: DeviceSampleRate,
    pub view: PatternVizView,
    pub requested_frames: FrameCount,
    pub rendered_frames: FrameCount,
    /// SHA-256 over interleaved IEEE float32 little-endian stereo samples.
    pub pcm_digest: OutputDigest,
    pub svg: String,
}

impl JobMaterial for PatternSvgJobResult {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        self.svg
            .capacity()
            .checked_add(size_of::<Self>())
            .map(JobBytes::new)
            .ok_or(JobError::Limit("pattern SVG job result bytes"))
    }
}

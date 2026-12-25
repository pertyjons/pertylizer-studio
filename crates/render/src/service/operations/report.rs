//! Reports returned by requests.
use super::*;

/// Read-only overview of the currently open V2 document.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct ProjectOverview {
    pub document: DocumentHandle,
    pub revision: ProjectRevision,
    pub default_tempo: TempoBpm,
    pub tracks: EntityCount,
    pub instruments: EntityCount,
    pub patterns: EntityCount,
    pub placements: EntityCount,
    pub note_graphs: EntityCount,
    pub mod_grids: EntityCount,
}

/// Combined canonical symbolic + Note Grid / ornament / expression analysis for one pattern.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PatternAnalysisReport {
    pub document: DocumentHandle,
    pub revision: ProjectRevision,
    pub pattern: PatternId,
    pub symbolic: PatternSymbolicAnalysis,
    pub realized_interval_count: EntityCount,
    pub suppressed_count: EntityCount,
    pub stream_rejection_count: EntityCount,
    pub script_rejection_count: EntityCount,
    pub script_diagnostic_count: EntityCount,
}

/// Summary of revision-pinned offline pattern audio rendering and multi-analyzer measurements.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PatternAudioMeasurement {
    pub document: DocumentHandle,
    pub revision: ProjectRevision,
    pub pattern: PatternId,
    pub instrument: InstrumentId,
    pub sample_rate: DeviceSampleRate,
    pub requested_frames: FrameCount,
    pub rendered_frames: FrameCount,
    pub pcm_digest: OutputDigest,
    pub level: LevelReading,
    pub stereo: StereoMetrics,
    pub dominant_frequency: Option<Hertz>,
    pub estimated_pitch: Option<Hertz>,
    pub playback_diagnostics: Vec<PatternPlaybackDiagnostic>,
    /// Count of runtime render-loop event diagnostics (e.g. `StreamCapacity` or
    /// `SameFrameQuotaReached`) observed during rendering.
    pub render_event_diagnostic_count: EntityCount,
}

/// Deterministic SVG artifact produced from revision-pinned offline pattern audio.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PatternSvgArtifact {
    pub document: DocumentHandle,
    pub revision: ProjectRevision,
    pub pattern: PatternId,
    pub instrument: InstrumentId,
    pub sample_rate: DeviceSampleRate,
    pub view: PatternVizView,
    pub requested_frames: FrameCount,
    pub rendered_frames: FrameCount,
    pub pcm_digest: OutputDigest,
    pub svg: String,
}

pub(super) fn pattern_measurement_heap_bytes(m: &PatternAudioMeasurement) -> usize {
    m.playback_diagnostics.iter().fold(
        m.playback_diagnostics
            .len()
            .saturating_mul(size_of::<PatternPlaybackDiagnostic>()),
        |acc, diag| acc.saturating_add(pattern_jobs::playback_diagnostic_text_len(diag)),
    )
}

/// Outcome of a revision-pinned direct, batch, or history mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct EditReceipt {
    pub document: DocumentHandle,
    pub before: ProjectRevision,
    pub after: ProjectRevision,
    pub operations_applied: EntityCount,
    pub created_count: EntityCount,
    /// Surfaced non-fatal runtime compilation scheduling failure, if any (`GEMINI.md`).
    pub runtime_scheduling_warning: Option<String>,
}

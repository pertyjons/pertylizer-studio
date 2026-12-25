//! Diagnostics, outcomes and progress reported by the loop.
use super::*;

/// Typed reason why a note interval's per-note articulation (`glide` or `vibrato`) could
/// not be realized. When this diagnostic is emitted, the affected note interval is omitted
/// from playback rather than silently stripping its authored glide or vibrato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ArticulationRejectionReason {
    GlideSourcePitchOutOfRange,
    GlideOffsetOutOfRange,
    GlideDurationOutOfRange,
    VibratoDepthOutOfRange,
    VibratoRateOutOfRange,
    VibratoFadeOutOfRange,
    UnpitchedGlideSource,
    InvalidGlideFrequencies,
    DurationFrameOverflow,
    QuantityOutOfDomain,
}

impl ArticulationRejectionReason {
    pub(super) fn from_mapping_error(error: &sources::ArticulationMappingError) -> Self {
        match error {
            sources::ArticulationMappingError::PlacementGlidePitchOutOfRange
            | sources::ArticulationMappingError::InstrumentGlidePitchOutOfRange => {
                Self::GlideSourcePitchOutOfRange
            }
            sources::ArticulationMappingError::Quantity(_) => Self::QuantityOutOfDomain,
            sources::ArticulationMappingError::Articulation(err) => {
                Self::from_articulation_error(*err)
            }
        }
    }

    pub(super) fn from_articulation_error(error: ArticulationError) -> Self {
        match error {
            ArticulationError::GlideOffsetOutOfRange { .. } => Self::GlideOffsetOutOfRange,
            ArticulationError::GlideDurationOutOfRange { .. } => Self::GlideDurationOutOfRange,
            ArticulationError::VibratoDepthOutOfRange { .. } => Self::VibratoDepthOutOfRange,
            ArticulationError::VibratoRateOutOfRange { .. } => Self::VibratoRateOutOfRange,
            ArticulationError::VibratoFadeOutOfRange { .. } => Self::VibratoFadeOutOfRange,
            ArticulationError::UnpitchedGlideSource => Self::UnpitchedGlideSource,
            ArticulationError::InvalidGlideFrequencies => Self::InvalidGlideFrequencies,
            ArticulationError::DurationFrameOverflow => Self::DurationFrameOverflow,
        }
    }
}

/// Non-fatal playback diagnostic surfaced without mutating authored project notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternPlaybackDiagnostic {
    SilentVelocity {
        note: Option<NoteId>,
    },
    ZeroDuration {
        note: Option<NoteId>,
    },
    CollapsedToZeroFrames {
        note: Option<NoteId>,
        start: ClipTick,
        end: ClipTick,
    },
    /// Authored or generated note had `duration: None`; resolved to the loop release boundary
    /// per canonical `NoteIntervalRelease::UntilBoundary` semantics.
    ImplicitDurationUntilLoopEnd {
        note: Option<NoteId>,
        end: ClipTick,
    },
    OutsideLoopWindow {
        note: Option<NoteId>,
        start: ClipTick,
    },
    KeyOutsideInstrumentRange {
        note: Option<NoteId>,
        pitch: MidiNote,
    },
    TransposedKeyOutOfRange {
        note: Option<NoteId>,
        pitch: MidiNote,
    },
    PitchReachesNyquist {
        note: Option<NoteId>,
        pitch: MidiNote,
    },
    OverhangClippedAtLoopEnd {
        note: Option<NoteId>,
        authored_end: ClipTick,
        playback_end: ClipTick,
    },
    /// Authored same-pitch release-to-onset gap is smaller than one engine quantum (64 frames).
    /// Authored timing is preserved verbatim without silent gate shortening.
    RetriggerWithinQuantum {
        pitch: MidiNote,
        gap_frames: FrameCount,
        across_wrap: bool,
    },
    /// A note or ornament hit was rejected at the canonical note-stream domain boundary
    /// (for example, a lead-in grace hit before tick 0 or an onset past pattern end).
    NoteStreamRejected {
        note: Option<NoteId>,
        tick: LocalNoteTick,
        boundary: NoteStreamBoundary,
    },
    /// Diagnostic surfaced by a portable Note Grid Script node during pattern preparation.
    ScriptDiagnostic(NoteScriptDiagnostic),
    /// One or more notes were dropped by a Note Grid Script node during pattern preparation.
    ScriptRejections {
        count: NoteMaterialCount,
    },
    /// Re-preparing a pass-varying pattern schedule at a loop wrap boundary failed; the
    /// pattern portion of that pass was muted while live monitoring and overlays continued.
    PassPreparationFailed {
        pass: LoopPassIndex,
        message: String,
    },
    /// Per-note articulation (`glide` or `vibrato`) could not be realized for this note
    /// (for example, a `GlideFrom::Pitch` source transposed outside MIDI `0..=127`).
    /// The affected note interval is omitted from playback rather than silently dropping
    /// its authored glide or vibrato.
    InvalidArticulation {
        note: Option<NoteId>,
        reason: ArticulationRejectionReason,
    },
}

/// Result of attempting to hot-apply a project snapshot update to a running pattern loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternUpdateOutcome {
    EditorOnlyNoOp,
    AppliedMidPass,
    RequiresRecompile { reason: &'static str },
}

/// Report returned from `apply_snapshot_update` or `commit_overlay_revision`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PatternUpdateReport {
    pub outcome: PatternUpdateOutcome,
    /// Deadline status for each newly added or moved playable note onset in the updated schedule.
    pub deadlines: Vec<RenderDeadlineCheck>,
    pub diagnostics: Vec<PatternPlaybackDiagnostic>,
}

/// Report returned from `set_take_overlay`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct OverlayUpdateReport {
    pub deadlines: Vec<RenderDeadlineCheck>,
    pub diagnostics: Vec<PatternPlaybackDiagnostic>,
}

/// Typed refusal reason for live monitor key dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorRefusalReason {
    KeyOutsideInstrumentRange(MidiNote),
    TransposedKeyOutOfRange(MidiNote),
    PitchReachesNyquist(MidiNote),
    SilentVelocity,
    UnmatchedRelease,
    StreamCapacity,
    EngineError(String),
}

/// Non-fatal outcome of dispatching a live monitoring key event while looping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorDispatchOutcome {
    Queued,
    Refused(MonitorRefusalReason),
}

/// Origin of a loop event diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopEventSource {
    Sequencer,
    Monitor,
}

/// Typed reason for an engine-reported or quota-reported loop event diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopEventReason {
    EngineRefused(String),
    UnsupportedMidi,
    UnmatchedRelease,
    VoiceLimitNotSounded,
    Cancelled,
    SameFrameQuotaReached,
    StreamCapacity,
}

/// Engine-reported refusal or non-sounding outcome observed during a render block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopEventDiagnostic {
    pub source: LoopEventSource,
    pub key: MidiNote,
    pub reason: LoopEventReason,
}

/// Progress returned from each [`PatternLoopPlayback::render`] block.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PatternLoopProgress {
    pub producer: LoopPosition,
    pub audible: Option<LoopPosition>,
    pub wraps_completed: LoopWrapCount,
    pub event_diagnostics: Vec<LoopEventDiagnostic>,
    /// Non-fatal schedule diagnostics generated during pass-boundary re-preparation.
    pub pass_diagnostics: Vec<PatternPlaybackDiagnostic>,
    /// Reports when a queued structural live replacement finished installing.
    pub replacement: Option<ReplacementStatus>,
}

pub(super) fn monitor_refusal_from_diag(diag: PatternPlaybackDiagnostic) -> MonitorRefusalReason {
    match diag {
        PatternPlaybackDiagnostic::KeyOutsideInstrumentRange { pitch, .. } => {
            MonitorRefusalReason::KeyOutsideInstrumentRange(pitch)
        }
        PatternPlaybackDiagnostic::TransposedKeyOutOfRange { pitch, .. } => {
            MonitorRefusalReason::TransposedKeyOutOfRange(pitch)
        }
        PatternPlaybackDiagnostic::PitchReachesNyquist { pitch, .. } => {
            MonitorRefusalReason::PitchReachesNyquist(pitch)
        }
        _ => MonitorRefusalReason::EngineError("unsupported monitor key".to_owned()),
    }
}

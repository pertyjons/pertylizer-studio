//! Capture-qualified unplaced pattern-pass preparation for loop playback and pattern previews.
//!
//! Runs the exact same canonical V2 note pipeline as [`crate::placement_source`]
//! (ornament expansion, all 12 `NoteGridConfig` node kinds, control graphs, portable
//! scripts, post-graph `accent`/`gate`/`ghost`/`probability` shaping, and interval
//! resolution) directly on an unplaced [`PatternId`] without fabricating a placement.

use crate::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    automation::SongTick,
    identity::{PatternId, ProjectNamespace},
    note_clock::{NoteClockSegmentCount, SignedSongTick},
    note_generation::{GeneratorWindow, GeneratorWindowError},
    note_intervals::{
        NoteIntervalDisposition, NoteIntervalError, NoteIntervalScope, NoteOnsetSelection,
    },
    note_script::NoteScriptDiagnostic,
    note_sources::PreparedNoteSources,
    note_transforms::{
        NoteMaterialCount, NotePipelineTarget, NoteTransformLimits, NoteTransformWork,
    },
    notes::ClipTick,
    occurrence::{LocalNoteTick, PlacementPass, TransportPass},
    placement_source::NoteStreamRejection,
};
use thiserror::Error;

/// Validated request to prepare one pass of an unplaced pattern over `[window_start, window_end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PatternSourceRequest {
    pattern: PatternId,
    anchor: SongTick,
    transport_pass: TransportPass,
    window_start: ClipTick,
    window_end: ClipTick,
    release_boundary: ClipTick,
}

impl PatternSourceRequest {
    pub fn new(
        pattern: PatternId,
        anchor: SongTick,
        transport_pass: TransportPass,
        window_start: ClipTick,
        window_end: ClipTick,
        release_boundary: ClipTick,
    ) -> Result<Self, PatternSourceError> {
        if window_end <= window_start {
            return Err(PatternSourceError::InvalidWindow {
                start: window_start,
                end: window_end,
            });
        }
        if release_boundary < window_end {
            return Err(PatternSourceError::ReleaseBeforeWindowEnd {
                window_end,
                release_boundary,
            });
        }
        Ok(Self {
            pattern,
            anchor,
            transport_pass,
            window_start,
            window_end,
            release_boundary,
        })
    }

    pub const fn pattern(self) -> PatternId {
        self.pattern
    }

    pub const fn anchor(self) -> SongTick {
        self.anchor
    }

    pub const fn transport_pass(self) -> TransportPass {
        self.transport_pass
    }

    pub const fn window_start(self) -> ClipTick {
        self.window_start
    }

    pub const fn window_end(self) -> ClipTick {
        self.window_end
    }

    pub const fn release_boundary(self) -> ClipTick {
        self.release_boundary
    }
}

#[derive(Debug, Error)]
pub enum PatternSourceError {
    #[error("pattern {pattern:?} is missing")]
    Pattern { pattern: PatternId },
    #[error("pattern window end {end:?} must be strictly greater than start {start:?}")]
    InvalidWindow { start: ClipTick, end: ClipTick },
    #[error("release boundary {release_boundary:?} precedes window end {window_end:?}")]
    ReleaseBeforeWindowEnd {
        window_end: ClipTick,
        release_boundary: ClipTick,
    },
    #[error("source domain failed: {0}")]
    Domain(#[from] GeneratorWindowError),
    #[error("source intervals failed: {0}")]
    Intervals(#[from] NoteIntervalError),
}

/// Immutable capture-qualified canonical note intervals for one pass of an unplaced pattern.
#[derive(Debug, Clone)]
#[must_use]
pub struct PreparedPatternSource {
    capture: ProjectSnapshot,
    namespace: ProjectNamespace,
    request: PatternSourceRequest,
    sources: PreparedNoteSources,
    probability_rejections: NoteMaterialCount,
    script_rejections: NoteMaterialCount,
    diagnostics: Vec<NoteScriptDiagnostic>,
    stream_rejections: Vec<NoteStreamRejection>,
    dispositions: Vec<NoteIntervalDisposition>,
    work: NoteTransformWork,
}

impl PreparedPatternSource {
    pub const fn capture(&self) -> &ProjectSnapshot {
        &self.capture
    }

    pub const fn revision(&self) -> ProjectRevision {
        self.capture.revision()
    }

    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }

    pub const fn request(&self) -> PatternSourceRequest {
        self.request
    }

    pub fn dispositions(&self) -> &[NoteIntervalDisposition] {
        &self.dispositions
    }

    pub const fn source_intent(&self) -> &PreparedNoteSources {
        &self.sources
    }

    pub const fn probability_rejections(&self) -> NoteMaterialCount {
        self.probability_rejections
    }

    pub const fn script_rejections(&self) -> NoteMaterialCount {
        self.script_rejections
    }

    pub fn stream_rejections(&self) -> &[NoteStreamRejection] {
        &self.stream_rejections
    }

    pub fn diagnostics(&self) -> &[NoteScriptDiagnostic] {
        &self.diagnostics
    }

    pub const fn work(&self) -> NoteTransformWork {
        self.work
    }
}

impl ProjectSnapshot {
    /// Prepare one canonical note pass directly from an unplaced pattern, executing
    /// ornaments, all 12 `NoteGridConfig` node kinds, control graphs, portable scripts,
    /// post-graph `accent`/`gate`/`ghost`/`probability` shaping, and interval resolution.
    pub fn prepare_pattern_source(
        &self,
        request: PatternSourceRequest,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedPatternSource, PatternSourceError> {
        let pattern = self
            .document()
            .data()
            .patterns
            .iter()
            .find(|candidate| candidate.id == request.pattern)
            .ok_or(PatternSourceError::Pattern {
                pattern: request.pattern,
            })?;
        let stream_end = pattern.length.as_u64().max(request.window_end.as_u64());
        let local_end = LocalNoteTick::new(i128::from(stream_end));
        let stream_window = GeneratorWindow::new(LocalNoteTick::new(0), local_end)?;
        let selection = NoteOnsetSelection::new(
            LocalNoteTick::new(i128::from(request.window_start.as_u64())),
            LocalNoteTick::new(i128::from(request.window_end.as_u64())),
        )?;
        let scope = NoteIntervalScope::new(
            selection,
            LocalNoteTick::new(i128::from(request.release_boundary.as_u64())),
        )?;
        let target = NotePipelineTarget::Pattern {
            pattern: request.pattern,
            origin: SignedSongTick::new(i128::from(request.anchor.as_u64())),
            local_end,
        };
        let prepared = self.document().prepare_target_note_intervals(
            crate::note_intervals::TargetNoteIntervalRequest {
                target,
                placement_pass: PlacementPass::new(0),
                transport_pass: request.transport_pass,
                generator_window: stream_window,
                scope,
                limits,
                clock_capacity,
                stream_domain: Some(stream_window),
            },
        )?;
        Ok(PreparedPatternSource {
            capture: self.clone(),
            namespace: prepared.namespace,
            request,
            sources: prepared.sources,
            probability_rejections: prepared.probability_rejections,
            script_rejections: prepared.script_rejections,
            diagnostics: prepared.diagnostics,
            stream_rejections: prepared.stream_rejections,
            dispositions: prepared.dispositions,
            work: prepared.work,
        })
    }
}

#[cfg(test)]
mod tests;

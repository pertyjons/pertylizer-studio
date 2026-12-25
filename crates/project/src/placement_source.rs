//! Capture-qualified full placement-pass preparation, before renderer admission.
//! Standalone signed-window components remain independent of this saved playback mode.
#[cfg(test)]
mod pipeline_parent;

pub use crate::note_transforms::{
    PlacementSourceStorageBytes, PlacementSourceStorageError, PlacementSourceStorageQuote,
};
use crate::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    automation::SongTick,
    identity::{NodeId, PlacementId},
    note_clock::{NoteClockSegmentCount, SignedSongTick},
    note_generation::{GeneratorWindow, GeneratorWindowError},
    note_intervals::{
        NoteIntervalError, NoteIntervalRequest, NoteIntervalScope, NoteOnsetSelection,
        PreparedNoteIntervals,
    },
    note_placement_clock::PlacementNoteClockError,
    note_sources::NoteSourceRecord,
    note_transforms::NoteTransformLimits,
    occurrence::{LocalNoteTick, LogicalNoteOccurrence, PlacementPass, TransportPass},
};
use thiserror::Error;

/// Where the saved stream domain excludes material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteStreamBoundary {
    Input,
    BeforeStage(NodeId),
    Output,
}

/// Material excluded before it can become a downstream processor's input.
/// Raw source context is retained separately and is never filtered by this record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct NoteStreamRejection {
    occurrence: LogicalNoteOccurrence,
    onset: LocalNoteTick,
    boundary: NoteStreamBoundary,
}
impl NoteStreamRejection {
    pub(crate) fn new(note: NoteSourceRecord, boundary: NoteStreamBoundary) -> Self {
        Self {
            occurrence: note.occurrence,
            onset: note.onset,
            boundary,
        }
    }
    pub const fn occurrence(&self) -> &LogicalNoteOccurrence {
        &self.occurrence
    }
    pub const fn onset(&self) -> LocalNoteTick {
        self.onset
    }
    pub const fn boundary(&self) -> NoteStreamBoundary {
        self.boundary
    }
}

/// A whole-pass request. The explicit program stop is independent of placement end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PlacementSourceRequest {
    placement: PlacementId,
    placement_pass: PlacementPass,
    transport_pass: TransportPass,
    stop: SongTick,
}
impl PlacementSourceRequest {
    pub const fn new(
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        stop: SongTick,
    ) -> Self {
        Self {
            placement,
            placement_pass,
            transport_pass,
            stop,
        }
    }
    pub const fn placement(self) -> PlacementId {
        self.placement
    }
    pub const fn placement_pass(self) -> PlacementPass {
        self.placement_pass
    }
    pub const fn transport_pass(self) -> TransportPass {
        self.transport_pass
    }
    pub const fn stop(self) -> SongTick {
        self.stop
    }
}

#[derive(Debug, Error)]
pub enum PlacementSourceError {
    #[error("placement binding failed: {0}")]
    Binding(#[from] PlacementNoteClockError),
    #[error("program stop {stop:?} precedes placement onset extent {required:?}")]
    StopBeforeEnd {
        stop: SongTick,
        required: SignedSongTick,
    },
    #[error("source domain failed: {0}")]
    Domain(#[from] GeneratorWindowError),
    #[error("source intervals failed: {0}")]
    Intervals(#[from] NoteIntervalError),
}

/// Immutable source context and musical output from one actual project capture.
/// This is not a renderer resource certificate or a V1 fidelity disposition.
/// It retains the entire pass even when a later consumer seeks into its output.
///
/// ```compile_fail
/// use perty_project::placement_source::PreparedPlacementSource;
/// fn persist(value: &PreparedPlacementSource) -> Result<Vec<u8>, serde_json::Error> {
///     serde_json::to_vec(value)
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use]
pub struct PreparedPlacementSource {
    capture: ProjectSnapshot,
    request: PlacementSourceRequest,
    intervals: PreparedNoteIntervals,
}
/// Capture-qualified diagnostic context moved beside owned interval payloads.
/// It is not a renderer admission certificate or a second persisted authority.
#[derive(Debug, Clone)]
#[must_use]
pub struct PlacementSourceContext {
    capture: ProjectSnapshot,
    request: PlacementSourceRequest,
    source: crate::note_intervals::NoteIntervalContext,
}
impl PlacementSourceContext {
    pub const fn capture(&self) -> &ProjectSnapshot {
        &self.capture
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.capture.revision()
    }
    pub const fn request(&self) -> PlacementSourceRequest {
        self.request
    }
    pub const fn source(&self) -> &crate::note_intervals::NoteIntervalContext {
        &self.source
    }
}

impl PreparedPlacementSource {
    /// Move the original source context and interval bodies into a compiler.
    /// Logical identity remains in each body; no copied identity header is minted.
    pub fn into_compilation_parts(
        self,
    ) -> (
        PlacementSourceContext,
        Vec<crate::note_intervals::NoteIntervalDisposition>,
    ) {
        let (source, intervals) = self.intervals.into_compilation_parts();
        (
            PlacementSourceContext {
                capture: self.capture,
                request: self.request,
                source,
            },
            intervals,
        )
    }
    pub const fn capture(&self) -> &ProjectSnapshot {
        &self.capture
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.capture.revision()
    }
    pub const fn request(&self) -> PlacementSourceRequest {
        self.request
    }
    pub const fn intervals(&self) -> &PreparedNoteIntervals {
        &self.intervals
    }
}
impl ProjectSnapshot {
    /// Prepare the occupied pass's complete [0,end) source stream and diagnostics.
    /// Every stream stage excludes out-of-pass onsets before downstream timing.
    /// Natural release may extend beyond pass end, up to the explicit program stop.
    /// Logical source/material/work bounds apply; combined renderer, memory and
    /// fidelity admission still belongs to the complete performance compiler.
    /// # Errors
    /// Refuses an unoccupied/invalid pass, stop before its onset extent, invalid
    /// source program or exceeded component preparation bound. No partial output.
    pub fn prepare_placement_source(
        &self,
        request: PlacementSourceRequest,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedPlacementSource, PlacementSourceError> {
        let binding = self
            .document()
            .placement_clock_binding(request.placement, request.placement_pass)?;
        let required = binding.song_tick(binding.local_end())?;
        if i128::from(request.stop.as_u64()) < required.as_i128() {
            return Err(PlacementSourceError::StopBeforeEnd {
                stop: request.stop,
                required,
            });
        }
        let start = LocalNoteTick::new(0);
        let window = GeneratorWindow::new(start, binding.local_end())?;
        let stop =
            LocalNoteTick::new(i128::from(request.stop.as_u64()) - binding.origin().as_i128());
        let intervals = self.document().prepare_note_intervals_in_domain(
            NoteIntervalRequest {
                placement: request.placement,
                placement_pass: request.placement_pass,
                transport_pass: request.transport_pass,
                generator_window: window,
                scope: NoteIntervalScope::new(
                    NoteOnsetSelection::new(start, binding.local_end())?,
                    stop,
                )?,
            },
            limits,
            clock_capacity,
            Some(window),
        )?;
        Ok(PreparedPlacementSource {
            capture: self.clone(),
            request,
            intervals,
        })
    }
}

//! Candidate musical intervals, before sample projection and source admission.
//! Onset selection never moves a start; a separate boundary limits releases.

use std::collections::BTreeSet;

use perty_core::midi::MidiNote;
use thiserror::Error;

use crate::{
    document::ProjectDocument,
    identity::{NodeId, PlacementId, ProjectNamespace},
    note_clock::NoteClockSegmentCount,
    note_generation::GeneratorWindow,
    note_script::NoteScriptDiagnostic,
    note_shaping::{EffectiveNoteVelocity, NoteShapeError, ShapedNoteRecord},
    note_sources::PreparedNoteSources,
    note_transforms::{NoteMaterialCount, NoteTransformLimits, NoteTransformWork},
    notes::{NoteGlide, TickSpan, Vibrato},
    occurrence::{LocalNoteTick, LogicalNoteOccurrence, PlacementPass, TransportPass},
};

/// Half-open onset selection, distinct from generator triggers and release cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteOnsetSelection {
    start: LocalNoteTick,
    end: LocalNoteTick,
}
impl NoteOnsetSelection {
    pub fn new(start: LocalNoteTick, end: LocalNoteTick) -> Result<Self, NoteIntervalError> {
        if end < start {
            return Err(NoteIntervalError::ReversedSelection { start, end });
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> LocalNoteTick {
        self.start
    }
    pub const fn end(self) -> LocalNoteTick {
        self.end
    }
}

/// Explicit finite compilation bounds, not a placement-tail or activation policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteIntervalScope {
    onsets: NoteOnsetSelection,
    release_boundary: LocalNoteTick,
}
impl NoteIntervalScope {
    pub fn new(
        onsets: NoteOnsetSelection,
        release_boundary: LocalNoteTick,
    ) -> Result<Self, NoteIntervalError> {
        if release_boundary < onsets.end {
            return Err(NoteIntervalError::ReleaseBeforeSelection {
                selection_end: onsets.end,
                release_boundary,
            });
        }
        Ok(Self {
            onsets,
            release_boundary,
        })
    }
    pub const fn onsets(self) -> NoteOnsetSelection {
        self.onsets
    }
    pub const fn release_boundary(self) -> LocalNoteTick {
        self.release_boundary
    }
}

/// Retained source context. Window containment alone does not prove prehistory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteIntervalRequest {
    pub placement: PlacementId,
    pub placement_pass: PlacementPass,
    pub transport_pass: TransportPass,
    pub generator_window: GeneratorWindow,
    pub scope: NoteIntervalScope,
}

/// Effective interval endpoints cannot be substituted with source coordinates.
///
/// ```compile_fail
/// use perty_project::{note_intervals::NoteIntervalStart, note_shaping::ShapedNoteRecord};
/// fn source_is_not_a_prepared_start(note: &ShapedNoteRecord) {
///     let _: NoteIntervalStart = note.onset();
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteIntervalStart(LocalNoteTick);
impl NoteIntervalStart {
    pub const fn as_local_tick(self) -> LocalNoteTick {
        self.0
    }
}

/// Positive-interval end, not an effective duration or source onset.
///
/// ```compile_fail
/// use perty_project::note_intervals::{NoteIntervalEnd, PreparedNoteInterval};
/// fn start_is_not_an_end(note: &PreparedNoteInterval) {
///     let _: NoteIntervalEnd = note.start();
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteIntervalEnd(LocalNoteTick);
impl NoteIntervalEnd {
    pub const fn as_local_tick(self) -> LocalNoteTick {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteIntervalRelease {
    /// Finite duration's own end, including equality with the boundary.
    Natural,
    /// A finite natural end was strictly shortened by the release boundary.
    ReleaseBoundary,
    /// An absent duration was resolved against the explicit release boundary.
    UntilBoundary,
}

/// A strictly positive musical candidate, with no sample or reference identity.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedNoteInterval {
    note: ShapedNoteRecord,
    start: NoteIntervalStart,
    end: NoteIntervalEnd,
    release: NoteIntervalRelease,
}
impl PreparedNoteInterval {
    pub const fn start(&self) -> NoteIntervalStart {
        self.start
    }
    pub const fn end(&self) -> NoteIntervalEnd {
        self.end
    }
    pub const fn release(&self) -> NoteIntervalRelease {
        self.release
    }
    pub fn occurrence(&self) -> &LogicalNoteOccurrence {
        self.note.occurrence()
    }
    pub const fn pitch(&self) -> MidiNote {
        self.note.pitch()
    }
    pub const fn velocity(&self) -> EffectiveNoteVelocity {
        self.note.velocity()
    }
    pub const fn legato(&self) -> bool {
        self.note.legato()
    }
    pub const fn glide(&self) -> Option<&NoteGlide> {
        self.note.glide()
    }
    pub fn vibrato(&self) -> Option<&Vibrato> {
        self.note.vibrato()
    }
    /// Diagnostic pre-interval data. Its duration is not this interval's end.
    pub const fn shaped_intent(&self) -> &ShapedNoteRecord {
        &self.note
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteIntervalSuppression {
    /// A zero effective duration, checked before onset selection.
    ZeroDuration,
    /// The unchanged onset is outside the half-open selection.
    OutsideSelection,
}

#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct SuppressedNoteInterval {
    note: ShapedNoteRecord,
    reason: NoteIntervalSuppression,
}
impl SuppressedNoteInterval {
    pub const fn shaped_intent(&self) -> &ShapedNoteRecord {
        &self.note
    }
    pub const fn reason(&self) -> NoteIntervalSuppression {
        self.reason
    }
}

/// Exactly one disposition per shaped record, retaining its input sequence.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum NoteIntervalDisposition {
    Interval(PreparedNoteInterval),
    Suppressed(SuppressedNoteInterval),
}
impl NoteIntervalDisposition {
    pub const fn shaped_intent(&self) -> &ShapedNoteRecord {
        match self {
            Self::Interval(note) => note.shaped_intent(),
            Self::Suppressed(note) => note.shaped_intent(),
        }
    }
}

/// One alternative compilation candidate. No concatenation/publication contract.
/// A later merger must reject duplicate full occurrences across candidates.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedNoteIntervals {
    namespace: ProjectNamespace,
    request: NoteIntervalRequest,
    sources: PreparedNoteSources,
    probability_rejections: NoteMaterialCount,
    script_rejections: NoteMaterialCount,
    diagnostics: Vec<NoteScriptDiagnostic>,
    stream_rejections: Vec<crate::placement_source::NoteStreamRejection>,
    dispositions: Vec<NoteIntervalDisposition>,
    work: NoteTransformWork,
}

/// Owned diagnostic/source context moved alongside interval dispositions.
/// It grants no snapshot revision, renderer reference or source admission.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct NoteIntervalContext {
    namespace: ProjectNamespace,
    request: NoteIntervalRequest,
    sources: PreparedNoteSources,
    probability_rejections: NoteMaterialCount,
    script_rejections: NoteMaterialCount,
    diagnostics: Vec<NoteScriptDiagnostic>,
    stream_rejections: Vec<crate::placement_source::NoteStreamRejection>,
    work: NoteTransformWork,
}
impl NoteIntervalContext {
    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }
    pub const fn request(&self) -> NoteIntervalRequest {
        self.request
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
    pub fn stream_rejections(&self) -> &[crate::placement_source::NoteStreamRejection] {
        &self.stream_rejections
    }
    pub fn diagnostics(&self) -> &[NoteScriptDiagnostic] {
        &self.diagnostics
    }
    pub const fn work(&self) -> NoteTransformWork {
        self.work
    }
}
impl PreparedNoteIntervals {
    /// Move the complete owned candidate to a compiler boundary. The context
    /// remains diagnostic; a consumer must qualify source context and revisions.
    pub fn into_compilation_parts(self) -> (NoteIntervalContext, Vec<NoteIntervalDisposition>) {
        let context = NoteIntervalContext {
            namespace: self.namespace,
            request: self.request,
            sources: self.sources,
            probability_rejections: self.probability_rejections,
            script_rejections: self.script_rejections,
            diagnostics: self.diagnostics,
            stream_rejections: self.stream_rejections,
            work: self.work,
        };
        (context, self.dispositions)
    }
    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }
    pub const fn request(&self) -> NoteIntervalRequest {
        self.request
    }
    pub fn dispositions(&self) -> &[NoteIntervalDisposition] {
        &self.dispositions
    }
    /// Raw diagnostic intent; never an effective interval aggregate.
    pub const fn source_intent(&self) -> &PreparedNoteSources {
        &self.sources
    }
    pub const fn probability_rejections(&self) -> NoteMaterialCount {
        self.probability_rejections
    }
    pub const fn script_rejections(&self) -> NoteMaterialCount {
        self.script_rejections
    }
    pub fn stream_rejections(&self) -> &[crate::placement_source::NoteStreamRejection] {
        &self.stream_rejections
    }
    pub fn diagnostics(&self) -> &[NoteScriptDiagnostic] {
        &self.diagnostics
    }
    pub const fn work(&self) -> NoteTransformWork {
        self.work
    }
}

/// The note that an error is about.
#[derive(Clone, PartialEq, Eq)]
#[must_use]
pub struct NoteOccurrenceDiagnostic(Box<LogicalNoteOccurrence>);
impl NoteOccurrenceDiagnostic {
    pub(crate) fn new(occurrence: &LogicalNoteOccurrence) -> Self {
        Self(Box::new(occurrence.clone()))
    }
    pub fn occurrence(&self) -> &LogicalNoteOccurrence {
        &self.0
    }
}
impl std::fmt::Debug for NoteOccurrenceDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.occurrence(), f)
    }
}
impl AsRef<LogicalNoteOccurrence> for NoteOccurrenceDiagnostic {
    fn as_ref(&self) -> &LogicalNoteOccurrence {
        self.occurrence()
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum NoteIntervalError {
    #[error("onset selection end {end:?} precedes {start:?}")]
    ReversedSelection {
        start: LocalNoteTick,
        end: LocalNoteTick,
    },
    #[error("release boundary {release_boundary:?} precedes selection end {selection_end:?}")]
    ReleaseBeforeSelection {
        selection_end: LocalNoteTick,
        release_boundary: LocalNoteTick,
    },
    #[error("onset selection {selection:?} is not contained in generator window {window:?}")]
    GeneratorContext {
        selection: NoteOnsetSelection,
        window: GeneratorWindow,
    },
    #[error("note shaping failed: {0}")]
    Shape(#[from] NoteShapeError),
    #[error("note interval preparation exceeds work capacity {capacity:?}")]
    Work {
        capacity: NoteTransformWork,
        node: Option<NodeId>,
    },
    #[error("note endpoint overflows for {occurrence:?}")]
    Endpoint {
        occurrence: NoteOccurrenceDiagnostic,
    },
    #[error("a logical note occurrence is repeated: {occurrence:?}")]
    DuplicateOccurrence {
        occurrence: NoteOccurrenceDiagnostic,
    },
}

pub(crate) struct TargetNoteIntervalRequest {
    pub(crate) target: crate::note_transforms::NotePipelineTarget,
    pub(crate) placement_pass: PlacementPass,
    pub(crate) transport_pass: TransportPass,
    pub(crate) generator_window: GeneratorWindow,
    pub(crate) scope: NoteIntervalScope,
    pub(crate) limits: NoteTransformLimits,
    pub(crate) clock_capacity: NoteClockSegmentCount,
    pub(crate) stream_domain: Option<GeneratorWindow>,
}

pub(crate) struct PreparedTargetIntervals {
    pub(crate) namespace: ProjectNamespace,
    pub(crate) sources: PreparedNoteSources,
    pub(crate) probability_rejections: NoteMaterialCount,
    pub(crate) script_rejections: NoteMaterialCount,
    pub(crate) diagnostics: Vec<NoteScriptDiagnostic>,
    pub(crate) stream_rejections: Vec<crate::placement_source::NoteStreamRejection>,
    pub(crate) dispositions: Vec<NoteIntervalDisposition>,
    pub(crate) work: NoteTransformWork,
}

impl ProjectDocument {
    /// Prepare bounded musical candidates from the complete shaped pipeline.
    /// This does not prove generated-prehistory coverage or admit saved sources.
    pub fn prepare_note_intervals(
        &self,
        request: NoteIntervalRequest,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedNoteIntervals, NoteIntervalError> {
        self.prepare_note_intervals_in_domain(request, limits, clock_capacity, None)
    }
    pub(crate) fn prepare_note_intervals_in_domain(
        &self,
        request: NoteIntervalRequest,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
        stream_domain: Option<GeneratorWindow>,
    ) -> Result<PreparedNoteIntervals, NoteIntervalError> {
        let prepared = self.prepare_target_note_intervals(TargetNoteIntervalRequest {
            target: crate::note_transforms::NotePipelineTarget::Placement(request.placement),
            placement_pass: request.placement_pass,
            transport_pass: request.transport_pass,
            generator_window: request.generator_window,
            scope: request.scope,
            limits,
            clock_capacity,
            stream_domain,
        })?;
        Ok(PreparedNoteIntervals {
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
    pub(crate) fn prepare_target_note_intervals(
        &self,
        request: TargetNoteIntervalRequest,
    ) -> Result<PreparedTargetIntervals, NoteIntervalError> {
        let TargetNoteIntervalRequest {
            target,
            placement_pass,
            transport_pass,
            generator_window,
            scope,
            limits,
            clock_capacity,
            stream_domain,
        } = request;
        let selection = scope.onsets;
        if selection.start < generator_window.start() || selection.end > generator_window.end() {
            return Err(NoteIntervalError::GeneratorContext {
                selection,
                window: generator_window,
            });
        }
        let input = self
            .prepare_shaped_note_transforms_with_request(
                crate::note_transforms::NoteTransformRequest {
                    target,
                    placement_pass,
                    transport_pass,
                    window: generator_window,
                    limits,
                    clock_capacity,
                    stream_domain,
                },
            )
            .map_err(|error| match error {
                NoteShapeError::Work { capacity, node } => {
                    NoteIntervalError::Work { capacity, node }
                }
                other => NoteIntervalError::Shape(other),
            })?
            .into_interval_parts();
        let work = input
            .work
            .get()
            .checked_add(input.notes.len())
            .filter(|work| *work <= limits.work.get())
            .map(NoteTransformWork::new)
            .ok_or(NoteIntervalError::Work {
                capacity: limits.work,
                node: None,
            })?;
        let mut seen = BTreeSet::new();
        if let Some(repeated) = input
            .notes
            .iter()
            .find(|note| !seen.insert(note.occurrence()))
        {
            return Err(NoteIntervalError::DuplicateOccurrence {
                occurrence: NoteOccurrenceDiagnostic::new(repeated.occurrence()),
            });
        }
        let mut dispositions = Vec::with_capacity(input.notes.len());
        for note in input.notes {
            let resolved =
                resolve_interval(note.onset(), note.duration().as_optional_span(), scope)
                    .ok_or_else(|| NoteIntervalError::Endpoint {
                        occurrence: NoteOccurrenceDiagnostic::new(note.occurrence()),
                    })?;
            let disposition = match resolved {
                ResolvedInterval::Positive { end, release } => {
                    NoteIntervalDisposition::Interval(PreparedNoteInterval {
                        start: NoteIntervalStart(note.onset()),
                        end: NoteIntervalEnd(end),
                        note,
                        release,
                    })
                }
                ResolvedInterval::Suppressed(reason) => {
                    NoteIntervalDisposition::Suppressed(SuppressedNoteInterval { note, reason })
                }
            };
            dispositions.push(disposition);
        }
        Ok(PreparedTargetIntervals {
            namespace: self.data().allocation.namespace(),
            sources: input.sources,
            probability_rejections: input.probability_rejections,
            script_rejections: input.script_rejections,
            diagnostics: input.diagnostics,
            stream_rejections: input.stream_rejections,
            dispositions,
            work,
        })
    }
}

enum ResolvedInterval {
    Positive {
        end: LocalNoteTick,
        release: NoteIntervalRelease,
    },
    Suppressed(NoteIntervalSuppression),
}

fn resolve_interval(
    onset: LocalNoteTick,
    duration: Option<TickSpan>,
    scope: NoteIntervalScope,
) -> Option<ResolvedInterval> {
    // Check even unselected finite endpoints, without narrowing the u64 span.
    let natural = match duration {
        Some(span) => Some(LocalNoteTick::new(
            onset.get().checked_add(i128::from(span.as_u64()))?,
        )),
        None => None,
    };
    let suppression = if natural == Some(onset) {
        Some(NoteIntervalSuppression::ZeroDuration)
    } else if onset < scope.onsets.start || onset >= scope.onsets.end {
        Some(NoteIntervalSuppression::OutsideSelection)
    } else {
        None
    };
    if let Some(reason) = suppression {
        return Some(ResolvedInterval::Suppressed(reason));
    }
    // Selection guarantees onset < selection.end <= release_boundary.
    let (end, release) = match natural {
        Some(end) if end <= scope.release_boundary => (end, NoteIntervalRelease::Natural),
        Some(_) => (scope.release_boundary, NoteIntervalRelease::ReleaseBoundary),
        None => (scope.release_boundary, NoteIntervalRelease::UntilBoundary),
    };
    Some(ResolvedInterval::Positive { end, release })
}

#[cfg(test)]
mod tests;

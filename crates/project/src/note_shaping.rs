//! Post-graph note-shape scalars, with input intent separate from effective data.

#[cfg(test)]
mod pipeline_parent;

use perty_core::MidiNote;

use crate::{
    document::ProjectDocument,
    identity::{NodeId, PlacementId},
    note_clock::NoteClockSegmentCount,
    note_generation::GeneratorWindow,
    note_script::NoteScriptDiagnostic,
    note_script_math::gated_duration,
    note_sources::{NoteSourceRecord, PreparedNoteSources},
    note_transforms::{
        NoteMaterialCount, NoteTransformError, NoteTransformLimits, NoteTransformRequest,
        NoteTransformWork, ScriptedNoteTransformError,
    },
    notes::{NoteGlide, NoteVelocity, TickSpan, Vibrato},
    occurrence::{LocalNoteTick, LogicalNoteOccurrence, PlacementPass, TransportPass},
    sampling::UnitValue,
};
use thiserror::Error;

/// Velocity after the exactly-once post-graph scalar stage.
///
/// ```compile_fail
/// use perty_project::{note_shaping::EffectiveNoteVelocity, note_sources::NoteSourceRecord};
/// fn input_is_not_effective(note: &NoteSourceRecord) {
///     let _: EffectiveNoteVelocity = note.velocity();
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct EffectiveNoteVelocity(NoteVelocity);
impl EffectiveNoteVelocity {
    pub const fn as_velocity(self) -> NoteVelocity {
        self.0
    }
}

/// Effective musical duration, including distinct zero and until-cut values.
/// It is not yet a clipped or clock-projected renderer duration.
///
/// ```compile_fail
/// use perty_project::{note_shaping::EffectiveNoteDuration, note_sources::NoteSourceRecord};
/// fn input_is_not_effective(note: &NoteSourceRecord) {
///     let _: EffectiveNoteDuration = note.duration();
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct EffectiveNoteDuration(Option<TickSpan>);
impl EffectiveNoteDuration {
    pub const fn as_optional_span(self) -> Option<TickSpan> {
        self.0
    }
}

/// One shaped result. Input expression is diagnostic intent, not an instruction
/// to apply its scalars again. Subsequent voice work receives vibrato/glide intent.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct ShapedNoteRecord {
    input: NoteSourceRecord,
    velocity: EffectiveNoteVelocity,
    duration: EffectiveNoteDuration,
}
impl ShapedNoteRecord {
    /// Post-graph input for auditing intent; use the effective output getters
    /// for rendering, rather than applying these retained scalars again.
    pub const fn input(&self) -> &NoteSourceRecord {
        &self.input
    }
    pub fn occurrence(&self) -> &LogicalNoteOccurrence {
        self.input.occurrence()
    }
    pub const fn onset(&self) -> LocalNoteTick {
        self.input.onset()
    }
    pub const fn pitch(&self) -> MidiNote {
        self.input.pitch()
    }
    pub const fn velocity(&self) -> EffectiveNoteVelocity {
        self.velocity
    }
    pub const fn duration(&self) -> EffectiveNoteDuration {
        self.duration
    }
    pub const fn legato(&self) -> bool {
        self.input.legato()
    }
    pub const fn glide(&self) -> Option<&NoteGlide> {
        self.input.glide()
    }
    pub fn vibrato(&self) -> Option<&Vibrato> {
        self.input.expression().and_then(|e| e.vibrato.as_ref())
    }
}

/// Effective output is not a pre-expression source-record slice.
///
/// ```compile_fail
/// use perty_project::{note_shaping::PreparedShapedNoteTransforms, note_sources::NoteSourceRecord};
/// fn source_consumer(_: &[NoteSourceRecord]) {}
/// fn cannot_substitute(output: &PreparedShapedNoteTransforms) {
///     source_consumer(output.notes());
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedShapedNoteTransforms {
    sources: PreparedNoteSources,
    probability_rejections: NoteMaterialCount,
    script_rejections: NoteMaterialCount,
    diagnostics: Vec<NoteScriptDiagnostic>,
    stream_rejections: Vec<crate::placement_source::NoteStreamRejection>,
    notes: Vec<ShapedNoteRecord>,
    work: NoteTransformWork,
}
pub(crate) struct ShapedPreparationParts {
    pub(crate) sources: PreparedNoteSources,
    pub(crate) probability_rejections: NoteMaterialCount,
    pub(crate) script_rejections: NoteMaterialCount,
    pub(crate) diagnostics: Vec<NoteScriptDiagnostic>,
    pub(crate) stream_rejections: Vec<crate::placement_source::NoteStreamRejection>,
    pub(crate) notes: Vec<ShapedNoteRecord>,
    pub(crate) work: NoteTransformWork,
}
impl PreparedShapedNoteTransforms {
    pub(crate) fn into_interval_parts(self) -> ShapedPreparationParts {
        ShapedPreparationParts {
            stream_rejections: self.stream_rejections,
            sources: self.sources,
            probability_rejections: self.probability_rejections,
            script_rejections: self.script_rejections,
            diagnostics: self.diagnostics,
            notes: self.notes,
            work: self.work,
        }
    }
    /// Authored input intent for diagnostics, not effective output material.
    pub const fn source_intent(&self) -> &PreparedNoteSources {
        &self.sources
    }
    pub fn notes(&self) -> &[ShapedNoteRecord] {
        &self.notes
    }
    pub const fn work(&self) -> NoteTransformWork {
        self.work
    }
    pub const fn probability_rejections(&self) -> NoteMaterialCount {
        self.probability_rejections
    }
    pub const fn script_rejections(&self) -> NoteMaterialCount {
        self.script_rejections
    }
    pub fn diagnostics(&self) -> &[NoteScriptDiagnostic] {
        &self.diagnostics
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum NoteShapeError {
    #[error(transparent)]
    Storage(#[from] crate::note_intervals::NoteIntervalStorageError),
    #[error("native note shaping requires a supported arithmetic environment: {0}")]
    Environment(#[from] perty_script::PortableNoteEvaluationError),
    #[error("pre-expression note transformation failed: {0}")]
    Transform(#[from] ScriptedNoteTransformError),
    #[error("native note preparation exceeds work capacity {capacity:?}")]
    Work {
        capacity: NoteTransformWork,
        node: Option<NodeId>,
    },
    #[error("post-graph scalar arithmetic is unrepresentable for {occurrence:?}")]
    Arithmetic {
        occurrence: crate::note_intervals::NoteOccurrenceDiagnostic,
    },
}

const ENVIRONMENT_WORK: NoteTransformWork = NoteTransformWork::new(16);

impl ProjectDocument {
    /// Apply note-shape scalars exactly once after all qualified Note Grid work.
    /// Preserve the input sequence and zero data records; final saved-source
    /// admission must suppress zero projected intervals before emitting edges.
    pub fn prepare_shaped_note_transforms(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        window: GeneratorWindow,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedShapedNoteTransforms, NoteShapeError> {
        self.prepare_shaped_note_transforms_with_request(NoteTransformRequest {
            target: crate::note_transforms::NotePipelineTarget::Placement(placement),
            placement_pass,
            transport_pass,
            window,
            limits,
            clock_capacity,
            stream_domain: None,
        })
    }
    pub(crate) fn prepare_shaped_note_transforms_with_request(
        &self,
        request: NoteTransformRequest,
    ) -> Result<PreparedShapedNoteTransforms, NoteShapeError> {
        let limits = request.limits;
        let work_error = || NoteShapeError::Work {
            capacity: limits.work,
            node: None,
        };
        let mut input_limits = limits;
        input_limits.work = NoteTransformWork::new(
            limits
                .work
                .get()
                .checked_sub(ENVIRONMENT_WORK.get())
                .ok_or_else(work_error)?,
        );
        perty_script::validate_portable_note_environment()?;
        let input = self
            .prepare_scripted_note_transforms_with_request(NoteTransformRequest {
                limits: input_limits,
                ..request
            })
            .map_err(|error| match error {
                ScriptedNoteTransformError::Transform(NoteTransformError::Work {
                    node, ..
                }) => NoteShapeError::Work {
                    capacity: limits.work,
                    node,
                },
                other => NoteShapeError::Transform(other),
            })?
            .into_preparation_parts();
        let mut work = input
            .work
            .get()
            .checked_add(ENVIRONMENT_WORK.get())
            .and_then(|n| n.checked_add(input.notes.len()))
            .filter(|n| *n <= limits.work.get())
            .ok_or_else(work_error)?;
        let mut notes = crate::note_intervals::storage::reserve(
            NoteMaterialCount::new(input.notes.len()),
            "shaped notes",
        )?;
        for note in input.notes {
            let arithmetic = || match crate::note_intervals::storage::copy_error(note.occurrence())
            {
                Ok(occurrence) => NoteShapeError::Arithmetic { occurrence },
                Err(error) => NoteShapeError::Storage(error),
            };
            let expression = note.expression();
            let mut operations = 0usize;
            if let Some(expression) = expression {
                operations += usize::from(expression.accent.is_some());
                operations += usize::from(expression.ghost);
                operations += usize::from(
                    expression.gate.is_some()
                        && note.duration().is_some_and(|d| d.as_u64() > 0)
                        && !note.legato(),
                );
            }
            work = work
                .checked_add(operations)
                .filter(|n| *n <= limits.work.get())
                .ok_or_else(work_error)?;
            let velocity = shaped_velocity(&note).ok_or_else(arithmetic)?;
            let duration = match (note.duration(), expression.and_then(|e| e.gate)) {
                (Some(duration), Some(gate)) if !note.legato() && duration.as_u64() > 0 => {
                    let shaped = gated_duration(duration, gate).ok_or_else(arithmetic)?;
                    Some(TickSpan::new(shaped.as_u64().max(1)))
                }
                (duration, _) => duration,
            };
            crate::note_intervals::storage::push(
                &mut notes,
                ShapedNoteRecord {
                    input: note,
                    velocity: EffectiveNoteVelocity(velocity),
                    duration: EffectiveNoteDuration(duration),
                },
                "shaped notes",
            )?;
        }
        Ok(PreparedShapedNoteTransforms {
            stream_rejections: input.stream_rejections,
            sources: input.sources,
            probability_rejections: input.probability_rejections,
            script_rejections: input.script_rejections,
            diagnostics: input.diagnostics,
            notes,
            work: NoteTransformWork::new(work),
        })
    }
}

fn shaped_velocity(note: &NoteSourceRecord) -> Option<NoteVelocity> {
    let Some(expression) = note.expression() else {
        return Some(note.velocity());
    };
    let mut factor = expression
        .accent
        .map_or(1.0, |gain| gain.as_gain().as_f32());
    if expression.ghost {
        factor *= 0.4;
    }
    if !factor.is_finite() {
        return None;
    }
    if factor == 1.0 {
        return Some(note.velocity());
    }
    let value = note.velocity().as_unit().as_normalized().as_f32() * factor;
    UnitValue::try_from(value.clamp(0.0, 1.0))
        .ok()
        .map(NoteVelocity::new)
}

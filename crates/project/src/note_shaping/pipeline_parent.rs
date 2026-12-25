//! Complete frozen 9344f2c0 method. Name/visibility/import/call adapters only;
//! occurrence diagnostic representation uses the new checked capture helper.
use super::*;
impl ProjectDocument {
    pub(crate) fn prepare_shaped_note_transforms_with_request_parent(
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
        let mut notes = Vec::with_capacity(input.notes.len());
        for note in input.notes {
            let arithmetic = || NoteShapeError::Arithmetic {
                occurrence: crate::note_intervals::storage::copy_error(note.occurrence()).unwrap(),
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
            notes.push(ShapedNoteRecord {
                input: note,
                velocity: EffectiveNoteVelocity(velocity),
                duration: EffectiveNoteDuration(duration),
            });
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

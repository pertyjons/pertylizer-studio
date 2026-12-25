//! Complete frozen 9344f2c0 method. Name/visibility/import/call adapters only;
//! occurrence diagnostic representation uses the new checked capture helper.
use super::*;
use std::collections::BTreeSet;
impl ProjectDocument {
    pub(crate) fn prepare_note_intervals_in_domain_parent(
        &self,
        request: NoteIntervalRequest,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
        stream_domain: Option<GeneratorWindow>,
    ) -> Result<PreparedNoteIntervals, NoteIntervalError> {
        let selection = request.scope.onsets;
        if selection.start < request.generator_window.start()
            || selection.end > request.generator_window.end()
        {
            return Err(NoteIntervalError::GeneratorContext {
                selection,
                window: request.generator_window,
            });
        }
        let input = self
            .prepare_shaped_note_transforms_with_request_parent(
                crate::note_transforms::NoteTransformRequest {
                    target: crate::note_transforms::NotePipelineTarget::Placement(
                        request.placement,
                    ),
                    placement_pass: request.placement_pass,
                    transport_pass: request.transport_pass,
                    window: request.generator_window,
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
        {
            let mut seen = BTreeSet::new();
            for note in &input.notes {
                if !seen.insert(note.occurrence()) {
                    return Err(NoteIntervalError::DuplicateOccurrence {
                        occurrence: crate::note_intervals::storage::copy_error(note.occurrence())
                            .unwrap(),
                    });
                }
            }
        }
        let mut dispositions = Vec::with_capacity(input.notes.len());
        for note in input.notes {
            let resolved = resolve_interval(
                note.onset(),
                note.duration().as_optional_span(),
                request.scope,
            )
            .ok_or_else(|| NoteIntervalError::Endpoint {
                occurrence: crate::note_intervals::storage::copy_error(note.occurrence()).unwrap(),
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
        Ok(PreparedNoteIntervals {
            namespace: self.data().allocation.namespace(),
            request,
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

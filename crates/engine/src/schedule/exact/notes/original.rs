//! Frozen projected admission from 932c049e; imports/caller/type/visibility only.
use super::*;
use std::collections::BTreeMap;
#[derive(Debug, Error)]
pub enum OriginalNoteBuildError {
    #[error("projection rate {projected:?} differs from plan rate {planned:?}")]
    SampleRate {
        projected: SampleRate,
        planned: SampleRate,
    },
    #[error("logical key at input {duplicate:?} repeats input {first:?}")]
    Duplicate {
        first: ProjectionInputIndex,
        duplicate: ProjectionInputIndex,
    },
    #[error("positive frame input {input:?} has no note target")]
    MissingTarget { input: ProjectionInputIndex },
    #[error("input {input:?} targets {actual}, expected {expected}")]
    ForeignTarget {
        input: ProjectionInputIndex,
        expected: PlanId,
        actual: PlanId,
    },
    #[error("exact note event count overflows")]
    EventCountOverflow,
    #[error("exact notes need {required:?} events, capacity is {capacity:?}")]
    Events {
        required: ExactNoteEventCount,
        capacity: ExactNoteEventCount,
    },
    #[error("exact note preparation exceeds work capacity {capacity:?}")]
    Work { capacity: ProjectionWork },
    #[error("exact note reference allocation failed: {0}")]
    Reference(#[from] ExactReferenceError),
    #[error(transparent)]
    Admission(#[from] Box<ExactNoteAdmissionFailure>),
    #[error("inconsistent prepared note input {input:?}")]
    InconsistentInput { input: ProjectionInputIndex },
}

pub(super) fn admit_projected_notes<T: ProjectedNoteIntent>(
    plan: &CompiledPlan,
    projection: PreparedIntervalProjection<T>,
    limits: ExactNoteBuildLimits,
) -> Result<AdmittedProjectedNotes<T>, OriginalNoteBuildError> {
    if projection.sample_rate().as_f32().to_bits() != plan.sample_rate().as_f32().to_bits() {
        return Err(OriginalNoteBuildError::SampleRate {
            projected: projection.sample_rate(),
            planned: plan.sample_rate(),
        });
    }
    let dispositions = projection.dispositions();
    let positive = dispositions
        .iter()
        .filter(|d| matches!(d, IntervalProjectionDisposition::Interval(_)))
        .count();
    let count = positive
        .checked_mul(2)
        .ok_or(OriginalNoteBuildError::EventCountOverflow)?;
    if count > limits.events.get() {
        return Err(OriginalNoteBuildError::Events {
            required: ExactNoteEventCount::new(count),
            capacity: limits.events,
        });
    }
    let work = dispositions
        .len()
        .checked_mul(2)
        .and_then(|n| n.checked_add(positive))
        .and_then(|n| count.checked_mul(2).and_then(|edges| n.checked_add(edges)))
        .and_then(|n| n.checked_add(projection.work().get()))
        .filter(|n| *n <= limits.work.get())
        .map(ProjectionWork::new)
        .ok_or(OriginalNoteBuildError::Work {
            capacity: limits.work,
        })?;
    let mut targets = Vec::with_capacity(dispositions.len());
    {
        let mut keys = BTreeMap::new();
        for (index, disposition) in dispositions.iter().enumerate() {
            let input = ProjectionInputIndex::new(index);
            let source = intent(disposition);
            if let Some(first) = keys.insert(source.logical_key(), input) {
                return Err(OriginalNoteBuildError::Duplicate {
                    first,
                    duplicate: input,
                });
            }
            let target = source.target();
            if let Some(target) = target {
                if target.slot.plan() != plan.id() {
                    return Err(OriginalNoteBuildError::ForeignTarget {
                        input,
                        expected: plan.id(),
                        actual: target.slot.plan(),
                    });
                }
            } else if matches!(disposition, IntervalProjectionDisposition::Interval(_)) {
                return Err(OriginalNoteBuildError::MissingTarget { input });
            }
            targets.push(target);
        }
    }
    let mut edges = Vec::with_capacity(count);
    let mut references = Vec::with_capacity(dispositions.len());
    let mut issuer = ExactNoteIssuer::new()?;
    for (index, disposition) in dispositions.iter().enumerate() {
        if let IntervalProjectionDisposition::Interval(note) = disposition {
            let input = ProjectionInputIndex::new(index);
            references.push(Some(issuer.issue()?));
            edges.push(Edge {
                position: note.start(),
                tick: note.musical_interval().start(),
                kind: EdgeKind::Start,
                input,
            });
            edges.push(Edge {
                position: note.end(),
                tick: note.musical_interval().end(),
                kind: EdgeKind::Release,
                input,
            });
        } else {
            references.push(None);
        }
    }
    // The input position makes this a total key; stability of the sort is not
    // an implicit policy. References never participate in ordering or seeds.
    edges.sort_unstable_by_key(|edge| {
        (
            edge.position,
            matches!(edge.kind, EdgeKind::Start),
            edge.tick,
            edge.input.get(),
        )
    });
    let mut events = Vec::with_capacity(count);
    let mut event_inputs = Vec::with_capacity(count);
    for edge in edges {
        let missing = || OriginalNoteBuildError::InconsistentInput { input: edge.input };
        let target = targets
            .get(edge.input.get())
            .copied()
            .flatten()
            .ok_or_else(missing)?;
        let note = references
            .get(edge.input.get())
            .copied()
            .flatten()
            .ok_or_else(missing)?;
        let payload = match edge.kind {
            EdgeKind::Repitch(_) | EdgeKind::PhraseEnd(_) => unreachable!("polyphonic reference"),
            EdgeKind::Start => ExactCompiledPayload::NoteOn {
                slot: target.slot,
                key: target.key,
                velocity: target.velocity,
                note,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
            EdgeKind::Release => ExactCompiledPayload::NoteOff {
                slot: target.slot,
                key: target.key,
                note,
            },
        };
        events.push(ExactPlanEvent::new(edge.position, payload));
        event_inputs.push(ExactEventOrigin::Note(edge.input));
    }
    let stream = match crate::schedule::exact::storage_original::admit(plan, &issuer, &events) {
        Ok(stream) => stream,
        Err(cause) => {
            return Err(Box::new(ExactNoteAdmissionFailure {
                cause,
                event_inputs,
            })
            .into());
        }
    };
    Ok(AdmittedProjectedNotes {
        projection,
        references,
        event_inputs,
        stream,
        work,
    })
}

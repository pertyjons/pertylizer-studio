//! Public additional-byte witnesses; caller and inherited projection owners are separate.
use perty_engine as engine;
#[path = "support/schedule_storage_fixture.rs"]
mod fixture;
use engine::{
    ir::StealingPolicy,
    plan::CompiledPlan,
    quantities::SampleRate,
    schedule::{
        ScheduleEventCount, ScheduleStorageError,
        exact::{
            AdmittedExactCompiledStream, ExactAdmissionStorageQuote, ExactCompiledPayload,
            ExactNoteIssuer, ExactPlanEvent,
            notes::{
                AdmittedProjectedNotes, ExactNoteBuildError, ExactNoteBuildLimits,
                ExactNoteEventCount, ExactNoteTarget, ProjectedNoteIntent,
                ProjectedNoteStorageQuote, admit_projected_notes,
            },
        },
    },
    tempo::{
        Bpm, MusicalTick, TempoMap,
        projection::{
            IntervalProjectionInput as Input, ProjectionInputCount, ProjectionInputIndex,
            ProjectionInterval, ProjectionLimits, ProjectionWork, project_intervals,
        },
    },
    time::{FrameCount, PlanPosition},
};
fn target(plan: &CompiledPlan) -> ExactNoteTarget {
    let engine::schedule::CompiledPayload::NoteOn {
        slot,
        key,
        velocity,
    } = fixture::event(plan, 0, true, 60).payload()
    else {
        unreachable!()
    };
    ExactNoteTarget::new(slot, key, velocity)
}
fn limits() -> ExactNoteBuildLimits {
    ExactNoteBuildLimits {
        events: ExactNoteEventCount::new(100000),
        work: ProjectionWork::new(1000000),
    }
}
fn exact_events(
    plan: &CompiledPlan,
    issuer: &mut ExactNoteIssuer,
    pairs: usize,
) -> Vec<ExactPlanEvent> {
    let target = target(plan);
    let mut out = Vec::new();
    for index in 0..pairs {
        let note = issuer.issue().unwrap();
        let at = u64::try_from(index * 100).unwrap();
        out.push(ExactPlanEvent::new(
            PlanPosition::new(at),
            ExactCompiledPayload::NoteOn {
                slot: target.slot(),
                key: target.key(),
                velocity: target.velocity(),
                note,
                articulation: perty_engine::articulation::PreparedVoiceArticulation::NONE,
            },
        ));
        out.push(ExactPlanEvent::new(
            PlanPosition::new(at + 30),
            ExactCompiledPayload::NoteOff {
                slot: target.slot(),
                key: target.key(),
                note,
            },
        ));
    }
    out
}
#[test]
fn public_exact_admission_peak_and_retained_bytes_fit_readonly_complete_quote() {
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        StealingPolicy::SameNote {
            fade: FrameCount::ZERO,
        },
    ] {
        let plan = fixture::plan(policy, 2);
        let mut issuer = ExactNoteIssuer::new().unwrap();
        for count in [0, 1, 2, 32, 128] {
            let input = exact_events(&plan, &mut issuer, count);
            let mut quote = None;
            let info = allocation_counter::measure(|| {
                quote = Some(
                    ExactAdmissionStorageQuote::for_plan(
                        &plan,
                        ScheduleEventCount::new(input.len()),
                    )
                    .unwrap(),
                );
            });
            assert_eq!(info.count_total, 0);
            let quote = quote.unwrap();
            let mut result = None;
            let info = allocation_counter::measure(|| {
                result = Some(AdmittedExactCompiledStream::admit(&plan, &issuer, &input).unwrap());
            });
            let stream = result.unwrap();
            assert!(info.bytes_max <= quote.construction_backing_bound().get());
            assert_eq!(
                u64::try_from(info.bytes_current).unwrap(),
                quote.retained_backing_bound().get()
            );
            assert_eq!(
                stream.retained_backing_bytes().unwrap(),
                quote.retained_backing_bound()
            );
        }
    }
}
#[derive(Debug)]
struct Thin {
    key: usize,
    target: Option<ExactNoteTarget>,
}
impl ProjectedNoteIntent for Thin {
    type LogicalKey = usize;
    fn logical_key(&self) -> &usize {
        &self.key
    }
    fn target(&self) -> Option<ExactNoteTarget> {
        self.target
    }
}
#[derive(Debug)]
struct Fat {
    key: String,
    target: Option<ExactNoteTarget>,
}
impl ProjectedNoteIntent for Fat {
    type LogicalKey = str;
    fn logical_key(&self) -> &str {
        &self.key
    }
    fn target(&self) -> Option<ExactNoteTarget> {
        self.target
    }
}
fn projected<T>(inputs: Vec<Input<T>>) -> engine::tempo::projection::PreparedIntervalProjection<T> {
    let map = TempoMap::new(
        Bpm::new(120.0).unwrap(),
        &[],
        SampleRate::new(48000.0).unwrap(),
    )
    .unwrap();
    project_intervals(
        map,
        inputs,
        ProjectionLimits {
            inputs: ProjectionInputCount::new(10000),
            work: ProjectionWork::new(1000000),
        },
    )
    .unwrap()
}
fn interval<T>(index: usize, payload: T) -> Input<T> {
    let start = u64::try_from(index * 100).unwrap();
    Input::Interval {
        interval: ProjectionInterval::new(MusicalTick::new(start), MusicalTick::new(start + 10))
            .unwrap(),
        payload,
    }
}
fn measure_projected<T: ProjectedNoteIntent>(plan: &CompiledPlan, inputs: Vec<Input<T>>) {
    let input = projected(inputs);
    let mut quote = None;
    let info = allocation_counter::measure(|| {
        quote = Some(ProjectedNoteStorageQuote::for_projection(plan, &input).unwrap());
    });
    assert_eq!(info.count_total, 0);
    let quote = quote.unwrap();
    let capacity = ProjectedNoteStorageQuote::for_capacity::<T>(
        plan,
        ProjectionInputCount::new(input.dispositions().len()),
    )
    .unwrap();
    assert!(quote.construction_backing_bound() <= capacity.construction_backing_bound());
    let mut result: Option<AdmittedProjectedNotes<T>> = None;
    let info = allocation_counter::measure(|| {
        result = Some(admit_projected_notes(plan, input, limits()).unwrap());
    });
    let admitted = result.unwrap();
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        quote.retained_additional_backing_bound().get()
    );
    assert_eq!(
        admitted.additional_backing_bytes().unwrap(),
        quote.retained_additional_backing_bound()
    );
}
#[test]
fn sized_and_unsized_nonclone_intents_fit_composed_bounds_with_inherited_payloads() {
    let plan = fixture::plan(StealingPolicy::None, 2);
    let target = Some(target(&plan));
    for count in [0, 1, 2, 16, 64] {
        measure_projected(
            &plan,
            (0..count)
                .map(|i| {
                    let intent = Thin {
                        key: count - i,
                        target,
                    };
                    if i % 3 == 0 {
                        Input::Omitted(intent)
                    } else {
                        interval(i, intent)
                    }
                })
                .collect(),
        );
        measure_projected(
            &plan,
            (0..count)
                .map(|i| {
                    let intent = Fat {
                        key: format!("key-{:04}", count - i),
                        target,
                    };
                    if i % 3 == 0 {
                        Input::Omitted(intent)
                    } else {
                        interval(i, intent)
                    }
                })
                .collect(),
        );
        let thin = ProjectedNoteStorageQuote::for_capacity::<Thin>(
            &plan,
            ProjectionInputCount::new(count),
        )
        .unwrap();
        let fat =
            ProjectedNoteStorageQuote::for_capacity::<Fat>(&plan, ProjectionInputCount::new(count))
                .unwrap();
        let difference = count
            * (size_of::<(&str, ProjectionInputIndex)>()
                - size_of::<(&usize, ProjectionInputIndex)>());
        assert_eq!(
            fat.construction_backing_bound().get() - thin.construction_backing_bound().get(),
            u64::try_from(difference).unwrap()
        );
    }
}
#[test]
fn failure_origin_retention_and_inherited_deallocation_reconcile_without_error_box() {
    let plan = fixture::plan(StealingPolicy::None, 1);
    let target = Some(target(&plan));
    for duplicate in [false, true] {
        let input = if duplicate {
            projected(vec![
                interval(0, Thin { key: 0, target }),
                interval(1, Thin { key: 0, target }),
            ])
        } else {
            projected(
                (0..512)
                    .map(|key| Input::Interval {
                        interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(1))
                            .unwrap(),
                        payload: Thin { key, target },
                    })
                    .collect(),
            )
        };
        let inherited = input.disposition_backing_bytes().unwrap().get()
            + input.tempo_map().storage_backing_bytes().unwrap().get();
        let quote = ProjectedNoteStorageQuote::for_projection(&plan, &input).unwrap();
        let mut result = None;
        let info = allocation_counter::measure(|| {
            result = Some(admit_projected_notes(&plan, input, limits()).unwrap_err());
        });
        let error = result.unwrap();
        assert!(info.bytes_max <= quote.construction_backing_bound().get());
        let retained = info.bytes_current + i64::try_from(inherited).unwrap();
        match error {
            ExactNoteBuildError::Admission(failure) => {
                assert!(!duplicate);
                assert_eq!(failure.event_inputs().len(), quote.events().get());
                assert_eq!(
                    retained,
                    i64::try_from(quote.failure_backing_bound().get()).unwrap()
                );
            }
            ExactNoteBuildError::Duplicate { .. } => {
                assert!(duplicate);
                assert_eq!(retained, 0);
            }
            other => panic!("unexpected refusal: {other}"),
        }
    }
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let mut input = exact_events(&plan, &mut issuer, 2);
    input.reverse();
    let info = allocation_counter::measure(|| {
        assert!(AdmittedExactCompiledStream::admit(&plan, &issuer, &input).is_err());
    });
    assert_eq!(info.bytes_current, 0);
    let info = allocation_counter::measure(|| {
        assert_eq!(
            ProjectedNoteStorageQuote::for_capacity::<Fat>(
                &plan,
                ProjectionInputCount::new(usize::MAX)
            ),
            Err(ScheduleStorageError::Layout)
        );
    });
    assert_eq!(info.count_total, 0);
}

#[test]
fn preplan_metadata_quotes_match_the_existing_plan_entry_points_without_allocating() {
    use engine::quantities::HeldNoteCount;
    use engine::schedule::{ScheduleStorageQuote, exact::ExactAdmissionStorageQuote};
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        StealingPolicy::SameNote {
            fade: FrameCount::ZERO,
        },
    ] {
        let plan = fixture::plan(policy, 2);
        let producer = plan.compiled_note_producer().unwrap();
        let compiled = plan.note_producer_ranges()[usize::from(producer.as_u16())];
        for count in [0, 1, 2, 32, 1000] {
            let events = ScheduleEventCount::new(count);
            let inputs = ProjectionInputCount::new(count);
            let info = allocation_counter::measure(|| {
                assert_eq!(
                    ScheduleStorageQuote::for_plan(&plan, events).unwrap(),
                    ScheduleStorageQuote::for_producer(events, compiled, policy).unwrap()
                );
                assert_eq!(
                    ExactAdmissionStorageQuote::for_plan(&plan, events).unwrap(),
                    ExactAdmissionStorageQuote::for_producers(
                        events,
                        plan.note_producer_ranges(),
                        compiled,
                        policy
                    )
                    .unwrap()
                );
                assert_eq!(
                    ProjectedNoteStorageQuote::for_capacity::<Thin>(&plan, inputs).unwrap(),
                    ProjectedNoteStorageQuote::for_capacity_with_producers::<Thin>(
                        inputs,
                        plan.note_producer_ranges(),
                        compiled,
                        policy
                    )
                    .unwrap()
                );
            });
            assert_eq!(info.count_total, 0);
        }
        assert!(
            ScheduleStorageQuote::for_producer(
                ScheduleEventCount::new(usize::MAX),
                HeldNoteCount::measured(2),
                policy
            )
            .is_err()
        );
    }
}

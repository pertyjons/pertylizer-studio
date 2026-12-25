use super::*;
use crate::{
    host::mixed_targets::{MixedCompiledInput, PlacedInputEvent, storage_controller_plan},
    quantities::{MidiNote, NormalizedValue, Velocity},
    schedule::{
        AdmittedCompiledStream, CompiledPayload, PlanEvent, ScheduleEventCount,
        ScheduleStorageError,
        exact::{
            AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
        },
        storage as arrays,
    },
};
fn compare(
    plan: &CompiledPlan,
    events: &[PlacedInputEvent],
) -> Result<MixedTokenized, MixedTokenizeError> {
    let producer = plan.compiled_note_producer().unwrap();
    let span = Range {
        start: 0,
        len: plan.note_producer_ranges()[0].get(),
    };
    let epoch = StreamEpoch::from_raw(17);
    let new = tokenize_compiled(plan, producer, span, epoch, events);
    let old = tokenize_original::tokenize_compiled_original(plan, producer, span, epoch, events);
    match (&new, &old) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a.events, b.events);
            assert_eq!(a.open, b.open);
        }
        (Err(a), Err(b)) => assert_eq!(a, b),
        _ => panic!("tokenization result changed"),
    }
    new
}
fn address(slot: NoteSlot, key: u8) -> NoteAddress {
    NoteAddress {
        slot,
        key: MidiNote::new(key).unwrap(),
        reference: None,
    }
}
fn positive(plan: &CompiledPlan) -> Vec<PlacedInputEvent> {
    let a = address(plan.resolve_note(crate::ir::NodeId::new(2)).unwrap(), 60);
    let b = address(
        plan.resolve_note(crate::ir::NodeId::new(12))
            .unwrap_or(a.slot),
        61,
    );
    [
        StampPayload::NoteOn {
            note: a,
            velocity: Velocity::FULL,
            articulation: crate::articulation::PreparedVoiceArticulation::NONE,
        },
        StampPayload::NoteOn {
            note: b,
            velocity: Velocity::FULL,
            articulation: crate::articulation::PreparedVoiceArticulation::NONE,
        },
        StampPayload::Expression {
            note: a,
            expression: crate::controller::NoteExpression::Pressure(NormalizedValue::FULL),
        },
        StampPayload::Bend {
            note: b,
            cents: Cents::new(12.0).unwrap(),
        },
        StampPayload::NoteOff { note: a },
        StampPayload::NoteOn {
            note: a,
            velocity: Velocity::FULL,
            articulation: crate::articulation::PreparedVoiceArticulation::NONE,
        },
        StampPayload::NoteOff { note: b },
    ]
    .into_iter()
    .enumerate()
    .map(|(index, payload)| {
        PlacedInputEvent::new(SampleTime::new(u64::try_from(index).unwrap()), payload)
    })
    .collect()
}
#[test]
fn fixed_tokenizer_matches_parent_on_grouped_and_legacy_structural_and_capacity_errors() {
    let foreign = storage_controller_plan()
        .resolve_note(crate::ir::NodeId::new(2))
        .unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let references = [
        issuer.issue().unwrap(),
        issuer.issue().unwrap(),
        issuer.issue().unwrap(),
    ];
    let mut random = 0x7b16_4201_u32;
    for plan in [
        storage_controller_plan(),
        crate::identity::grouped_plan_for_tests(),
        crate::identity::grouped_mixed_groups_plan(),
    ] {
        let good = positive(&plan);
        let result = compare(&plan, &good).unwrap();
        assert_eq!(result.events.len(), 7);
        assert_eq!(result.open, vec![MixedNoteToken(0)]);
        for case in 0..400 {
            let mut events = Vec::new();
            for index in 0..case % 35 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let slot = match random % 5 {
                    0 => foreign,
                    1 => NoteSlot::new(plan.id(), usize::MAX),
                    2 => plan
                        .resolve_note(crate::ir::NodeId::new(12))
                        .unwrap_or_else(|| plan.resolve_note(crate::ir::NodeId::new(2)).unwrap()),
                    _ => plan.resolve_note(crate::ir::NodeId::new(2)).unwrap(),
                };
                let mut note = address(slot, 60 + u8::try_from((random >> 8) % 3).unwrap());
                if random & 0x10 != 0 {
                    note.reference = Some(references[usize::try_from((random >> 12) % 3).unwrap()]);
                }
                let payload = match (random >> 16) % 6 {
                    0 | 1 => StampPayload::NoteOn {
                        note,
                        velocity: Velocity::FULL,
                        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                    },
                    2 => StampPayload::NoteOff { note },
                    3 => StampPayload::Expression {
                        note,
                        expression: crate::controller::NoteExpression::Pressure(
                            NormalizedValue::FULL,
                        ),
                    },
                    4 => StampPayload::Bend {
                        note,
                        cents: Cents::new(12.0).unwrap(),
                    },
                    _ => StampPayload::SetParameter {
                        slot: crate::plan::ParameterSlot::new(plan.id(), 0),
                        value: crate::quantities::ParameterValue::ZERO,
                    },
                };
                events.push(PlacedInputEvent::new(
                    SampleTime::new(u64::try_from(index).unwrap()),
                    payload,
                ));
            }
            let _result = compare(&plan, &events);
        }
    }
}
fn owner(exact: bool) -> MixedJoinedStream {
    let plan = crate::identity::grouped_mixed_groups_plan();
    let note = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let key = MidiNote::new(60).unwrap();
    let binding = if exact {
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let reference = issuer.issue().unwrap();
        let input = [
            ExactPlanEvent::new(
                PlanPosition::ZERO,
                ExactCompiledPayload::NoteOn {
                    slot: note,
                    key,
                    velocity: Velocity::FULL,
                    note: reference,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(128),
                ExactCompiledPayload::Bend {
                    slot: note,
                    key,
                    note: reference,
                    cents: Cents::new(12.0).unwrap(),
                },
            ),
        ];
        let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &input).unwrap();
        MixedTargetAdmission::admit_exact(plan, stream, note).unwrap()
    } else {
        let input = [
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key,
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(128),
                CompiledPayload::Bend {
                    slot: note,
                    key,
                    cents: Cents::new(12.0).unwrap(),
                },
            ),
        ];
        let stream = AdmittedCompiledStream::admit(&plan, &input).unwrap();
        MixedTargetAdmission::admit(plan, stream, note).unwrap()
    };
    MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
}
#[test]
fn initial_quote_is_pure_and_bounds_actual_keyed_exact_peak_and_full_retained_owner() {
    for exact in [false, true] {
        let owner = owner(exact);
        let base = owner.control.retained_backing_bytes().unwrap().get()
            + owner.audio.retained_backing_bytes().unwrap().get();
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || quote = Some(MixedInitialStorageQuote::for_owner(&owner).unwrap())
            ),
            0
        );
        let quote = quote.unwrap();
        let mut held = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            held = Some(arrays::faults::after(6, || owner.prepare_initial()).unwrap());
        });
        let prepared = held.unwrap();
        assert_eq!(measured.count_total, 6);
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap(),
            quote.retained_additional_backing_bound().get()
        );
        assert_eq!(
            prepared.retained_backing_bytes().unwrap().get(),
            base + quote.retained_additional_backing_bound().get()
        );
        assert_eq!(prepared.events.len(), 2);
        assert_eq!(prepared.outstanding, vec![MixedNoteToken(0)]);
    }
}
#[test]
fn every_initial_allocation_failure_returns_unchanged_usable_owner_and_only_refusal_box() {
    for exact in [false, true] {
        for after in 0..6 {
            let owner = owner(exact);
            let before = format!("{owner:?}");
            let quote = MixedInitialStorageQuote::for_owner(&owner).unwrap();
            let mut refused = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                refused =
                    Some(arrays::faults::after(after, || owner.prepare_initial()).unwrap_err())
            });
            let (error, owner) = *refused.unwrap();
            assert!(matches!(
                error,
                MixedInitialPrepareError::Schedule(SchedulePrepareError::Storage(
                    ScheduleStorageError::Allocation(_)
                ))
            ));
            assert_eq!(format!("{owner:?}"), before);
            assert!(measured.bytes_max <= quote.construction_backing_bound().get());
            assert_eq!(
                measured.bytes_current,
                i64::try_from(size_of::<(MixedInitialPrepareError, MixedJoinedStream)>()).unwrap()
            );
            assert!(owner.prepare_initial().is_ok());
        }
    }
}
#[test]
fn bounded_placement_preserves_parent_timing_errors_for_both_input_families() {
    for exact in [false, true] {
        let owner = owner(exact);
        let input: &MixedCompiledInput = &owner.control.stream;
        for anchor in [
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(1)),
            StreamAnchor::new(SampleTime::new(u64::MAX), PlanPosition::ZERO),
        ] {
            let new = input.place(anchor);
            let old = input.place_original(anchor);
            match (new, old) {
                (Ok(a), Ok(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
                (Err(a), Err(b)) => assert_eq!(a, b),
                _ => panic!("placement changed"),
            }
        }
    }
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| assert!(
            MixedInitialStorageQuote::for_shape(
                ScheduleEventCount::new(usize::MAX),
                HeldNoteCount::measured(2)
            )
            .is_err()
        )),
        0
    );
}

#[test]
fn structural_fault_wins_after_overclaim_and_exact_same_key_occurrences_keep_their_tokens() {
    let foreign = storage_controller_plan()
        .resolve_note(crate::ir::NodeId::new(2))
        .unwrap();
    for plan in [
        storage_controller_plan(),
        crate::identity::grouped_plan_for_tests(),
        crate::identity::grouped_mixed_groups_plan(),
    ] {
        let note = address(plan.resolve_note(crate::ir::NodeId::new(2)).unwrap(), 60);
        let mut over = vec![
            PlacedInputEvent::new(
                SampleTime::ZERO,
                StampPayload::NoteOn {
                    note,
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE
                }
            );
            3
        ];
        let result = compare(&plan, &over);
        if plan.has_voice_group_policy() {
            assert!(matches!(
                result,
                Err(MixedTokenizeError::Schedule(
                    SchedulePrepareError::Identity {
                        event_index: 1,
                        source: IdentityError::GroupCapacity { .. }
                    }
                ))
            ));
        } else {
            assert!(matches!(
                result,
                Err(MixedTokenizeError::Schedule(
                    SchedulePrepareError::Identity {
                        event_index: 2,
                        source: IdentityError::ProducerOverEmitted { .. }
                    }
                ))
            ));
        }
        over.push(PlacedInputEvent::new(
            SampleTime::new(1),
            StampPayload::NoteOn {
                note: address(foreign, 60),
                velocity: Velocity::FULL,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        ));
        assert!(matches!(
            compare(&plan, &over),
            Err(MixedTokenizeError::Schedule(
                SchedulePrepareError::ForeignPlan { event_index: 3, .. }
            ))
        ));
    }
    let plan = storage_controller_plan();
    let slot = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let mut a = address(slot, 60);
    a.reference = Some(issuer.issue().unwrap());
    let mut b = address(slot, 60);
    b.reference = Some(issuer.issue().unwrap());
    let mut c = address(slot, 60);
    c.reference = Some(issuer.issue().unwrap());
    let events = [
        StampPayload::NoteOn {
            note: a,
            velocity: Velocity::FULL,
            articulation: crate::articulation::PreparedVoiceArticulation::NONE,
        },
        StampPayload::NoteOn {
            note: b,
            velocity: Velocity::FULL,
            articulation: crate::articulation::PreparedVoiceArticulation::NONE,
        },
        StampPayload::NoteOff { note: a },
        StampPayload::NoteOn {
            note: c,
            velocity: Velocity::FULL,
            articulation: crate::articulation::PreparedVoiceArticulation::NONE,
        },
        StampPayload::NoteOff { note: b },
    ]
    .into_iter()
    .enumerate()
    .map(|(i, payload)| PlacedInputEvent::new(SampleTime::new(u64::try_from(i).unwrap()), payload))
    .collect::<Vec<_>>();
    let result = compare(&plan, &events).unwrap();
    assert_eq!(result.open, vec![MixedNoteToken(0)]);
    assert_eq!(
        result.events[2].payload,
        MixedCompiledPayload::Off(MixedNoteToken(0))
    );
    assert_eq!(
        result.events[4].payload,
        MixedCompiledPayload::Off(MixedNoteToken(1))
    );
}

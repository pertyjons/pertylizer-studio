use super::*;
use crate::quantities::Velocity;

#[test]
fn actual_mixed_tokenizer_enforces_group_shares_without_minting_or_lending() {
    let plan = crate::identity::grouped_plan_for_tests();
    let producer = plan.compiled_note_producer().unwrap();
    let span = Range { start: 0, len: 2 };
    let a = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let key = crate::quantities::MidiNote::new(60).unwrap();
    let on = |slot, at| {
        crate::schedule::CompiledEvent::new(
            SampleTime::new(at),
            crate::schedule::CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            },
        )
    };
    for target in [2, 22] {
        let target = plan.resolve_note(crate::ir::NodeId::new(target)).unwrap();
        assert!(matches!(
            tokenize_compiled(
                &plan,
                producer,
                span,
                StreamEpoch::from_raw(0),
                &[on(a, 0), on(target, 1)]
            ),
            Err(MixedTokenizeError::Schedule(
                SchedulePrepareError::Identity {
                    event_index: 1,
                    source: IdentityError::GroupCapacity { .. }
                }
            ))
        ));
    }
    let b = plan.resolve_note(crate::ir::NodeId::new(12)).unwrap();
    let result = tokenize_compiled(
        &plan,
        producer,
        span,
        StreamEpoch::from_raw(0),
        &[on(a, 0), on(b, 1)],
    )
    .unwrap();
    assert_eq!(result.events.len(), 2);
    assert_eq!(result.open.len(), 2);
    let off = crate::schedule::CompiledEvent::new(
        SampleTime::new(1),
        crate::schedule::CompiledPayload::NoteOff { slot: a, key },
    );
    let result = tokenize_compiled(
        &plan,
        producer,
        span,
        StreamEpoch::from_raw(0),
        &[on(a, 0), off, on(a, 1)],
    )
    .unwrap();
    assert_eq!(result.open.len(), 1);
}

#[test]
fn mixed_tokenizer_keeps_later_structural_fault_ahead_of_earlier_group_overclaim() {
    let plan = crate::identity::grouped_plan_for_tests();
    let other = crate::identity::grouped_plan_for_tests();
    let on = |slot, at| {
        crate::schedule::CompiledEvent::new(
            SampleTime::new(at),
            crate::schedule::CompiledPayload::NoteOn {
                slot,
                key: crate::quantities::MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        )
    };
    let a = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let input = [
        on(a, 0),
        on(a, 1),
        on(other.resolve_note(crate::ir::NodeId::new(2)).unwrap(), 2),
    ];
    assert!(matches!(
        tokenize_compiled(
            &plan,
            plan.compiled_note_producer().unwrap(),
            Range { start: 0, len: 2 },
            StreamEpoch::from_raw(0),
            &input
        ),
        Err(MixedTokenizeError::Schedule(
            SchedulePrepareError::ForeignPlan { event_index: 2, .. }
        ))
    ));
}

#[cfg(feature = "simulated-ingress")]
fn group_source(
    plan: CompiledPlan,
) -> (
    MixedStreamControl,
    MixedStreamAudio,
    crate::ingress::PerformanceIngress,
) {
    let slot = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let stream = crate::schedule::AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let binding = MixedTargetAdmission::admit(plan, stream, slot).unwrap();
    let (control, audio) = MixedStreamControl::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let profile = crate::profile::HostProfile::harness(
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
        crate::time::FrameCount::new(256),
        crate::quantities::ChannelLayout::Stereo,
    )
    .unwrap();
    let store = crate::ingress::PerformanceIngress::prepare_mixed(
        &profile,
        &control.plan,
        &audio.live_minter,
        &audio.renderer,
        crate::ingress::IngressOrigin::Simulated,
    )
    .unwrap();
    (control, audio, store)
}
#[cfg(feature = "simulated-ingress")]
#[test]
fn split_born_mixed_source_group_denial_keeps_holds_bend_credits_and_other_group_room() {
    let plan = crate::identity::grouped_mixed_groups_plan();
    let a = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let aa = plan.resolve_note(crate::ir::NodeId::new(22)).unwrap();
    let b = plan.resolve_note(crate::ir::NodeId::new(12)).unwrap();
    let (_control, mut audio, mut store) = group_source(plan);
    let key = crate::quantities::MidiNote::new(60).unwrap();
    let bend = Some(crate::quantities::Cents::new(1.0).unwrap());
    let first = store
        .offer_mixed_note_on(
            &mut audio.live_minter,
            SampleTime::ZERO,
            a,
            key,
            Velocity::FULL,
            bend,
        )
        .unwrap();
    let before = format!("{:?}", audio.live_minter);
    let credits = store.mixed_bend_budget_for_test();
    let entries = store.ring_len_for_test();
    for target in [a, aa] {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert_eq!(
                    store.offer_mixed_note_on(
                        &mut audio.live_minter,
                        SampleTime::new(1),
                        target,
                        key,
                        Velocity::FULL,
                        bend
                    ),
                    Err(crate::ingress::IngressRefused::Dropped {
                        resource: crate::ingress::ExhaustedResource::Identity
                    })
                );
            }),
            0
        );
        assert_eq!(format!("{:?}", audio.live_minter), before);
        assert_eq!(store.holds_outstanding(), EventCount::measured(1));
        assert_eq!(store.ring_len_for_test(), entries);
        assert_eq!(store.mixed_bend_budget_for_test(), credits);
    }
    let second = store
        .offer_mixed_note_on(
            &mut audio.live_minter,
            SampleTime::ZERO,
            b,
            key,
            Velocity::FULL,
            bend,
        )
        .unwrap();
    assert_eq!(store.counters().dropped_identity(), 2);
    assert_eq!(store.counters().dropped_hold(), 0);
    assert_eq!(store.holds_outstanding(), EventCount::measured(2));
    assert_eq!(audio.live_minter.live_identities_for_test().len(), 2);
    store
        .offer_mixed_note_off(&mut audio.live_minter, SampleTime::new(2), first)
        .unwrap();
    store
        .offer_mixed_note_off(&mut audio.live_minter, SampleTime::new(2), second)
        .unwrap();
    assert_eq!(store.holds_outstanding(), EventCount::NONE);
    assert!(audio.live_minter.live_identities_for_test().is_empty());
}
#[cfg(feature = "simulated-ingress")]
#[test]
fn split_born_mixed_source_missing_grant_and_foreign_target_preserve_acceptance_budget() {
    let plan = crate::identity::grouped_plan_for_tests();
    let b = plan.resolve_note(crate::ir::NodeId::new(12)).unwrap();
    let foreign = crate::identity::grouped_plan_for_tests()
        .resolve_note(crate::ir::NodeId::new(2))
        .unwrap();
    let (_control, mut audio, mut store) = group_source(plan);
    let before = format!("{:?}", audio.live_minter);
    let credits = store.mixed_bend_budget_for_test();
    let key = crate::quantities::MidiNote::new(60).unwrap();
    for (target, expected) in [
        (
            b,
            crate::ingress::IngressRefused::Dropped {
                resource: crate::ingress::ExhaustedResource::Identity,
            },
        ),
        (
            foreign,
            crate::ingress::IngressRefused::ForeignSlot {
                slot: foreign.plan(),
                stream: audio.note.plan(),
            },
        ),
    ] {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert_eq!(
                    store.offer_mixed_note_on(
                        &mut audio.live_minter,
                        SampleTime::new(1),
                        target,
                        key,
                        Velocity::FULL,
                        Some(crate::quantities::Cents::new(1.0).unwrap())
                    ),
                    Err(expected)
                );
            }),
            0
        );
        assert_eq!(format!("{:?}", audio.live_minter), before);
        assert_eq!(store.holds_outstanding(), EventCount::NONE);
        assert!(store.is_empty());
        assert_eq!(store.mixed_bend_budget_for_test(), credits);
    }
    let note = store
        .offer_mixed_note_on(
            &mut audio.live_minter,
            SampleTime::ZERO,
            audio.note,
            key,
            Velocity::FULL,
            None,
        )
        .unwrap();
    store
        .offer_mixed_note_off(&mut audio.live_minter, SampleTime::new(1), note)
        .unwrap();
    assert_eq!(store.holds_outstanding(), EventCount::NONE);
    assert_eq!(store.counters().dropped_identity(), 1);
}

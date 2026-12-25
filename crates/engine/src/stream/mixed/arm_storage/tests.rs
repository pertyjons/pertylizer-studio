use super::*;
use crate::{
    compile::storage::faults,
    quantities::{ChannelLayout, MidiNote, Velocity},
    render::AudioBlockMut,
    schedule::{
        PlanEvent,
        exact::{
            AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
        },
    },
    stream::mixed::history_tests,
};
fn fixture(compiled_first: bool, exact: bool) -> (MixedJoinedPrepared, MixedStampedCandidate) {
    let mut owner = history_tests::bound_with_events(compiled_first, |slot| {
        vec![
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot,
                    key: MidiNote::new(60).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(256),
                CompiledPayload::NoteOff {
                    slot,
                    key: MidiNote::new(60).unwrap(),
                },
            ),
        ]
    });
    if exact {
        let plan = owner.owner.control.plan.as_ref().clone();
        let slot = owner.owner.audio.note;
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let note = issuer.issue().unwrap();
        let key = MidiNote::new(60).unwrap();
        let events = [
            ExactPlanEvent::new(
                PlanPosition::ZERO,
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    velocity: Velocity::FULL,
                    note,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(256),
                ExactCompiledPayload::NoteOff { slot, key, note },
            ),
        ];
        let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
        let binding = MixedTargetAdmission::admit_exact(plan, stream, slot).unwrap();
        owner = MixedJoinedStream::open(
            binding,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap()
        .prepare_initial()
        .unwrap();
    }
    let history = owner
        .prepare_history(SampleTime::new(64), PlanPosition::new(64))
        .unwrap();
    let candidate = owner
        .stamp_suffix(owner.prepare_suffix(history).unwrap())
        .unwrap();
    (owner, candidate)
}
fn candidate_snapshot(c: &MixedStampedCandidate) -> String {
    format!(
        "{c:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        c.suffix.history,
        c.suffix.history.book,
        c.suffix.history.open_at_destination,
        c.suffix.history.restoration,
        c.suffix.included,
        c.events,
        c.outstanding
    )
}
#[test]
fn complete_first_arm_quote_is_pure_covers_peak_and_full_shared_view_retention() {
    for compiled_first in [true, false] {
        for exact in [false, true] {
            let (owner, candidate) = fixture(compiled_first, exact);
            let profile = history_tests::mixed_profile();
            let before = STORAGE
                .add(
                    owner.retained_backing_bytes().unwrap(),
                    candidate.retained_backing_bytes().unwrap(),
                )
                .unwrap();
            let mut quote = None;
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| quote = Some(
                    MixedArmStorageQuote::for_prepared(&owner, &candidate, &profile).unwrap()
                )),
                0
            );
            let quote = quote.unwrap();
            let mut pair = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                pair = Some(owner.arm_one_shot(candidate, &profile).unwrap())
            });
            let (control, mut audio) = pair.unwrap();
            assert!(measured.bytes_max <= quote.construction_additional_backing_bound().get());
            assert_eq!(
                quote.construction_backing_bound().get(),
                before.get() + quote.construction_additional_backing_bound().get()
            );
            let actual = STORAGE
                .add(
                    control.initial_retained_backing_bytes().unwrap(),
                    audio.initial_retained_backing_bytes().unwrap(),
                )
                .unwrap();
            let extra = STORAGE
                .add(
                    scalar_shared_views().unwrap(),
                    embedded_ring_views(control.ingress_journal.capacity()).unwrap(),
                )
                .unwrap();
            assert_eq!(
                i128::from(actual.get()),
                i128::from(before.get())
                    + i128::from(measured.bytes_current)
                    + i128::from(extra.get())
            );
            assert!(actual <= quote.retained_backing_bound());
            assert_eq!(
                quote.retained_backing_bound().get(),
                before.get() + quote.retained_additional_backing_bound().get()
            );
            assert_eq!(std::sync::Arc::strong_count(&control.ingress_halt), 2);
            assert_eq!(
                std::sync::Arc::strong_count(&control.panic_current_service_at),
                2
            );
            let mut samples = [0.0; 64];
            audio
                .render_private(AudioBlockMut::new(&mut samples, 64, ChannelLayout::Mono).unwrap())
                .unwrap();
            assert!(audio.initial_retained_backing_bytes().is_err());
        }
    }
}
#[test]
fn each_local_allocation_failure_returns_full_original_inputs_and_only_refusal_box() {
    for exact in [false, true] {
        for after in 0..4 {
            let (owner, candidate) = fixture(true, exact);
            let before_owner = format!("{owner:?}");
            let before_candidate = candidate_snapshot(&candidate);
            let mut refused = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                refused = Some(
                    faults::after(PreparationStage::MixedArm, after, || {
                        owner.arm_one_shot(candidate, &history_tests::mixed_profile())
                    })
                    .err()
                    .unwrap(),
                )
            });
            let refused = refused.unwrap();
            assert!(matches!(
                refused.reason,
                MixedOneShotArmError::Preparation(PreparationStorageError::Allocation {
                    stage: PreparationStage::MixedArm,
                    ..
                })
            ));
            assert_eq!(format!("{:?}", refused.owner), before_owner);
            assert_eq!(candidate_snapshot(&refused.candidate), before_candidate);
            assert_eq!(
                measured.bytes_current,
                i64::try_from(size_of::<MixedOneShotArmRefusal>()).unwrap()
            );
            assert!(
                refused
                    .owner
                    .arm_one_shot(refused.candidate, &history_tests::mixed_profile())
                    .is_ok()
            );
        }
    }
}
#[test]
fn local_lists_keep_old_counts_and_contents_and_exact_checked_reservation_shape() {
    let profile = history_tests::mixed_profile();
    let q = profile
        .limits()
        .events()
        .queues()
        .performance_ingress_capacity()
        .as_usize()
        .unwrap();
    let quanta = profile
        .capabilities()
        .max_quanta_per_callback()
        .unwrap()
        .as_usize()
        .unwrap();
    let quote = LocalQuote::for_shape(
        &profile,
        PreparationEntries::new(7),
        PreparationEntries::new(32),
    )
    .unwrap();
    let mut result = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        result = Some(faults::after(PreparationStage::MixedArm, 4, || quote.prepare()).unwrap())
    });
    let result = result.unwrap();
    assert_eq!(measured.count_total, 4);
    assert_eq!(measured.bytes_max, quote.backing.get());
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        quote.backing.get()
    );
    assert_eq!(result.retained_backing_bytes().unwrap(), quote.backing);
    assert_eq!(result.stop, vec![None; 7]);
    assert_eq!(result.bends, vec![None; 32]);
    assert_eq!(result.journal.len(), 0);
    assert_eq!(
        result.journal.capacity(),
        VecDeque::<MixedIngressJournalEntry>::with_capacity(q + 1).capacity()
    );
    assert_eq!(result.inflight, vec![None; q * (quanta + 1)]);
}
#[test]
fn shared_ring_and_atomic_view_prices_match_physical_allocations_and_two_view_lifetimes() {
    for places in [1, 3, 65] {
        let expected = ring_view::<MixedIngressCommand>(places).unwrap();
        let mut halves = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            halves = Some(HeapRb::<MixedIngressCommand>::new(places).split())
        });
        assert_eq!(measured.bytes_max, expected.get());
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap(),
            expected.get()
        );
        let (producer, consumer) = halves.unwrap();
        assert_eq!(
            crate::tests::render_allocation::measure_allocations(|| drop(producer)).bytes_current,
            0
        );
        assert_eq!(
            crate::tests::render_allocation::measure_allocations(|| drop(consumer)).bytes_current,
            -i64::try_from(expected.get()).unwrap()
        );
    }
    let mut body = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        body = Some(Arc::new(AtomicU64::new(0)))
    });
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        shared_body::<AtomicU64>().unwrap().get()
    );
    let body = body.unwrap();
    let alias = Arc::clone(&body);
    assert_eq!(
        crate::tests::render_allocation::measure_allocations(|| drop(body)).bytes_current,
        0
    );
    assert_eq!(
        crate::tests::render_allocation::measure_allocations(|| drop(alias)).bytes_current,
        -i64::try_from(shared_body::<AtomicU64>().unwrap().get()).unwrap()
    );
}
#[test]
fn publication_one_quantum_shape_and_overflow_quotes_allocate_nothing() {
    let profile = history_tests::mixed_profile();
    let mut bound = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| bound =
            Some(PublicationArbiter::preparation_one_quantum_backing_bound(&profile).unwrap())),
        0
    );
    let mut arbiter = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        arbiter = Some(PublicationArbiter::prepare_one_quantum(&profile).unwrap())
    });
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        bound.unwrap().get()
    );
    assert_eq!(
        arbiter.unwrap().retained_backing_bytes().unwrap(),
        bound.unwrap()
    );
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(
                MixedArmStorageQuote::for_producers(
                    &profile,
                    HeldNoteCount::measured(1),
                    HeldNoteCount::measured(1),
                    EventCount::measured(1),
                    PreparationEntries::new(usize::MAX),
                    PreparationEntries::new(32)
                )
                .is_err()
            );
        }),
        0
    );
}

#[cfg(feature = "mixed-transfer-rehearsal")]
mod transfer;

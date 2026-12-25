//! Arming a one-shot at its boundary.
use super::*;

#[cfg(feature = "simulated-ingress")]
pub(in super::super) fn arm_performance(
    allocation: crate::ir::VoiceAllocation,
    stealing: crate::ir::StealingPolicy,
) -> (MixedOneShotControl, MixedOneShotAudio) {
    let plan = mixed_performance_plan(
        true,
        HeldNoteCount::measured(2),
        HeldNoteCount::measured(2),
        EventCount::measured(2),
        stealing,
        allocation,
    );
    let note = plan.resolve_note(ENVELOPE).unwrap();
    let events = [PlanEvent::new(
        PlanPosition::new(10),
        CompiledPayload::NoteOn {
            slot: note,
            key: key(72),
            velocity: Velocity::FULL,
        },
    )];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let binding = MixedTargetAdmission::admit(plan, stream, note).unwrap();
    let prepared = MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap();
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .unwrap();
    let suffix = prepared.prepare_suffix(history).unwrap();
    let candidate = prepared.stamp_suffix(suffix).unwrap();
    prepared.arm_one_shot(candidate, &mixed_profile()).unwrap()
}

#[test]
fn private_one_shot_arm_fixes_boundary_and_keeps_identity_custody_on_audio() {
    fn require_send<T: Send>() {}
    require_send::<MixedOneShotAudio>();

    for compiled_first in [true, false] {
        let prepared = bound_with_events(compiled_first, |note| {
            vec![PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            )]
        });
        let history = prepared
            .prepare_history(SampleTime::new(65), PlanPosition::new(10))
            .expect("bound history");
        let suffix = prepared.prepare_suffix(history).expect("bound suffix");
        let omitted = (
            suffix.omitted_release_count(),
            suffix.omitted_expression_count(),
        );
        let candidate = prepared.stamp_suffix(suffix).expect("private stamp");
        let restoration_count = candidate.restoration_count();
        let (control, audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("one arm");
        assert!(audio.audio.compiled_minter.untouched_for_test());
        assert!(
            audio
                .audio
                .compiled_tokens
                .iter()
                .all(|token| *token == super::super::MixedCompiledTokenState::Free)
        );
        assert_eq!(
            audio.audio.compiled_tokens.len(),
            control.control.compiled_span.indices().len()
        );
        assert_eq!(audio.audio.renderer.clock(), SampleTime::ZERO);
        assert_eq!(audio.events[0].envelope().time(), SampleTime::ZERO);
        assert_eq!(audio.next, 0);
        assert_eq!(audio.timing.effective(), SampleTime::new(128));
        assert_eq!(audio.timing.shift(), FrameCount::new(63));
        assert_eq!(
            audio.effective_anchor,
            StreamAnchor::new(SampleTime::new(128), PlanPosition::new(10))
        );
        assert!(!audio.late_at_arm);
        assert_eq!(audio.in_force, ActivationSequence::INITIAL);
        assert_eq!(audio.capsule.supersedes, audio.in_force);
        assert_eq!(audio.capsule.sequence, audio.in_force.next().unwrap());
        assert_eq!(audio.capsule.plan, control.control.plan.id());
        assert_eq!(audio.capsule.epoch, control.control.epoch());
        assert_eq!(audio.capsule.table, control.control.table_id());
        assert_eq!(
            audio.capsule.anchor,
            StreamAnchor::new(SampleTime::new(65), PlanPosition::new(10))
        );
        assert_eq!(
            audio.capsule.events.len(),
            audio.capsule.event_count.as_usize().unwrap()
        );
        assert_eq!(audio.capsule.restoration_count, restoration_count);
        assert_eq!(
            (
                audio.capsule.omitted_releases,
                audio.capsule.omitted_expressions
            ),
            omitted
        );
    }
}

#[test]
fn private_one_shot_arm_returns_foreign_candidate_without_changing_owner() {
    for compiled_first in [true, false] {
        let prepared = bound_with_events(compiled_first, |note| {
            vec![PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            )]
        });
        let foreign = bound(!compiled_first);
        let history = foreign
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .expect("foreign history");
        let suffix = foreign.prepare_suffix(history).expect("foreign suffix");
        let candidate = foreign.stamp_suffix(suffix).expect("foreign stamp");
        let epoch = prepared.epoch();
        let table = prepared.table_id();
        let count = prepared.event_count();
        let refused = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect_err("foreign epoch");
        assert_eq!(refused.reason, MixedOneShotArmError::ForeignCandidate);
        assert_eq!(refused.owner.epoch(), epoch);
        assert_eq!(refused.owner.table_id(), table);
        assert_eq!(refused.owner.event_count(), count);
        assert_eq!(refused.owner.owner.audio.renderer.clock(), SampleTime::ZERO);
        assert!(
            refused
                .owner
                .owner
                .audio
                .compiled_minter
                .untouched_for_test()
        );
        assert_eq!(
            refused.owner.owner.audio.renderer.anchor_for_test(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO)
        );
        assert_eq!(refused.candidate.anchor.time(), SampleTime::new(64));
        assert_eq!(
            refused.candidate.event_count().as_usize(),
            Some(refused.candidate.events.len())
        );
        assert_eq!(
            refused.candidate.outstanding_count().as_usize(),
            Some(refused.candidate.outstanding.len())
        );
        let returned = refused.owner;
        let history = returned
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .expect("retry history");
        let suffix = returned.prepare_suffix(history).expect("retry suffix");
        let candidate = returned.stamp_suffix(suffix).expect("retry stamp");
        let (_, audio) = returned
            .arm_one_shot(candidate, &mixed_profile())
            .expect("retry arm");
        assert!(audio.audio.compiled_minter.untouched_for_test());
        assert_eq!(audio.timing.effective(), SampleTime::new(64));
    }
}

#[test]
fn private_one_shot_arm_uses_on_grid_request_without_extra_quantum() {
    let prepared = bound(true);
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    let (_, audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("arm");
    assert_eq!(audio.timing.effective(), SampleTime::new(64));
    assert_eq!(audio.timing.shift(), FrameCount::ZERO);
    assert!(!audio.late_at_arm);
}

#[test]
fn private_one_shot_arm_uses_next_unrendered_quantum_after_request() {
    let mut prepared = bound_with_events(true, |note| {
        vec![PlanEvent::new(
            PlanPosition::new(128),
            CompiledPayload::NoteOn {
                slot: note,
                key: key(60),
                velocity: Velocity::FULL,
            },
        )]
    });
    let _ = render_quantum(&mut prepared.owner.audio.renderer, &[]);
    let _ = render_quantum(&mut prepared.owner.audio.renderer, &[]);
    assert_eq!(prepared.owner.audio.renderer.clock(), SampleTime::new(64));
    let history = prepared
        .prepare_history(SampleTime::new(32), PlanPosition::ZERO)
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    let (_, audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("arm");
    assert_eq!(audio.timing.effective(), SampleTime::new(64));
    assert_eq!(audio.timing.shift(), FrameCount::new(32));
    assert!(audio.late_at_arm);
    assert_eq!(audio.capsule.anchor.time(), SampleTime::new(32));
}

#[test]
fn private_one_shot_arm_timing_refusal_preserves_both_inputs() {
    let prepared = bound_with_events(false, |note| {
        vec![PlanEvent::new(
            PlanPosition::new(64),
            CompiledPayload::NoteOn {
                slot: note,
                key: key(60),
                velocity: Velocity::FULL,
            },
        )]
    });
    let boundary = u64::MAX - (u64::MAX % u64::from(crate::time::QUANTUM_FRAMES));
    let requested = SampleTime::new(boundary - 1);
    let history = prepared
        .prepare_history(requested, PlanPosition::ZERO)
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared
        .stamp_suffix(suffix)
        .expect("stamp at final sample");
    let epoch = prepared.epoch();
    let count = prepared.event_count();
    let refused = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect_err("shift overflows");
    assert!(matches!(
        refused.reason,
        MixedOneShotArmError::Timing(MixedEffectiveTimeError::EventTimeUnrepresentable { .. })
    ));
    assert_eq!(refused.owner.epoch(), epoch);
    assert_eq!(refused.owner.event_count(), count);
    assert_eq!(refused.owner.owner.audio.renderer.clock(), SampleTime::ZERO);
    assert!(
        refused
            .owner
            .owner
            .audio
            .compiled_minter
            .untouched_for_test()
    );
    assert_eq!(refused.candidate.anchor.time(), requested);
    assert_eq!(
        refused
            .candidate
            .events
            .last()
            .map(|event| event.envelope().time()),
        Some(SampleTime::new(u64::MAX))
    );
}

#[test]
fn private_one_shot_arm_refuses_short_ended_storage_and_can_retry() {
    for compiled_first in [true, false] {
        let mut prepared = bound_with_events(compiled_first, |note| {
            vec![PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            )]
        });
        let needed = prepared.owner.audio.compiled_ended.len();
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .expect("history");
        let suffix = prepared.prepare_suffix(history).expect("suffix");
        let candidate = prepared.stamp_suffix(suffix).expect("stamp");
        prepared.owner.audio.compiled_ended.clear();
        let refused = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect_err("short buffer");
        let MixedOneShotArmRefusal {
            reason,
            mut owner,
            candidate,
        } = *refused;
        assert_eq!(
            reason,
            MixedOneShotArmError::Storage(crate::render::MixedBoundaryStorageError::Ended {
                needed,
                available: 0,
            })
        );
        assert!(owner.owner.audio.compiled_minter.untouched_for_test());
        assert_eq!(owner.owner.audio.renderer.clock(), SampleTime::ZERO);
        assert_eq!(candidate.anchor.time(), SampleTime::new(64));
        owner.owner.audio.compiled_ended.resize(needed, None);
        let (_, audio) = owner
            .arm_one_shot(candidate, &mixed_profile())
            .expect("corrected storage");
        assert!(audio.audio.compiled_minter.untouched_for_test());
        assert_eq!(audio.timing.effective(), SampleTime::new(64));
    }
}

#[test]
fn private_one_shot_arm_refuses_registry_partition_mismatch_without_consuming_inputs() {
    for compiled_first in [true, false] {
        let mut prepared = bound_with_events(compiled_first, |note| {
            vec![PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            )]
        });
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .expect("history");
        let suffix = prepared.prepare_suffix(history).expect("suffix");
        let candidate = prepared.stamp_suffix(suffix).expect("stamp");
        prepared
            .owner
            .audio
            .renderer
            .shorten_mixed_registry_range_for_test();
        let refused = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect_err("registry mismatch");
        let MixedOneShotArmRefusal {
            reason,
            mut owner,
            candidate,
        } = *refused;
        assert_eq!(
            reason,
            MixedOneShotArmError::Storage(crate::render::MixedBoundaryStorageError::Partition)
        );
        assert!(owner.owner.audio.compiled_minter.untouched_for_test());
        assert_eq!(owner.owner.audio.renderer.clock(), SampleTime::ZERO);
        assert_eq!(candidate.anchor.time(), SampleTime::new(64));
        owner
            .owner
            .audio
            .renderer
            .restore_mixed_registry_range_for_test();
        let (_, audio) = owner
            .arm_one_shot(candidate, &mixed_profile())
            .expect("restored range");
        assert!(audio.audio.compiled_minter.untouched_for_test());
        assert_eq!(audio.timing.effective(), SampleTime::new(64));
    }
}

#[test]
fn private_one_shot_arm_refuses_wrong_profile_before_consuming_candidate() {
    for compiled_first in [true, false] {
        let (prepared, candidate) = one_shot_with_boundary_on(compiled_first);
        let wrong = HostProfile::harness(
            SampleRate::new(48_000.0).expect("rate"),
            FrameCount::new(256),
            ChannelLayout::Mono,
        )
        .expect("alternate profile");
        let refused = prepared
            .arm_one_shot(candidate, &wrong)
            .expect_err("foreign profile");
        assert_eq!(
            refused.reason,
            MixedOneShotArmError::Admission(MixedOneShotAdmissionError::ProfileMismatch)
        );
        assert_eq!(refused.owner.owner.audio.renderer.clock(), SampleTime::ZERO);
        let (control, audio) = refused
            .owner
            .arm_one_shot(refused.candidate, &mixed_profile())
            .expect("correct profile");
        assert_eq!(control.control.epoch, audio.audio.renderer.epoch());
        assert_eq!(
            audio.arbiter.max_events_per_quantum(),
            audio.audio.renderer.plan().max_events_per_quantum()
        );
    }
}

#[test]
fn private_one_shot_arm_refuses_restoration_plus_release_above_session_share() {
    for compiled_first in [true, false] {
        let (prepared, candidate) = one_shot_with_boundary_on(compiled_first);
        let restoration = candidate.restoration_count;
        assert!(restoration.get() > 0);
        let profile = profile_with_session_share(restoration);
        let refused = prepared
            .arm_one_shot(candidate, &profile)
            .expect_err("session boundary over share");
        assert_eq!(
            refused.reason,
            MixedOneShotArmError::Admission(MixedOneShotAdmissionError::SessionShare {
                needed: restoration
                    .checked_add(EventCount::measured(1))
                    .expect("one release"),
                available: restoration,
            })
        );
        assert_eq!(refused.owner.owner.audio.renderer.clock(), SampleTime::ZERO);
        let (control, audio) = refused
            .owner
            .arm_one_shot(refused.candidate, &mixed_profile())
            .expect("original share");
        assert_eq!(control.control.epoch, audio.audio.renderer.epoch());
    }
}

#[test]
fn private_one_shot_arm_checks_actual_split_and_shifted_compiled_density() {
    for compiled_first in [true, false] {
        let (prepared, mut candidate) =
            one_shot_with_boundary_on_at(compiled_first, SampleTime::new(32));
        assert_eq!(candidate.events[0].envelope().time(), SampleTime::new(32));
        assert_eq!(
            candidate
                .effective_timing(SampleTime::new(64))
                .expect("one delayed boundary")
                .shift(),
            FrameCount::new(32)
        );
        let first = candidate.events[0];
        let suffix = candidate.events[candidate.restoration_count.get() as usize];
        candidate.events[0] = suffix;
        let refused = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect_err("non-restoration in Session prefix");
        assert_eq!(
            refused.reason,
            MixedOneShotArmError::Admission(MixedOneShotAdmissionError::CandidateShape {
                event_index: 0,
            })
        );
        let mut candidate = refused.candidate;
        candidate.events[0] = first;
        let share = mixed_profile()
            .limits()
            .events()
            .shares()
            .compiled_event_share();
        let additions = share.get() as usize;
        candidate
            .events
            .extend(std::iter::repeat_n(suffix, additions));
        candidate.event_count =
            EventCount::measured(u32::try_from(candidate.events.len()).expect("test list count"));
        let refused = refused
            .owner
            .arm_one_shot(candidate, &mixed_profile())
            .expect_err("compiled boundary over share");
        assert_eq!(
            refused.reason,
            MixedOneShotArmError::Admission(MixedOneShotAdmissionError::CompiledShare {
                at: SampleTime::new(64),
                needed: share
                    .checked_add(EventCount::measured(1))
                    .expect("one extra"),
                available: share,
            })
        );
        assert_eq!(refused.owner.owner.audio.renderer.clock(), SampleTime::ZERO);
    }
}

#[test]
fn private_one_shot_arm_accepts_a_valid_suffix_at_exact_compiled_share() {
    let share = mixed_profile()
        .limits()
        .events()
        .shares()
        .compiled_event_share();
    assert_eq!(share.get() % 2, 0);
    for compiled_first in [true, false] {
        let (prepared, candidate) = one_shot_at_compiled_share(compiled_first);
        assert_eq!(
            candidate.events.len() - candidate.restoration_count.get() as usize,
            share.get() as usize
        );
        assert_eq!(
            candidate
                .effective_timing(SampleTime::new(64))
                .expect("shifted quantum")
                .shift(),
            FrameCount::new(32)
        );
        let (control, audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("exact admitted Compiled share");
        assert_eq!(control.control.epoch, audio.audio.renderer.epoch());
    }
}

#[test]
fn private_one_shot_arm_groups_suffix_density_after_effective_shift() {
    let share = mixed_profile()
        .limits()
        .events()
        .shares()
        .compiled_event_share();
    for compiled_first in [true, false] {
        let (prepared, mut candidate) = one_shot_at_compiled_share(compiled_first);
        let last = *candidate.events.last().expect("nonempty suffix");
        assert_eq!(last.envelope().time(), SampleTime::new(79));
        candidate.events.push(last);
        candidate.event_count =
            EventCount::measured(u32::try_from(candidate.events.len()).expect("test list count"));
        let suffix = &candidate.events[candidate.restoration_count.get() as usize..];
        let before = suffix
            .iter()
            .filter(|event| event.envelope().time().quantum_index() == 0)
            .count();
        let after = suffix.len() - before;
        assert_eq!(before + after, share.get() as usize + 1);
        assert!(before < share.get() as usize);
        assert!(after < share.get() as usize);
        let refused = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect_err("shifted boundary quantum exceeds Compiled share");
        assert_eq!(
            refused.reason,
            MixedOneShotArmError::Admission(MixedOneShotAdmissionError::CompiledShare {
                at: SampleTime::new(111),
                needed: share
                    .checked_add(EventCount::measured(1))
                    .expect("one extra"),
                available: share,
            })
        );
    }
}

#[test]
fn private_one_shot_arm_rejects_reordered_effective_suffix() {
    let (prepared, mut candidate) = one_shot_with_boundary_on(true);
    let index = candidate.restoration_count.get() as usize;
    let event = candidate.events[index];
    candidate.events[index] = MixedCompiledEvent::new(
        EventEnvelope::new(
            event.envelope().epoch(),
            SampleTime::new(128),
            event.envelope().source(),
        ),
        event.payload(),
    );
    candidate.events.push(event);
    candidate.event_count =
        EventCount::measured(u32::try_from(candidate.events.len()).expect("test list count"));
    let refused = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect_err("suffix time moved backwards");
    assert_eq!(
        refused.reason,
        MixedOneShotArmError::Admission(MixedOneShotAdmissionError::CandidateShape {
            event_index: index + 1,
        })
    );
}

#[test]
fn private_one_shot_arm_refuses_restoration_spending_compiled_credit() {
    let (prepared, mut candidate) = one_shot_with_boundary_on(false);
    let suffix = candidate.restoration_count.get() as usize;
    let original = candidate.events[suffix];
    candidate.events[suffix] = candidate.events[0];
    let refused = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect_err("scoped restoration in Compiled suffix");
    assert_eq!(
        refused.reason,
        MixedOneShotArmError::Admission(MixedOneShotAdmissionError::CandidateShape {
            event_index: suffix,
        })
    );
    let mut candidate = refused.candidate;
    candidate.events[suffix] = original;
    let (control, audio) = refused
        .owner
        .arm_one_shot(candidate, &mixed_profile())
        .expect("corrected payload split");
    assert_eq!(control.control.epoch, audio.audio.renderer.epoch());
}

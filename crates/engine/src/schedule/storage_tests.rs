use super::storage_fixture as fixture;
use super::*;
use crate::{
    identity::IdentityTable,
    ir::StealingPolicy,
    quantities::{Cents, ParameterValue, PreparedBytes},
    time::FrameCount,
};

fn policies() -> [StealingPolicy; 4] {
    [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::ZERO,
        },
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        StealingPolicy::SameNote {
            fade: FrameCount::new(8),
        },
    ]
}
fn has_post_release_expression(events: &[TimedEvent]) -> bool {
    let mut released = std::collections::BTreeMap::<(u16, u32), SampleTime>::new();
    for event in events {
        let time = event.envelope().time();
        match event.payload() {
            crate::render::EventPayload::Note {
                identity,
                edge: crate::render::NoteEdge::Off,
            } => {
                released.insert((identity.index(), identity.generation()), time);
            }
            crate::render::EventPayload::Bend { identity, .. }
            | crate::render::EventPayload::Expression { identity, .. }
                if released
                    .get(&(identity.index(), identity.generation()))
                    .is_some_and(|&off_at| time >= off_at) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}
fn same_result(
    new: Result<Stamped, SchedulePrepareError>,
    old: Result<Stamped, SchedulePrepareError>,
) -> bool {
    if let Ok(ref stamped) = new {
        assert!(
            !has_post_release_expression(&stamped.events),
            "fixed scheduler must never emit a post-release orphaned bend/expression"
        );
    }
    match (new, old) {
        (Ok(new), Ok(old)) => {
            if has_post_release_expression(&old.events) {
                // Intentional A1.3 fix: frozen `storage_original` addressed a released fade-tail
                // entry (emitting a post-release orphan), whereas fixed `find_at` fell back to
                // an earlier still-open occurrence on the same key or counted a steal.
                return false;
            }
            assert_eq!(new.events, old.events);
            assert_eq!(new.outstanding, old.outstanding);
            assert_eq!(
                (new.released_after_steal, new.expressions_after_steal),
                (old.released_after_steal, old.expressions_after_steal)
            );
            true
        }
        (Err(new), Err(old)) => {
            assert_eq!(new, old);
            true
        }
        (Err(SchedulePrepareError::UnmatchedExpression { .. }), Ok(old))
            if has_post_release_expression(&old.events) =>
        {
            // Intentional A1.3 fix: frozen `storage_original` admitted an expression on a
            // released fade-tail entry, stamping it after NoteOff as a runtime orphan.
            false
        }
        (new, old) => panic!(
            "scheduler changed acceptance unexpectedly: new_err={:?}, old_err={:?}",
            new.err(),
            old.err()
        ),
    }
}
#[derive(Clone, Copy)]
struct Addressed {
    time: SampleTime,
    payload: StampPayload,
}
impl StampSource for Addressed {
    fn stamp_time(self) -> SampleTime {
        self.time
    }
    fn stamp_payload(self) -> StampPayload {
        self.payload
    }
}
fn compare(plan: &CompiledPlan, events: &[CompiledEvent]) {
    let source = IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
    let mut new = source.working_copy().unwrap();
    let mut old = source.working_copy().unwrap();
    if same_result(
        stamp_all(&mut new, plan, StreamEpoch::from_raw(0), events),
        storage_original::stamp_all(&mut old, plan, StreamEpoch::from_raw(0), events),
    ) {
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
    }
    let mut issuer = exact::ExactNoteIssuer::new().unwrap();
    let unknown = issuer.issue().unwrap();
    let mut active = std::collections::BTreeMap::<
        crate::quantities::MidiNote,
        Vec<exact::ExactNoteReference>,
    >::new();
    let addressed: Vec<_> = events
        .iter()
        .copied()
        .map(|event| {
            let reference = match event.payload() {
                CompiledPayload::NoteOn { key, .. } => {
                    let reference = issuer.issue().unwrap();
                    active.entry(key).or_default().push(reference);
                    Some(reference)
                }
                CompiledPayload::NoteOff { key, .. } => {
                    Some(active.get_mut(&key).and_then(Vec::pop).unwrap_or(unknown))
                }
                CompiledPayload::Bend { key, .. } | CompiledPayload::Expression { key, .. } => {
                    Some(
                        active
                            .get(&key)
                            .and_then(|notes| notes.last())
                            .copied()
                            .unwrap_or(unknown),
                    )
                }
                _ => None,
            };
            let mut payload = event.stamp_payload();
            match &mut payload {
                StampPayload::NoteOn { note, .. }
                | StampPayload::NoteOff { note }
                | StampPayload::Bend { note, .. }
                | StampPayload::Expression { note, .. } => note.reference = reference,
                _ => {}
            }
            Addressed {
                time: event.time(),
                payload,
            }
        })
        .collect();
    let mut new = source.working_copy().unwrap();
    let mut old = source.working_copy().unwrap();
    if same_result(
        commit(&mut new, plan, StreamEpoch::from_raw(0), &addressed),
        storage_original::commit(&mut old, plan, StreamEpoch::from_raw(0), &addressed),
    ) {
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
    }
}
#[test]
fn complete_keyed_and_exact_commit_results_errors_and_minter_states_match_parent() {
    let mut state = 0x9761_4352_u32;
    for policy in policies() {
        for capacity in [1, 2, 4] {
            let plan = fixture::plan(policy, capacity);
            compare(&plan, &[]);
            let a = fixture::event(&plan, 0, true, 60);
            let slot = match a.payload() {
                CompiledPayload::NoteOn { slot, .. } => slot,
                _ => unreachable!(),
            };
            for case in 0..100 {
                let mut events = Vec::new();
                let mut now = 0u64;
                for _ in 0..case % 40 {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    now += u64::from(state % 13);
                    let key = crate::quantities::MidiNote::new(
                        60 + u8::try_from((state >> 8) % 4).unwrap(),
                    )
                    .unwrap();
                    let payload = match (state >> 16) % 4 {
                        0 => CompiledPayload::NoteOn {
                            slot,
                            key,
                            velocity: crate::quantities::Velocity::FULL,
                        },
                        1 => CompiledPayload::NoteOff { slot, key },
                        2 => CompiledPayload::Bend {
                            slot,
                            key,
                            cents: Cents::new(3.0).unwrap(),
                        },
                        _ => CompiledPayload::SetParameter {
                            slot: crate::plan::ParameterSlot::new(plan.id(), 0),
                            value: ParameterValue::ZERO,
                        },
                    };
                    events.push(CompiledEvent::new(SampleTime::new(now), payload));
                }
                compare(&plan, &events);
                let mut paired = Vec::new();
                for index in 0..case % 20 {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let at = u64::try_from(index * 10).unwrap();
                    let key = 60 + u8::try_from((state >> 8) % 3).unwrap();
                    paired.push(fixture::event(&plan, at, true, key));
                    paired.push(CompiledEvent::new(
                        SampleTime::new(at + 1),
                        CompiledPayload::Bend {
                            slot,
                            key: crate::quantities::MidiNote::new(key).unwrap(),
                            cents: Cents::new(1.0).unwrap(),
                        },
                    ));
                    paired.push(fixture::event(
                        &plan,
                        at + 30 + u64::from(state % 60),
                        false,
                        key,
                    ));
                }
                paired.sort_by_key(|event| event.time());
                compare(&plan, &paired);
            }
            for key in [60, 61] {
                let events = [
                    a,
                    fixture::event(&plan, 4, true, key),
                    CompiledEvent::new(
                        SampleTime::new(6),
                        CompiledPayload::Bend {
                            slot,
                            key: crate::quantities::MidiNote::new(60).unwrap(),
                            cents: Cents::new(1.0).unwrap(),
                        },
                    ),
                    fixture::event(&plan, 12, false, 60),
                    fixture::event(&plan, 20, false, key),
                ];
                compare(&plan, &events);
            }
            compare(
                &plan,
                &[
                    fixture::event(&plan, u64::MAX - 4, true, 60),
                    fixture::event(&plan, u64::MAX - 3, true, 61),
                ],
            );
            let mut dense = vec![fixture::event(&plan, 0, true, 60)];
            for i in 1..100 {
                dense.push(fixture::event(
                    &plan,
                    0,
                    true,
                    60 + u8::try_from(i % 2).unwrap(),
                ));
            }
            compare(&plan, &dense);
        }
    }
}
#[test]
fn legacy_growing_book_keeps_original_pairing_and_mutation_behavior() {
    let mut state = 0x1357_2468_u32;
    for policy in policies() {
        let plan = fixture::plan(policy, 2);
        let CompiledPayload::NoteOn { slot, .. } = fixture::event(&plan, 0, true, 60).payload()
        else {
            unreachable!()
        };
        let mut new = OpenNotes::new(2, policy);
        let mut old = storage_original::OriginalOpenNotes::new(2, policy);
        for index in 0..3000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let now = u64::try_from(index / 3).unwrap();
            let address = NoteAddress::keyed(
                slot,
                crate::quantities::MidiNote::new(60 + u8::try_from((state >> 8) % 4).unwrap())
                    .unwrap(),
            );
            match state % 8 {
                0 => assert_eq!(
                    new.open_at(now, address, index),
                    old.open_at(now, address, index)
                ),
                1 => assert_eq!(new.close_at(now, address), old.close_at(now, address)),
                2 => {
                    // `OpenNotes::find_at` intentionally excludes released fade-tail entries
                    // (`open.ends.is_some()`), matching `schedule/exact.rs` and `SOUND-INV-021`,
                    // whereas frozen `storage_original` returned them.
                    let _ = old.find_at(now, address);
                    let expected = old
                        .entries
                        .iter()
                        .rev()
                        .find(|open| open.is_addressed_by(address) && open.ends.is_none())
                        .copied();
                    assert_eq!(new.find_at(now, address), expected);
                }
                3 => assert_eq!(new.taken_at(address), old.taken_at(address)),
                4 => {
                    new.record_at(now, address, index);
                    old.record_at(now, address, index);
                }
                5 => {
                    new.delay_newest(FrameCount::new(3));
                    old.delay_newest(FrameCount::new(3));
                }
                6 => {
                    new.retag_newest(index);
                    old.retag_newest(index);
                }
                _ => assert_eq!(new.entries(), old.entries()),
            }
            assert_eq!(new.entries, old.entries);
            assert_eq!(new.stolen, old.stolen);
        }
    }
}
#[test]
fn every_reservation_refusal_cleans_up_before_minting_and_quotes_allocate_nothing() {
    for policy in policies() {
        let plan = fixture::plan(policy, 1);
        let events = [
            fixture::event(&plan, 0, true, 60),
            fixture::event(&plan, 20, false, 60),
        ];
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                quote = Some(
                    ScheduleStorageQuote::for_plan(&plan, ScheduleEventCount::new(events.len()))
                        .unwrap(),
                );
            }),
            0
        );
        let quote = quote.unwrap();
        assert!(quote.commit_backing_bound() <= quote.construction_backing_bound());
        let source = IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
        let allocations = if policy == StealingPolicy::None { 5 } else { 9 };
        for after in 0..allocations {
            let mut minter = source.working_copy().unwrap();
            let before = format!("{minter:?}");
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    assert!(matches!(
                        storage::faults::after(after, || stamp_all(
                            &mut minter,
                            &plan,
                            StreamEpoch::from_raw(0),
                            &events
                        )),
                        Err(SchedulePrepareError::Storage(
                            ScheduleStorageError::Allocation(_)
                        ))
                    ));
                }),
                u64::try_from(after * 2).unwrap()
            );
            assert_eq!(format!("{minter:?}"), before);
        }
        for after in 0..if policy == StealingPolicy::None { 4 } else { 7 } {
            let mut minter = source.working_copy().unwrap();
            let before = format!("{minter:?}");
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    assert!(matches!(
                        storage::faults::after(after, || commit(
                            &mut minter,
                            &plan,
                            StreamEpoch::from_raw(0),
                            &events
                        )),
                        Err(SchedulePrepareError::Storage(
                            ScheduleStorageError::Allocation(_)
                        ))
                    ));
                }),
                u64::try_from(after * 2).unwrap()
            );
            assert_eq!(format!("{minter:?}"), before);
        }
        let mut minter = source.working_copy().unwrap();
        let stamped = stamp_all(&mut minter, &plan, StreamEpoch::from_raw(0), &events).unwrap();
        let retained = storage::add(
            storage::bytes::<TimedEvent>(stamped.events.capacity()).unwrap(),
            storage::bytes::<crate::identity::NoteIdentity>(stamped.outstanding.capacity())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(retained, quote.retained_backing_bound());
    }
}
#[test]
fn stable_merge_matches_parent_sort_for_equal_times_and_adversarial_lengths_without_allocating() {
    let mut state = 0x79ab_1357_u32;
    for len in (0..130).chain([255, 256, 257, 1023, 1024, 1025]) {
        let mut values = Vec::new();
        for index in 0..len {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            values.push(TimedEvent::new(
                EventEnvelope::new(
                    StreamEpoch::from_raw(0),
                    SampleTime::new(u64::from(state % 17)),
                    TimeSource::Compiled,
                ),
                EventPayload::SetParameter {
                    slot: crate::plan::ParameterSlot::new(PlanId::FILL, index),
                    value: ParameterValue::ZERO,
                },
            ));
        }
        let mut expected = values.clone();
        expected.sort_by_key(|v| v.envelope().time());
        let mut scratch = storage::reserve(len, "test sort").unwrap();
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| storage::stable_sort(
                &mut values,
                &mut scratch
            )
            .unwrap()),
            0
        );
        assert_eq!(values, expected);
    }
}
#[test]
fn actual_array_layout_allocator_grant_fill_and_sort_guards_refuse_faults() {
    storage::test_reservations();
    assert_eq!(
        storage::bytes::<TimedEvent>(usize::MAX),
        Err(ScheduleStorageError::Layout)
    );
    assert_eq!(
        storage::add(
            PreparedBytes::measured(u64::MAX),
            PreparedBytes::measured(1)
        ),
        Err(ScheduleStorageError::Layout)
    );
    let mut v = storage::reserve(1, "test").unwrap();
    storage::push(&mut v, 1u64, "test").unwrap();
    assert_eq!(
        storage::push(&mut v, 2, "full"),
        Err(ScheduleStorageError::Capacity("full"))
    );
    assert_eq!(v, [1]);
    let event = TimedEvent::new(
        EventEnvelope::new(
            StreamEpoch::from_raw(0),
            SampleTime::ZERO,
            TimeSource::Compiled,
        ),
        EventPayload::SetParameter {
            slot: crate::plan::ParameterSlot::new(PlanId::FILL, 0),
            value: ParameterValue::ZERO,
        },
    );
    let mut values = vec![event, event];
    let original = values.clone();
    let mut scratch = storage::reserve(1, "test").unwrap();
    assert_eq!(
        storage::stable_sort(&mut values, &mut scratch),
        Err(ScheduleStorageError::Capacity("stable sort scratch"))
    );
    assert_eq!(values, original);
    scratch.push(event);
    assert_eq!(
        storage::stable_sort(&mut values, &mut scratch),
        Err(ScheduleStorageError::Capacity("stable sort scratch"))
    );
    assert_eq!(values, original);
}

#[test]
fn borrowed_linear_scan_is_allocation_free_and_matches_frozen_linear_and_loop_verdicts() {
    let mut state = 0x957a_1382_6420_abcd_u64;
    for case in 0..2000 {
        let mut positions = Vec::new();
        let mut now = if case % 3 == 0 { u64::MAX - 4096 } else { 0 };
        for _ in 0..case % 64 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            now = now.saturating_add((state >> 32) % 97);
            positions.push(PlanPosition::new(now));
        }
        if case % 5 == 0 {
            positions.reverse();
        }
        for share in [0, 1, 2, 8, 64, u32::MAX] {
            let share = EventCount::measured(share);
            let mut new = None;
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    new = Some(crate::admit::admit_linear(&positions, share));
                }),
                0
            );
            assert_eq!(
                new.unwrap(),
                storage_original::admit_linear(&positions, share)
            );
        }
    }
    for length in [1, 8, 63, 64, 65, 128, 1000, u64::MAX] {
        for count in 0..32 {
            let positions: Vec<_> = (0..count)
                .map(|n| PlanPosition::new(u64::try_from(n * 3).unwrap()))
                .collect();
            for share in [0, 1, 8, 32, u32::MAX] {
                let share = EventCount::measured(share);
                assert_eq!(
                    crate::admit::admit_loop(
                        &positions,
                        PlanPosition::ZERO,
                        PlanPosition::new(length),
                        share
                    ),
                    storage_original::admit_loop(
                        &positions,
                        PlanPosition::ZERO,
                        PlanPosition::new(length),
                        share
                    )
                );
            }
        }
    }
    for positions in [
        vec![],
        vec![PlanPosition::ZERO; 100],
        vec![PlanPosition::new(63), PlanPosition::new(64)],
        vec![PlanPosition::new(u64::MAX - 1), PlanPosition::new(u64::MAX)],
    ] {
        for share in [0, 1, 64] {
            let share = EventCount::measured(share);
            assert_eq!(
                crate::admit::admit_linear(&positions, share),
                storage_original::admit_linear(&positions, share)
            );
        }
    }
}

#[test]
fn non_grouped_pass_one_applies_steal_fade_matching_pass_two() {
    // Regression for A1.2: pass 1 previously passed `None` for non-grouped plans, omitting
    // `delay_newest(fade)` so a stolen-in note appeared immediately eligible in pass 1 while
    // remaining ineligible until `t + fade` in pass 2. On this sequence, `t=5 on 66` steals
    // key 65 in fixed pass 1 and pass 2 (because key 64 starts at t=10), whereas the old
    // `plan = None` pass-1 walk steals key 64.
    let plan = fixture::plan(
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        2,
    );
    let key = |raw| crate::quantities::MidiNote::new(raw).unwrap();
    let events = [
        fixture::event(&plan, 0, true, 60),
        fixture::event(&plan, 1, true, 62),
        // Steals 60; starts at 2 + 8 = 10 (ineligible until t=10).
        fixture::event(&plan, 2, true, 64),
        // Releases 62, freeing index 1.
        fixture::event(&plan, 3, false, 62),
        // Takes freed index 1 with delay = 0 (starts at 4, immediately eligible).
        fixture::event(&plan, 4, true, 65),
        // Both slots full: 64 is older than 65, but 64 has not started yet (starts=10).
        // Pass 2 (and fixed pass 1) must steal 65, while old pass 1 (`plan = None`) stole 64.
        fixture::event(&plan, 5, true, 66),
        fixture::event(&plan, 14, false, 64),
        fixture::event(&plan, 15, false, 65),
        fixture::event(&plan, 16, false, 66),
    ];

    // Exercise the actual production pass-one validation walk used by `stamp_all`: after
    // `events[..6]`, pass one must have kept key 64 open (ineligible at t=5 because its fade
    // start is t=10) and stolen key 65, matching pass two. Reverting `Some(plan)` back to
    // `plan.has_voice_group_policy().then_some(plan)` fails these assertions directly.
    let pass_one = validate_keyed_pass_one(&plan, &events[..6]).expect("production pass one");
    let open_keys: Vec<_> = pass_one
        .entries()
        .into_iter()
        .map(|entry| entry.key)
        .collect();
    assert_eq!(
        open_keys,
        vec![key(64), key(66)],
        "production pass one must keep unstarted key 64 open and steal key 65"
    );
    let slot = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    assert!(
        pass_one.taken(slot, key(65)),
        "production pass one must record key 65 as stolen"
    );
    assert!(
        !pass_one.taken(slot, key(64)),
        "production pass one must not steal unstarted key 64"
    );

    // End-to-end check: pass 2 in `stamp_all` steals key 65 (not key 64) at t=5, matching
    // fixed pass 1.
    let mut table = IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
    let stamped = stamp_all(&mut table, &plan, StreamEpoch::from_raw(0), &events)
        .expect("pass 1 and pass 2 agree on steal victims under fade > 0");
    let id_of = |target_key: u8| {
        stamped
            .events
            .iter()
            .find_map(|event| match event.payload() {
                crate::render::EventPayload::Note {
                    identity,
                    edge: crate::render::NoteEdge::On { key: k, .. },
                } if k == key(target_key) => Some(identity),
                _ => None,
            })
            .expect("note identity")
    };
    let fade_at_t5 = stamped
        .events
        .iter()
        .find_map(|event| match event.payload() {
            crate::render::EventPayload::Fade { identity, .. }
                if event.envelope().time() == SampleTime::new(5) =>
            {
                Some(identity)
            }
            _ => None,
        })
        .expect("fade at t=5");
    assert_eq!(fade_at_t5, id_of(65));
    assert_ne!(fade_at_t5, id_of(64));
    assert!(!has_post_release_expression(&stamped.events));
    assert!(stamped.outstanding.is_empty());
}

#[test]
fn keyed_expression_after_displaced_release_rejects_unmatched_and_preserves_older_open_key() {
    // Regression for A1.3 (and Codex P2 #4): a released fade-tail entry reserves its voice
    // until `ends`, but must not accept keyed bends/expressions after `NoteOff`.
    let policy = StealingPolicy::Oldest {
        fade: FrameCount::new(8),
    };

    // Case 1: Single key released into its fade tail -> subsequent bend is rejected, never orphaned.
    let plan1 = fixture::plan(policy, 1);
    let CompiledPayload::NoteOn { slot: slot1, .. } = fixture::event(&plan1, 0, true, 60).payload()
    else {
        unreachable!()
    };
    let unmatched = [
        fixture::event(&plan1, 0, true, 60),
        fixture::event(&plan1, 1, true, 61), // steals 60, starts at 9
        fixture::event(&plan1, 10, false, 61), // displaced release at 18
        CompiledEvent::new(
            SampleTime::new(12),
            CompiledPayload::Bend {
                slot: slot1,
                key: crate::quantities::MidiNote::new(61).unwrap(),
                cents: Cents::new(50.0).unwrap(),
            },
        ),
    ];
    let mut table1 = IdentityTable::from_admitted_ranges(plan1.note_producer_ranges()).unwrap();
    assert_eq!(
        stamp_all(&mut table1, &plan1, StreamEpoch::from_raw(0), &unmatched).err(),
        Some(SchedulePrepareError::UnmatchedExpression { event_index: 3 })
    );

    // Case 2: Two overlapping occurrences of key 60 where the newer stolen-in occurrence is
    // released into its fade tail -> a keyed bend still addresses the older open occurrence.
    let plan2 = fixture::plan(policy, 2);
    let CompiledPayload::NoteOn { slot: slot2, .. } = fixture::event(&plan2, 0, true, 60).payload()
    else {
        unreachable!()
    };
    let overlapping = [
        fixture::event(&plan2, 0, true, 62),   // oldest victim
        fixture::event(&plan2, 1, true, 60),   // older key 60 (delay = 0)
        fixture::event(&plan2, 2, true, 60),   // steals 62; newer key 60 (delay = 8, starts at 10)
        fixture::event(&plan2, 11, false, 60), // closes newer key 60 (displaced release at 19)
        CompiledEvent::new(
            SampleTime::new(13),
            CompiledPayload::Bend {
                slot: slot2,
                key: crate::quantities::MidiNote::new(60).unwrap(),
                cents: Cents::new(50.0).unwrap(),
            },
        ),
        fixture::event(&plan2, 25, false, 60), // closes older key 60
    ];
    let mut table2 = IdentityTable::from_admitted_ranges(plan2.note_producer_ranges()).unwrap();
    let stamped = stamp_all(&mut table2, &plan2, StreamEpoch::from_raw(0), &overlapping)
        .expect("bend after releasing newer overlapping key must reach older open occurrence");
    assert!(!has_post_release_expression(&stamped.events));
    let bend = stamped
        .events
        .iter()
        .find(|e| matches!(e.payload(), crate::render::EventPayload::Bend { .. }))
        .expect("bend stamped for older open occurrence");
    assert_eq!(
        bend.envelope().time(),
        SampleTime::new(13),
        "bend targets the undisplaced older key 60"
    );

    // Case 3: Stolen note's bend continues to count `expressions_after_steal`.
    let stolen = [
        fixture::event(&plan1, 0, true, 60),
        fixture::event(&plan1, 1, true, 61), // steals 60
        CompiledEvent::new(
            SampleTime::new(2),
            CompiledPayload::Bend {
                slot: slot1,
                key: crate::quantities::MidiNote::new(60).unwrap(),
                cents: Cents::new(10.0).unwrap(),
            },
        ),
        fixture::event(&plan1, 10, false, 60),
        fixture::event(&plan1, 12, false, 61),
    ];
    let mut table3 = IdentityTable::from_admitted_ranges(plan1.note_producer_ranges()).unwrap();
    let stamped = stamp_all(&mut table3, &plan1, StreamEpoch::from_raw(0), &stolen)
        .expect("stolen note bend is counted rather than rejected");
    assert_eq!(stamped.expressions_after_steal, 1);
}

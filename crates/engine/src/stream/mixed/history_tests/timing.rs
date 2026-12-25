//! Stamps, effective timing and token bounds.
use super::*;

#[test]
fn compiled_steal_stamps_the_replacement_inside_its_own_range_in_either_order() {
    for compiled_first in [true, false] {
        let plan = mixed_plan_with_policy(
            compiled_first,
            HeldNoteCount::measured(1),
            HeldNoteCount::measured(2),
            EventCount::measured(2),
            crate::ir::StealingPolicy::Oldest {
                fade: FrameCount::new(8),
            },
        );
        let slot = plan.resolve_note(ENVELOPE).expect("note slot");
        let on = |at, note| {
            PlanEvent::new(
                PlanPosition::new(at),
                CompiledPayload::NoteOn {
                    slot,
                    key: key(note),
                    velocity: Velocity::FULL,
                },
            )
        };
        let off = |at, note| {
            PlanEvent::new(
                PlanPosition::new(at),
                CompiledPayload::NoteOff {
                    slot,
                    key: key(note),
                },
            )
        };
        let events = [on(0, 60), on(16, 61), off(32, 60), off(48, 61)];
        let stream = AdmittedCompiledStream::admit(&plan, &events).expect("compiled stream");
        let binding = MixedTargetAdmission::admit(plan, stream, slot).expect("mixed plan");
        let prepared = MixedJoinedStream::open(
            binding,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .expect("joined owner")
        .prepare_initial()
        .expect("prepared steal");
        let token = MixedNoteToken(0);
        let stamps: Vec<_> = prepared
            .events
            .iter()
            .map(|event| event.envelope.time().as_u64())
            .collect();
        assert_eq!(stamps, [0, 16, 24, 24, 56]);
        let edges: Vec<_> = prepared.events.iter().map(|event| event.payload).collect();
        assert_eq!(
            edges,
            [
                MixedCompiledPayload::On {
                    token,
                    slot,
                    key: key(60),
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE
                },
                MixedCompiledPayload::Fade(token, FrameCount::new(8)),
                MixedCompiledPayload::ResetLane {
                    token,
                    slot,
                    key: key(61)
                },
                MixedCompiledPayload::ReservedOn {
                    token,
                    slot,
                    key: key(61),
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE
                },
                MixedCompiledPayload::Off(token)
            ]
        );
        assert!(prepared.outstanding.is_empty());
    }
}

#[test]
fn private_stamp_pairs_tokens_without_minting_and_orders_restoration_before_destination_on() {
    for compiled_first in [true, false] {
        let prepared = bound_with_events(compiled_first, |note| {
            vec![
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::NoteOn {
                        slot: note,
                        key: key(60),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(10),
                    CompiledPayload::NoteOn {
                        slot: note,
                        key: key(72),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(20),
                    CompiledPayload::NoteOff {
                        slot: note,
                        key: key(60),
                    },
                ),
            ]
        });
        assert_eq!(prepared.outstanding, vec![MixedNoteToken(1)]);
        assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .expect("prefix");
        let suffix = prepared.prepare_suffix(history).expect("suffix selection");
        assert_eq!(suffix.included, vec![1]);
        let stamped = prepared.stamp_suffix(suffix).expect("private stamp");
        let restoration_count = prepared.owner.control.partition.restoration_groups().len();
        assert_eq!(
            stamped.anchor(),
            StreamAnchor::new(SampleTime::new(64), PlanPosition::new(10))
        );
        assert_eq!(stamped.supersedes(), ActivationSequence::INITIAL);
        assert_eq!(
            stamped.restoration_count().as_usize(),
            Some(restoration_count)
        );
        assert!(stamped.suffix.history.restoration.is_empty());
        assert_eq!(stamped.suffix.history.restoration_count(), EventCount::NONE);
        assert_eq!(
            stamped.event_count().as_usize(),
            Some(restoration_count + 1)
        );
        assert_eq!(stamped.outstanding_count().get(), 1);
        // The suffix pairs from an empty scratch occupancy: token zero, although the
        // initial list still holds token one at the boundary.
        assert_eq!(stamped.outstanding, vec![MixedNoteToken(0)]);
        assert!(
            prepared.owner.audio.compiled_minter.untouched_for_test(),
            "pairing a candidate mints nothing in the audio-owned compiled range"
        );
        for event in &stamped.events[..restoration_count] {
            assert!(matches!(event.payload(), MixedCompiledPayload::Restore(_)));
            assert_eq!(event.envelope().time(), SampleTime::new(64));
        }
        let last = stamped.events[restoration_count];
        assert!(matches!(
            last.payload(),
            MixedCompiledPayload::On {
                token: MixedNoteToken(0),
                key: on_key,
                ..
            } if on_key == key(72)
        ));
        assert_eq!(last.envelope().time(), SampleTime::new(64));
        let timing = stamped
            .effective_timing(SampleTime::new(128))
            .expect("next boundary fits the complete private list");
        assert_eq!(timing.effective(), SampleTime::new(128));
        assert_eq!(timing.shift(), FrameCount::new(64));
        assert!(stamped.events.iter().all(|event| {
            event.envelope().time().checked_add(timing.shift()) == Ok(SampleTime::new(128))
        }));
        assert_eq!(stamped.events[0].envelope().time(), SampleTime::new(64));
        assert_eq!(
            stamped
                .effective_timing(SampleTime::new(0))
                .expect_err("earlier boundary"),
            MixedEffectiveTimeError::BeforeRequested {
                requested: SampleTime::new(64),
                effective: SampleTime::ZERO,
            }
        );
        assert_eq!(
            stamped
                .effective_timing(SampleTime::new(65))
                .expect_err("incomplete quantum"),
            MixedEffectiveTimeError::NotQuantumBoundary {
                effective: SampleTime::new(65),
            }
        );
        let last_boundary = u64::MAX - (u64::MAX % u64::from(crate::time::QUANTUM_FRAMES));
        assert_eq!(
            stamped.effective_timing(SampleTime::new(last_boundary)),
            Err(MixedEffectiveTimeError::DisplacementUnrepresentable {
                requested: SampleTime::new(64),
                effective: SampleTime::new(last_boundary),
            })
        );
        assert!(stamped.outstanding.iter().all(|token| {
            token.as_usize() < prepared.owner.control.compiled_span.indices().len()
        }));
    }
}

#[test]
fn private_effective_timing_refuses_suffix_overflow_after_restoration_fits() {
    let prepared = bound_with_events(true, |note| {
        vec![
            PlanEvent::new(
                PlanPosition::new(10),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(200),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ),
        ]
    });
    let last_boundary = u64::MAX - (u64::MAX % u64::from(crate::time::QUANTUM_FRAMES));
    let requested = SampleTime::new(last_boundary - 128);
    let history = prepared
        .prepare_history(requested, PlanPosition::new(10))
        .expect("prefix");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let stamped = prepared.stamp_suffix(suffix).expect("private stamp");
    let shift = FrameCount::new(128);
    let restoration_count = stamped
        .restoration_count()
        .as_usize()
        .expect("represented restoration count");
    assert!(restoration_count > 0);
    for event in &stamped.events[..restoration_count] {
        assert!(matches!(event.payload(), MixedCompiledPayload::Restore(_)));
        assert_eq!(
            event.envelope().time().checked_add(shift),
            Ok(SampleTime::new(last_boundary))
        );
    }
    assert!(
        stamped
            .events
            .windows(2)
            .all(|pair| { pair[0].envelope().time() <= pair[1].envelope().time() })
    );
    let overflowing_index = stamped.events.len() - 1;
    assert!(overflowing_index > restoration_count);
    assert_eq!(
        stamped.effective_timing(SampleTime::new(last_boundary)),
        Err(MixedEffectiveTimeError::EventTimeUnrepresentable {
            event_index: overflowing_index,
            time: stamped.events[overflowing_index].envelope().time(),
            shift,
        })
    );
    assert_eq!(stamped.anchor().time(), requested);
}

#[test]
fn private_event_order_check_refuses_a_reversed_combined_list() {
    let prepared = bound(true);
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("prefix");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let stamped = prepared.stamp_suffix(suffix).expect("ordered stamp");
    let mut events = stamped.events.clone();
    let last = events.len() - 1;
    events.swap(0, last);
    assert_eq!(
        check_mixed_event_order(&events),
        Err(MixedStampPrepareError::EventOrder { event_index: 1 })
    );
}

#[test]
fn private_effective_timing_accepts_latest_event_at_timeline_end() {
    let prepared = bound_with_events(false, |note| {
        vec![
            PlanEvent::new(
                PlanPosition::new(10),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(73),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ),
        ]
    });
    let last_boundary = u64::MAX - (u64::MAX % u64::from(crate::time::QUANTUM_FRAMES));
    let requested = SampleTime::new(last_boundary - 128);
    let history = prepared
        .prepare_history(requested, PlanPosition::new(10))
        .expect("prefix");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let stamped = prepared.stamp_suffix(suffix).expect("private stamp");
    let timing = stamped
        .effective_timing(SampleTime::new(last_boundary))
        .expect("latest event reaches the final frame exactly");
    assert_eq!(timing.shift(), FrameCount::new(128));
    let shifted = stamped
        .effective_events(timing.effective())
        .expect("checked view");
    assert_eq!(
        shifted
            .get(shifted.len() - 1)
            .expect("last read")
            .expect("last event")
            .envelope()
            .time(),
        SampleTime::new(u64::MAX)
    );
}

#[test]
fn private_effective_list_releases_old_compiled_notes_before_a_destination_on() {
    for compiled_first in [true, false] {
        let mut prepared = bound_with_events(compiled_first, |note| {
            vec![
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::NoteOn {
                        slot: note,
                        key: key(60),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(256),
                    CompiledPayload::NoteOn {
                        slot: note,
                        key: key(72),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(384),
                    CompiledPayload::NoteOff {
                        slot: note,
                        key: key(60),
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(448),
                    CompiledPayload::NoteOff {
                        slot: note,
                        key: key(72),
                    },
                ),
            ]
        });
        let note = prepared
            .owner
            .control
            .plan
            .resolve_note(ENVELOPE)
            .expect("note");
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(256))
            .expect("old note is open at destination");
        let suffix = prepared.prepare_suffix(history).expect("bound suffix");
        assert_eq!(suffix.omitted_release_count().get(), 1);
        let stamped = prepared.stamp_suffix(suffix).expect("private candidate");
        assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
        // The audio half mints the old onset as it publishes it.
        let old_on = prepared
            .owner
            .audio
            .publish_compiled(prepared.events[0])
            .expect("old onset publishes")
            .event()
            .expect("an open token publishes its onset");
        let EventPayload::Note {
            identity: old_identity,
            edge: NoteEdge::On { .. },
        } = old_on.payload()
        else {
            panic!("initial compiled onset");
        };
        let epoch = prepared.epoch();
        let table = prepared.table_id();
        let plan = std::sync::Arc::clone(&prepared.owner.control.plan);
        let partition = std::sync::Arc::clone(&prepared.owner.control.partition);
        let anchor = prepared.owner.control.anchor;
        let mut live_only =
            PreparedRenderer::prepare(std::sync::Arc::clone(&plan), anchor, epoch, table)
                .expect("live renderer");
        let mut compiled_only =
            PreparedRenderer::prepare(std::sync::Arc::clone(&plan), anchor, epoch, table)
                .expect("compiled renderer");
        let mut released_only =
            PreparedRenderer::prepare(plan, anchor, epoch, table).expect("released reference");
        assert!(live_only.bind_mixed_partition(std::sync::Arc::clone(&partition)));
        assert!(compiled_only.bind_mixed_partition(std::sync::Arc::clone(&partition)));
        assert!(released_only.bind_mixed_partition(partition));
        let audio = &mut prepared.owner.audio;
        let live_identity = audio
            .live_minter
            .mint_keyed(note, key(48))
            .expect("live range credit");
        let live_on = TimedEvent::new(
            EventEnvelope::new(epoch, SampleTime::ZERO, TestOrigin::Simulated),
            EventPayload::Note {
                identity: live_identity,
                edge: NoteEdge::On {
                    slot: note,
                    key: key(48),
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            },
        );
        for renderer in [
            &mut audio.renderer,
            &mut live_only,
            &mut compiled_only,
            &mut released_only,
        ] {
            let _ = render_quantum(renderer, &[]);
        }
        let _ = render_quantum(&mut audio.renderer, &[old_on, live_on]);
        let _ = render_quantum(&mut live_only, &[live_on]);
        let _ = render_quantum(&mut compiled_only, &[old_on]);
        let _ = render_quantum(&mut released_only, &[old_on]);
        for renderer in [
            &mut audio.renderer,
            &mut live_only,
            &mut compiled_only,
            &mut released_only,
        ] {
            let _ = render_quantum(renderer, &[]);
        }
        let effective = audio.renderer.clock();
        assert_eq!(effective, SampleTime::new(128));
        let shifted = stamped
            .effective_events(effective)
            .expect("all candidate events fit the effective boundary");
        assert_eq!(
            shifted.len(),
            stamped.event_count().as_usize().expect("event count")
        );
        let events = shifted
            .iter()
            .collect::<Result<Vec<_>, _>>()
            .expect("checked events");
        assert_eq!(shifted.get(0).expect("first read"), events.first().copied());
        assert_eq!(shifted.get(events.len()).expect("end read"), None);
        assert_eq!(stamped.events[0].envelope().time(), SampleTime::new(64));
        let restoration_count = stamped
            .restoration_count()
            .as_usize()
            .expect("restoration count");
        assert!(events[..restoration_count].iter().all(|event| {
            matches!(event.payload(), MixedCompiledPayload::Restore(_))
                && event.envelope().time() == effective
        }));
        let MixedCompiledPayload::On {
            token: new_token,
            key: new_key,
            ..
        } = events[restoration_count].payload()
        else {
            panic!("destination onset follows restoration");
        };
        assert_eq!(new_key, key(72));
        assert_eq!(events[restoration_count].envelope().time(), effective);
        assert_eq!(events.len(), restoration_count + 2);
        assert_eq!(
            events.last().map(|event| event.envelope().time()),
            Some(SampleTime::new(320))
        );
        assert_eq!(
            events.last().map(MixedCompiledEvent::payload),
            Some(MixedCompiledPayload::Off(new_token))
        );
        let boundary_candidate: Vec<_> = events
            .iter()
            .copied()
            .filter(|event| event.envelope().time() == effective)
            .collect();
        assert_eq!(boundary_candidate.len(), restoration_count + 1);
        let old_anchor = audio.renderer.anchor_for_test();
        assert_ne!(
            old_anchor.time_of(stamped.suffix.history.position),
            Some(effective),
            "the seek must change the musical mapping"
        );
        assert_eq!(
            audio.adopt_compiled_boundary(SampleTime::new(64), stamped.suffix.history.position),
            Err(crate::render::MixedBoundaryReleaseError::ClockMismatch {
                clock: effective,
                offered: SampleTime::new(64),
            })
        );
        assert_eq!(audio.renderer.anchor_for_test(), old_anchor);
        let ended_storage = std::mem::take(&mut audio.compiled_ended);
        assert_eq!(
            audio.adopt_compiled_boundary(effective, stamped.suffix.history.position),
            Err(crate::render::MixedBoundaryReleaseError::EndedStorage)
        );
        assert_eq!(audio.renderer.anchor_for_test(), old_anchor);
        audio.compiled_ended = ended_storage;
        let mut adopted = None;
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            adopted = Some(
                audio
                    .adopt_compiled_boundary(effective, stamped.suffix.history.position)
                    .expect("compiled-only boundary adoption"),
            );
        });
        assert_eq!(allocations, 0);
        let adopted = adopted.expect("boundary result");
        assert_eq!(adopted.released().get(), 1);
        let mut custody = Ok(());
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            custody = audio.end_compiled_custody(adopted.released());
        });
        assert_eq!(allocations, 0);
        custody.expect("the boundary release ended the only minted compiled note");
        assert_eq!(
            audio.compiled_minter.resolve(old_identity),
            Resolution::Orphan(crate::identity::OrphanCause::FreeIndex)
        );
        let boundary_events = boundary_candidate
            .iter()
            .map(|event| {
                audio.publish_compiled(*event).map(|published| {
                    published
                        .event()
                        .expect("no Panic tombstone exists before the boundary")
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .expect("destination events publish");
        let EventPayload::Note {
            identity: new_identity,
            edge: NoteEdge::On { .. },
        } = boundary_events[restoration_count].payload()
        else {
            panic!("destination onset publishes as a note-on");
        };
        // Lowest-free selection reuses the freed index under a newer generation.
        assert_eq!(new_identity.index(), old_identity.index());
        assert_ne!(new_identity, old_identity);
        assert_eq!(audio.compiled_minter.live_identities(), vec![new_identity]);
        assert_eq!(adopted.retired_anchor(), old_anchor);
        assert_eq!(
            audio.renderer.anchor_for_test(),
            StreamAnchor::new(effective, stamped.suffix.history.position)
        );
        assert_eq!(
            audio.compiled_ended[0].map(|entry| entry.index),
            Some(old_identity.index())
        );
        let mut compiled_ended = [None; 2];
        assert_eq!(
            compiled_only
                .release_mixed_compiled_boundary(
                    audio.partition.compiled_producer(),
                    &mut compiled_ended,
                )
                .expect("reference compiled release")
                .get(),
            1
        );
        let mut released_ended = [None; 2];
        assert_eq!(
            released_only
                .release_mixed_compiled_boundary(
                    audio.partition.compiled_producer(),
                    &mut released_ended,
                )
                .expect("reference release without new onset")
                .get(),
            1
        );
        let actual = render_quantum(&mut audio.renderer, &boundary_events);
        let live = render_quantum(&mut live_only, &[]);
        let new = render_quantum(&mut compiled_only, &boundary_events);
        let released = render_quantum(&mut released_only, &boundary_events[..restoration_count]);
        assert!(live.iter().any(|sample| *sample != 0.0));
        assert!(new.iter().any(|sample| *sample != 0.0));
        assert!(released.iter().all(|sample| *sample == 0.0));
        for (index, ((actual, live), new)) in actual.iter().zip(&live).zip(&new).enumerate() {
            assert!(
                (actual - (live + new)).abs() < 0.00001,
                "boundary frame {index}: mixed {actual}, live {live}, new {new}"
            );
        }
        let actual_next = render_quantum(&mut audio.renderer, &[]);
        let live_next = render_quantum(&mut live_only, &[]);
        let new_next = render_quantum(&mut compiled_only, &[]);
        let released_next = render_quantum(&mut released_only, &[]);
        assert!(released_next.iter().all(|sample| *sample == 0.0));
        assert!(new_next.iter().any(|sample| *sample != 0.0));
        for ((actual, live), new) in actual_next.iter().zip(&live_next).zip(&new_next) {
            assert!((actual - (live + new)).abs() < 0.00001);
        }
    }
}

#[test]
fn private_stamp_refuses_unrepresentable_suffix_time_and_invalid_selection() {
    let prepared = bound_with_events(true, |note| {
        vec![
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(10),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(72),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(20),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ),
            PlanEvent::new(
                PlanPosition::new(200),
                CompiledPayload::Bend {
                    slot: note,
                    key: key(72),
                    cents: Cents::new(25.0).expect("finite bend"),
                },
            ),
        ]
    });
    assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("prefix");
    let mut suffix = prepared.prepare_suffix(history).expect("suffix selection");
    suffix.included[0] = usize::MAX;
    assert_eq!(
        prepared
            .stamp_suffix(suffix)
            .expect_err("invalid private index"),
        MixedStampPrepareError::InvalidSelection {
            event_index: usize::MAX
        }
    );
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("prefix");
    let mut suffix = prepared.prepare_suffix(history).expect("suffix selection");
    suffix.included.swap(0, 1);
    assert_eq!(
        prepared
            .stamp_suffix(suffix)
            .expect_err("reordered indices"),
        MixedStampPrepareError::InvalidSelection { event_index: 1 }
    );
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(10))
        .expect("prefix");
    let mut suffix = prepared.prepare_suffix(history).expect("suffix selection");
    suffix.included[0] = 0;
    assert_eq!(
        prepared
            .stamp_suffix(suffix)
            .expect_err("prefix source selected"),
        MixedStampPrepareError::InvalidSelection { event_index: 0 }
    );

    let last_boundary = u64::MAX - (u64::MAX % u64::from(crate::time::QUANTUM_FRAMES));
    let history = prepared
        .prepare_history(SampleTime::new(last_boundary), PlanPosition::new(10))
        .expect("representable boundary");
    let suffix = prepared.prepare_suffix(history).expect("suffix selection");
    assert_eq!(
        prepared
            .stamp_suffix(suffix)
            .expect_err("placed bend exceeds engine time"),
        MixedStampPrepareError::Schedule(SchedulePrepareError::TimeUnrepresentable {
            event_index: 3,
            position: PlanPosition::new(200),
        })
    );
    assert_eq!(prepared.outstanding_count(), 1);
    assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
}

#[test]
fn withdrawn_candidates_change_no_minter_and_never_cause_over_emission() {
    fn published(compiled_first: bool, withdrawn: usize) -> [(u16, u32); 2] {
        let (prepared, _) = one_shot_with_boundary_on_at(compiled_first, SampleTime::new(65));
        let span = prepared.owner.control.compiled_span.indices().len();
        // More withdrawn candidates than the compiled span holds: under copied
        // custody each would have reserved its note, under tokens none mints.
        for _ in 0..withdrawn.max(span + 1) * usize::from(withdrawn > 0) {
            let history = prepared
                .prepare_history(SampleTime::new(65), PlanPosition::new(10))
                .expect("history");
            let suffix = prepared.prepare_suffix(history).expect("suffix");
            drop(prepared.stamp_suffix(suffix).expect("withdrawn candidate"));
            assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
        }
        let history = prepared
            .prepare_history(SampleTime::new(65), PlanPosition::new(10))
            .expect("history");
        let suffix = prepared.prepare_suffix(history).expect("suffix");
        let candidate = prepared.stamp_suffix(suffix).expect("armed candidate");
        let refused = prepared
            .arm_one_shot(
                candidate,
                &profile_with_session_share(EventCount::measured(1)),
            )
            .expect_err("refused arm");
        assert!(matches!(
            refused.reason,
            MixedOneShotArmError::Admission(MixedOneShotAdmissionError::SessionShare { .. })
        ));
        assert!(
            refused
                .owner
                .owner
                .audio
                .compiled_minter
                .untouched_for_test()
        );
        let (_, mut audio) = refused
            .owner
            .arm_one_shot(refused.candidate, &mixed_profile())
            .expect("private arm after refusal");
        let mut samples = [0.0_f32; 256];
        audio
            .render_private(
                AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("block"),
            )
            .expect("render");
        assert!(audio.report().adopted);
        let old = audio.audio.compiled_ended[0]
            .expect("old note ended at the boundary")
            .identity;
        let successor = audio.audio.compiled_minter.live_identities();
        assert_eq!(successor.len(), 1);
        [
            (old.index(), old.generation()),
            (successor[0].index(), successor[0].generation()),
        ]
    }

    for compiled_first in [true, false] {
        let reference = published(compiled_first, 0);
        assert_eq!(published(compiled_first, 1), reference);
        assert_eq!(published(compiled_first, 3), reference);
        // The successor reuses the boundary-freed index at the next generation.
        assert_eq!(reference[0].0, reference[1].0);
        assert_eq!(reference[1].1, reference[0].1 + 1);
    }
}

#[test]
fn tokens_are_bounded_by_the_compiled_span_not_the_note_count() {
    let prepared = bound_with_events(true, |note| {
        let mut events = Vec::new();
        for frame in 0..10_u64 {
            events.push(PlanEvent::new(
                PlanPosition::new(frame * 4),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ));
            events.push(PlanEvent::new(
                PlanPosition::new(frame * 4 + 1),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(72),
                    velocity: Velocity::FULL,
                },
            ));
            events.push(PlanEvent::new(
                PlanPosition::new(frame * 4 + 2),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ));
            events.push(PlanEvent::new(
                PlanPosition::new(frame * 4 + 3),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(72),
                },
            ));
        }
        events
    });
    let span = prepared.owner.control.compiled_span.indices().len();
    assert_eq!(span, 2);
    let mut tokens = Vec::new();
    for event in &prepared.events {
        match event.payload() {
            MixedCompiledPayload::On { token, .. } => tokens.push(token),
            MixedCompiledPayload::Off(token) => {
                assert!(tokens.contains(&token), "a release names an open token");
            }
            payload => panic!("unexpected payload {payload:?}"),
        }
    }
    assert_eq!(tokens.len(), 20);
    assert!(tokens.iter().all(|token| token.as_usize() < span));
    assert_eq!(
        &tokens[..4],
        &[MixedNoteToken(0), MixedNoteToken(1)].repeat(2)
    );
    assert!(prepared.outstanding.is_empty());
    assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
}

#[test]
fn tokenizer_refuses_a_span_that_disagrees_with_the_plan() {
    let prepared = bound(true);
    let control = &prepared.owner.control;
    let compiled = control.compiled_producer;
    let live = prepared.owner.audio.live_producer();
    let placed = control
        .stream
        .place(control.anchor)
        .expect("placed bound stream");
    assert_eq!(
        tokenize_compiled(
            &control.plan,
            live,
            control.compiled_span,
            control.epoch,
            &placed,
        )
        .err(),
        Some(MixedTokenizeError::Schedule(
            SchedulePrepareError::CompiledRangeMismatch {
                producer: compiled,
                owned: live,
                planned: HeldNoteCount::measured(2),
                actual: HeldNoteCount::measured(2),
            }
        ))
    );
    let short = Range::checked(control.compiled_span.start, 1).expect("short span");
    assert_eq!(
        tokenize_compiled(&control.plan, compiled, short, control.epoch, &placed).err(),
        Some(MixedTokenizeError::Schedule(
            SchedulePrepareError::CompiledRangeMismatch {
                producer: compiled,
                owned: compiled,
                planned: HeldNoteCount::measured(2),
                actual: HeldNoteCount::measured(1),
            }
        ))
    );
    assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
}

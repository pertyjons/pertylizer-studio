//! Joined teardown and its outstanding credit.
use super::*;

/// Where an accepted mixed onset's identity is found in the stopped owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OnsetLocation {
    Queued,
    ChargedInFaultedCallback,
    Sounding,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefusedOnsetPending {
    ReservedKeyUp,
    StagedKeyUp(InputEventId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SplitPedalPending {
    ReservedLift,
    StagedLift(InputEventId),
}

fn onset_edges(events: &[(TimedEvent, bool)], identity: NoteIdentity) -> usize {
    events
        .iter()
        .filter(|(event, _)| {
            matches!(
                event.payload(),
                EventPayload::Note { identity: id, edge: NoteEdge::On { .. } } if id == identity
            )
        })
        .count()
}

pub(super) fn locate_onset(ended: &MixedOneShotTeardown, identity: NoteIdentity) -> OnsetLocation {
    let found = [
        (
            onset_edges(&ended.ingress.queued, identity),
            OnsetLocation::Queued,
        ),
        (
            onset_edges(&ended.ingress.charged_in_faulted_callback, identity),
            OnsetLocation::ChargedInFaultedCallback,
        ),
        (
            ended
                .sounding
                .live()
                .iter()
                .filter(|note| note.identity == identity)
                .count(),
            OnsetLocation::Sounding,
        ),
    ];
    // Counting, not presence: a duplicate within one location also fails.
    assert_eq!(
        found.iter().map(|(count, _)| count).sum::<usize>(),
        1,
        "exactly one owner copy per accepted onset"
    );
    found
        .iter()
        .find(|(count, _)| *count == 1)
        .map(|(_, location)| *location)
        .unwrap()
}

/// Raw receipts after ending both connections: those joined to a raw ID the
/// bridge was issued, and each owner's tick-0 frontier, which `prepare`
/// admits before the bridge sees any traffic.
pub(super) struct RawSettlement {
    pub(super) bridge: Vec<(Source, InputReceipt)>,
    prepared_frontiers: Vec<(Source, InputReceipt)>,
}

/// End each returned raw connection and join every raw ID the bridge was
/// issued to exactly one cancelled receipt carrying the same admission link.
pub(super) fn settle_raw_by_cancellation(
    raw: [RawSource; 2],
    issued: &[(Source, InputEventId, Option<InputEventId>)],
) -> RawSettlement {
    let mut remaining = issued.to_vec();
    let mut settlement = RawSettlement {
        bridge: Vec::new(),
        prepared_frontiers: Vec::new(),
    };
    for (mut owner, source) in raw.into_iter().zip([Source::First, Source::Second]) {
        owner.input.device_lost(owner.generation).unwrap();
        while let Some(receipt) = owner.input.collect() {
            assert!(matches!(receipt.outcome, InputOutcome::Cancelled));
            if let Some(position) = remaining
                .iter()
                .position(|&(owner, id, _)| owner == source && id == receipt.id)
            {
                let (_, _, link) = remaining.swap_remove(position);
                assert_eq!(receipt.matched_onset, link);
                settlement.bridge.push((source, receipt));
                continue;
            }
            assert_eq!(
                (receipt.observation, receipt.matched_onset),
                (
                    InputObservation::Frontier {
                        tick: InputTick::new(0)
                    },
                    None
                ),
                "only the owner's prepared frontier may settle outside the bridge"
            );
            assert!(
                settlement
                    .prepared_frontiers
                    .iter()
                    .all(|(settled, _)| *settled != source),
                "one prepared frontier per raw owner"
            );
            settlement.prepared_frontiers.push((source, receipt));
        }
        assert_eq!(owner.input.pressure().occupied().as_usize(), 0);
    }
    assert!(remaining.is_empty(), "every issued raw ID must be settled");
    settlement
}

#[test]
fn joined_teardown_accounts_every_outstanding_bridge_credit() {
    let on = input(0x90, 60, 100);
    let off = input(0x80, 60, 0);
    let hold = IngressRefused::Dropped {
        resource: ExhaustedResource::Hold,
    };
    for compiled_first in [true, false] {
        for fault in [false, true] {
            let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
            let (mut control, mut audio) = prepared
                .arm_one_shot(candidate, &history_tests::mixed_profile())
                .unwrap();
            let mut bridge = RawStageBridge::new(4);

            let a_live = bridge.offer(Source::First, 140, on).unwrap();
            let b_live = bridge.offer(Source::Second, 141, on).unwrap();
            let a_refused = bridge.offer(Source::First, 142, on).unwrap();
            bridge.frontier(Source::Second, 143);
            let serviced: Vec<_> =
                std::iter::from_fn(|| bridge.service(&mut control, &mut audio)).collect();
            assert_eq!(serviced.len(), 3);
            let raw_of = |occurrence| {
                serviced
                    .iter()
                    .find(|result| result.occurrence == occurrence)
                    .unwrap()
                    .handoff
                    .raw
            };

            // Credits outstanding when the owner stops: two raw-linked releases
            // and one onset staged but not offered, two release reservations,
            // and three retained onset results.
            assert_eq!(bridge.offer(Source::First, 150, off), Ok(a_live));
            assert_eq!(bridge.offer(Source::First, 151, off), Ok(a_refused));
            let b_unoffered = bridge.offer(Source::Second, 155, on).unwrap();
            let Err(BridgeRefused::Lane {
                handoff: unmatched,
                reason: LaneRefusal::UnmatchedRelease,
            }) = bridge.offer(Source::Second, 156, input(0x80, 61, 0))
            else {
                panic!("an unmatched raw release stays outside the stage");
            };
            assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
            assert_eq!(bridge.stage.pressure(Source::Second), (1, 2));

            if fault {
                let mut first = [0.0_f32; 128];
                audio
                    .render_private(
                        AudioBlockMut::new(&mut first, 128, ChannelLayout::Mono).unwrap(),
                    )
                    .unwrap();
                audio.test_fail_after_ingress_at = Some(SampleTime::new(128));
                let mut second = [1.0_f32; 128];
                assert_eq!(
                    audio.render_private(
                        AudioBlockMut::new(&mut second, 128, ChannelLayout::Mono).unwrap()
                    ),
                    Err(MixedOneShotRenderError::InjectedAfterIngress)
                );
            }
            let (teardown, raw, ended) = bridge.tear_down(control, audio);
            let (end, location) = if fault {
                (
                    MixedCollectionEnd::Faulted,
                    OnsetLocation::ChargedInFaultedCallback,
                )
            } else {
                (MixedCollectionEnd::Pending, OnsetLocation::Queued)
            };
            assert_eq!(ended.end, end);
            assert_eq!(ended.ingress.holds_outstanding, EventCount::measured(2));

            assert_eq!(
                teardown
                    .unoffered
                    .iter()
                    .map(|handoff| (handoff.source, handoff.at, handoff.link))
                    .collect::<Vec<_>>(),
                vec![
                    (Source::First, SampleTime::new(150), Some(raw_of(a_live))),
                    (Source::First, SampleTime::new(151), Some(raw_of(a_refused))),
                    (Source::Second, SampleTime::new(155), None),
                ]
            );
            // The returned raw owners still hold each unoffered packet's cell.
            for handoff in &teardown.unoffered {
                assert_eq!(
                    raw[handoff.source.index()].input.matched_onset(handoff.raw),
                    Ok(handoff.link)
                );
            }
            let b_unoffered_raw = teardown.unoffered[2].raw;
            assert_eq!(
                teardown.reservations,
                vec![
                    (Source::Second, b_live, raw_of(b_live)),
                    (Source::Second, b_unoffered, b_unoffered_raw),
                ]
            );
            let identity_of = |occurrence| {
                let MixedDisposition::Result(MixedIngressOutcome::Onset(Ok(identity))) = serviced
                    .iter()
                    .find(|result| result.occurrence == occurrence)
                    .unwrap()
                    .disposition
                else {
                    panic!("serviced onset must have been accepted");
                };
                identity
            };
            assert_eq!(
                teardown.onsets,
                vec![
                    (
                        a_live,
                        OnsetAtTeardown::Live {
                            identity: identity_of(a_live),
                            location,
                        }
                    ),
                    (
                        b_live,
                        OnsetAtTeardown::Live {
                            identity: identity_of(b_live),
                            location,
                        }
                    ),
                    (a_refused, OnsetAtTeardown::Refused(hold)),
                ]
            );

            // Raw settlement covers serviced, disposed, unoffered and
            // lane-refused packets plus B's frontier: four IDs on each source.
            let issued = teardown.raw_issued.clone();
            assert_eq!(issued.len(), 8);
            assert!(issued.contains(&(Source::Second, unmatched.raw, None)));
            let settled = settle_raw_by_cancellation(raw, &issued);
            assert_eq!(settled.bridge.len(), issued.len());
            assert_eq!(
                settled
                    .prepared_frontiers
                    .iter()
                    .map(|(source, _)| *source)
                    .collect::<Vec<_>>(),
                vec![Source::First, Source::Second]
            );
            for handoff in &teardown.unoffered {
                let (_, receipt) = settled
                    .bridge
                    .iter()
                    .find(|(_, receipt)| receipt.id == handoff.raw)
                    .unwrap();
                assert_eq!(receipt.matched_onset, handoff.link);
            }
        }
    }
}

#[test]
fn joined_teardown_names_the_raw_down_behind_a_pending_stage_lift() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(2);
    let occurrence = bridge
        .offer(Source::First, 100, input(0xb0, 64, 127))
        .unwrap();
    bridge.frontier(Source::Second, 101);
    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, occurrence);
    assert!(matches!(
        down.outcome,
        Some(MixedIngressOutcome::PedalDown(Ok(_)))
    ));
    assert_eq!(bridge.stage.pressure(Source::First), (0, 1));

    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unoffered.is_empty() && teardown.reservations.is_empty());
    assert_eq!(
        teardown.pedal_lifts,
        vec![(
            Source::First,
            MidiChannel::CH1,
            occurrence,
            down.handoff.raw
        )]
    );
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn joined_teardown_pairs_an_unoffered_raw_lift_with_its_down() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(2);
    let down_id = bridge
        .offer(Source::First, 100, input(0xb0, 64, 127))
        .unwrap();
    bridge.frontier(Source::Second, 103);
    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, down_id);
    let lift_id = bridge
        .offer(Source::First, 101, input(0xb0, 64, 0))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (1, 0));
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.pedal_lifts.is_empty());
    assert_eq!(teardown.unoffered.len(), 1);
    assert_eq!(teardown.unoffered[0].original, input(0xb0, 64, 0));
    assert_eq!(lift_id, Occurrence(2));
    assert_eq!(
        teardown.staged_pedal_lifts,
        vec![(teardown.unoffered[0].raw, down.handoff.raw)]
    );
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn joined_teardown_names_an_unstaged_raw_pedal_down() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (control, audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(2);
    let note = bridge
        .offer(Source::First, 100, input(0x90, 60, 100))
        .unwrap();
    let Err(BridgeRefused::Lane {
        handoff: down,
        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
    }) = bridge.offer(Source::First, 101, input(0xb0, 64, 127))
    else {
        panic!("raw-accepted pedal-down is split at the full stage");
    };
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert_eq!(teardown.reservations[0].1, note);
    assert_eq!(teardown.unoffered.len(), 1);
    assert_eq!(
        teardown.unstaged_pedals,
        vec![(Source::First, MidiChannel::CH1, Occurrence(2), down.raw)]
    );
    assert!(teardown.pedal_lifts.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn refused_onset_split_accounts_for_raw_link_and_both_teardown_states() {
    #[derive(Clone, Copy)]
    enum Tail {
        Absent,
        Staged,
        Settled,
    }

    for tail in [Tail::Absent, Tail::Staged, Tail::Settled] {
        let (prepared, candidate) = history_tests::one_shot_with_live(
            true,
            crate::quantities::HeldNoteCount::measured(1),
            EventCount::measured(1),
        );
        let (mut control, mut audio) = prepared
            .arm_one_shot(
                candidate,
                &history_tests::profile_with_ingress_depth(EventCount::measured(3)),
            )
            .unwrap();
        let scope = super::super::TEST_SCOPE;
        let pedal = control
            .submit_pedal(MixedIngressOriginId(1), scope, SampleTime::new(100), true)
            .unwrap();
        assert!(matches!(
            pedal,
            super::super::MixedPedalSubmitted::Command(..)
        ));
        audio.service_test_ingress_queue();
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));

        let mut bridge = RawStageBridge::new(4);
        bridge.frontier(Source::Second, 200);
        let first = bridge
            .offer(Source::First, 110, input(0x90, 60, 100))
            .unwrap();
        let admitted = bridge
            .service_onset_or_refuse_full(&mut control, &mut audio, scope)
            .unwrap()
            .unwrap();
        assert!(matches!(
            &admitted,
            OnsetDecision::Admitted(CombinedResult {
                occurrence,
                disposition: MixedDisposition::Result(MixedIngressOutcome::Onset(Ok(_))),
                ..
            }) if *occurrence == first
        ));
        let OnsetDecision::Admitted(admitted) = admitted else {
            panic!("first onset must be admitted");
        };
        let blocked = bridge
            .offer(Source::First, 111, input(0x90, 60, 100))
            .unwrap();
        assert_eq!(control.ingress_room(), 1);
        let command = control.last_ingress_id;
        let handles = control.occurrence_ledger.held();
        let split_onset = bridge
            .service_onset_or_refuse_full(&mut control, &mut audio, scope)
            .unwrap()
            .unwrap();
        let OnsetDecision::Refused(split_onset) = split_onset else {
            panic!("the selected onset has no ordinary command place");
        };
        assert_eq!(split_onset.occurrence, blocked);
        assert_eq!(
            split_onset.disposition,
            SplitDisposition::Onset {
                reason: MixedOnsetSubmitError::Full,
            }
        );
        assert_eq!(split_onset.handoff.original, input(0x90, 60, 100));
        assert_eq!(control.last_ingress_id, command);
        assert_eq!(control.occurrence_ledger.held(), handles);
        assert!(bridge.handoffs.is_empty());
        assert_eq!(bridge.refused_onsets.len(), 1);
        assert_eq!(bridge.refused_onsets[0].onset_raw, split_onset.handoff.raw);
        assert_eq!(bridge.stage.pressure(Source::First), (0, 2));

        if !matches!(tail, Tail::Absent) {
            let first_release = bridge
                .offer(Source::First, 112, input(0x80, 60, 0))
                .unwrap();
            let refused_release = bridge
                .offer(Source::First, 113, input(0x80, 60, 0))
                .unwrap();
            assert_eq!(first_release, first);
            assert_eq!(refused_release, blocked);
            assert_eq!(bridge.handoffs[0].2.link, Some(admitted.handoff.raw));
            assert_eq!(bridge.handoffs[1].2.link, Some(split_onset.handoff.raw));
            assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
            if matches!(tail, Tail::Settled) {
                let first_result = bridge.service(&mut control, &mut audio).unwrap();
                assert_eq!(first_result.occurrence, first);
                assert_eq!(first_result.handoff.link, Some(admitted.handoff.raw));
                let split = bridge.service_refused_key_up().unwrap();
                assert_eq!(split.occurrence, blocked);
                assert_eq!(split.handoff.link, Some(split_onset.handoff.raw));
                assert_eq!(
                    split.disposition,
                    SplitDisposition::KeyUpAfterOnset {
                        onset_raw: split_onset.handoff.raw,
                        reason: MixedOnsetSubmitError::Full,
                    }
                );
                assert!(bridge.refused_onsets.is_empty());
                assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
            }
        }

        let (teardown, raw, ended) = bridge.tear_down(control, audio);
        assert_eq!(ended.end, MixedCollectionEnd::Pending);
        assert_eq!(
            teardown.onsets.len(),
            usize::from(!matches!(tail, Tail::Settled))
        );
        assert_eq!(
            teardown.reservations.len(),
            2 * usize::from(matches!(tail, Tail::Absent))
        );
        match tail {
            Tail::Absent => {
                assert_eq!(
                    teardown.refused_onsets,
                    vec![(
                        RefusedOnsetTombstone {
                            source: Source::First,
                            occurrence: blocked,
                            onset_raw: split_onset.handoff.raw,
                            reason: MixedOnsetSubmitError::Full,
                        },
                        RefusedOnsetPending::ReservedKeyUp,
                    )]
                );
            }
            Tail::Staged => {
                assert_eq!(teardown.unoffered.len(), 2);
                assert_eq!(teardown.unoffered[0].link, Some(admitted.handoff.raw));
                assert_eq!(teardown.unoffered[1].link, Some(split_onset.handoff.raw));
                assert_eq!(
                    teardown.refused_onsets,
                    vec![(
                        RefusedOnsetTombstone {
                            source: Source::First,
                            occurrence: blocked,
                            onset_raw: split_onset.handoff.raw,
                            reason: MixedOnsetSubmitError::Full,
                        },
                        RefusedOnsetPending::StagedKeyUp(teardown.unoffered[1].raw),
                    )]
                );
            }
            Tail::Settled => {
                assert!(teardown.unoffered.is_empty());
                assert!(teardown.refused_onsets.is_empty());
            }
        }
        let issued = teardown.raw_issued.clone();
        let settled = settle_raw_by_cancellation(raw, &issued);
        assert_eq!(settled.bridge.len(), issued.len());
    }
}

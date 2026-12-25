//! Bends and notes around split pedals.
use super::*;

#[test]
fn actual_source_bend_retries_behind_note_and_pedal_without_a_second_raw_id() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (owner, generations) = ledger_tests::bridge_serial_owner_with_first_limits(
        256,
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
        InputCapacity::new(64).unwrap(),
    );
    let clock = owner.input(generations[0]).unwrap().clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generations[0], InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = RawStageBridge::with_raw(4, SerialRaw { owner, generations });
    let observations = [
        (100, input(0xb0, 64, 127)),
        (101, input(0x90, 60, 100)),
        (102, input(0xe0, 127, 127)),
        (103, input(0x80, 60, 0)),
        (104, input(0xb0, 64, 0)),
    ];
    let mut queues = Vec::new();
    for &(at, input) in observations.iter().take(3) {
        queues.push(
            producer
                .submit_owned(InputObservation::Message {
                    tick: InputTick::new(at),
                    arrival: SampleTime::new(at),
                    input,
                })
                .unwrap()
                .parts()
                .1,
        );
    }
    bridge.frontier(Source::Second, 105);
    let mut pending = None;
    let Some(MixedSourceStep::Staged(first_head, down_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the raw pedal-down takes its protected lift place");
    };
    let Some(MixedSourceStep::Staged(second_head, note_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the raw note-on takes its protected key-up place");
    };
    assert_eq!(first_head.stamp().queue(), queues[0]);
    assert_eq!(second_head.stamp().queue(), queues[1]);
    assert_eq!(bridge.stage.pressure(Source::First), (2, 2));
    let Some(MixedSourceStep::AwaitStage(bend_head, bend_raw)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the bend retains source and raw custody at the full stage");
    };
    assert_eq!(bend_head.stamp().queue(), queues[2]);
    assert_eq!(bend_raw.original, observations[2].1);
    assert!(inbox.peek_handoff().is_none());
    assert_eq!(pending, Some((bend_head, bend_raw)));
    assert_eq!(bridge.pending_source_bends[0], Some(bend_raw.raw));
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bridge.frontier(Source::First, 103)
        }))
        .is_err()
    );
    assert_eq!(bridge.pending_source_bends[0], Some(bend_raw.raw));
    let issued_before_retry = bridge.raw_issued.len();
    let selected = bridge.stage.peek_next();
    assert_eq!(
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending),
        Some(MixedSourceStep::AwaitStage(bend_head, bend_raw))
    );
    assert_eq!(bridge.raw_issued.len(), issued_before_retry);
    assert_eq!(bridge.stage.peek_next(), selected);

    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, down_id);
    assert!(matches!(
        down.outcome,
        Some(MixedIngressOutcome::PedalDown(Ok(_)))
    ));
    assert_eq!(bridge.stage.pressure(Source::First), (1, 2));
    let Some(MixedSourceStep::Staged(retried_head, bend_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the same bend head takes the freed stage cell");
    };
    assert_eq!(retried_head, bend_head);
    assert_eq!(bridge.raw_issued.len(), issued_before_retry);
    assert!(pending.is_none());
    assert!(bridge.pending_source_bends[0].is_none());
    for &(at, input) in observations.iter().skip(3) {
        queues.push(
            producer
                .submit_owned(InputObservation::Message {
                    tick: InputTick::new(at),
                    arrival: SampleTime::new(at),
                    input,
                })
                .unwrap()
                .parts()
                .1,
        );
    }
    for expected in queues.into_iter().skip(3) {
        let Some(MixedSourceStep::Staged(head, _)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("protected key-up and lift enter behind the bend");
        };
        assert_eq!(head.stamp().queue(), expected);
    }
    assert_eq!(bridge.stage.pressure(Source::First), (4, 0));
    assert!(inbox.close(producer).is_ok());

    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(onset.occurrence, note_id);
    assert!(onset.accepted());
    let bend = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!((bend.occurrence, bend.handoff), (bend_id, bend_raw));
    let MixedIngressOutcome::Bend(Ok(written)) = bend.outcome else {
        panic!("the selected source bend must write the admitted note");
    };
    assert_eq!(written.written().collect::<Vec<_>>(), vec![onset.handle]);
    let release = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(release.occurrence, note_id);
    assert_eq!(release.handoff.link, Some(onset.handoff.raw));
    assert_eq!(
        release.disposition,
        MixedDisposition::Result(MixedIngressOutcome::Sustained(onset.handle))
    );
    let lift = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(lift.paired_down_raw, Some(down.handoff.raw));
    let Some(MixedIngressOutcome::Lift(Ok(retired))) = lift.outcome else {
        panic!("the source lift must retire that exact sustained note");
    };
    assert_eq!(retired.retired().collect::<Vec<_>>(), vec![onset.handle]);
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
    let (teardown, mut raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unoffered.is_empty() && teardown.pedal_lifts.is_empty());
    let mut remaining = teardown.raw_issued;
    for (source, generation) in [Source::First, Source::Second]
        .into_iter()
        .zip(raw.generations)
    {
        let frontier = raw
            .owner
            .advance_frontier(generation, InputTick::new(256))
            .unwrap();
        remaining.push((source, frontier, None));
    }
    let delivered = publish_serial(&mut raw, remaining);
    let bend_receipt = delivered
        .iter()
        .find(|receipt| receipt.id == bend_raw.raw)
        .unwrap();
    assert_eq!(
        bend_receipt.observation,
        InputObservation::Message {
            tick: InputTick::new(102),
            arrival: SampleTime::new(102),
            input: bend_raw.original,
        }
    );
    let InputOutcome::Delivered(SessionSourceOutcome::Published(record)) = &bend_receipt.outcome
    else {
        panic!("the accepted bend must reach the serial recorder: {bend_receipt:?}");
    };
    assert_eq!(
        record.capture,
        crate::recording::notes::CaptureDisposition::Recorded
    );
    assert_eq!(
        recorded_occurrence(&delivered, onset.handoff.raw),
        recorded_occurrence(&delivered, release.handoff.raw)
    );
}

#[test]
fn source_pedal_split_allows_the_protected_key_up_and_lift_to_advance() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let raw = [raw_source_with_cells(0, 32), raw_source(1)];
    let generation = raw[0].generation;
    let clock = raw[0].input.clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generation, InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = RawStageBridge::with_raw(2, raw);
    for (index, (at, original)) in [
        (100, input(0x90, 60, 100)),
        (101, input(0xb0, 64, 127)),
        (102, input(0x80, 60, 0)),
        (103, input(0xb0, 64, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input: original,
            })
            .unwrap()
            .parts();
        assert_eq!(queue.serial(), u64::try_from(index + 1).unwrap());
    }
    bridge.frontier(Source::Second, 104);
    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, note_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the note owns its protected release place");
    };
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
    let Some(MixedSourceStep::Split(
        down_head,
        BridgeRefused::Lane {
            handoff: down,
            reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
        },
    )) = pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("a pedal-down without lift credit must split and release its source head");
    };
    assert_eq!(
        down_head.observation(),
        InputObservation::Message {
            tick: InputTick::new(101),
            arrival: SampleTime::new(101),
            input: down.original,
        }
    );
    assert!(pending.is_none());
    let Some(MixedSourceStep::Staged(_, release_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the protected key-up behind the split down must advance");
    };
    assert_eq!(release_id, note_id);
    let Some(MixedSourceStep::Split(
        _,
        BridgeRefused::Lane {
            handoff: lift,
            reason: LaneRefusal::UnstagedPedal { down_raw },
        },
    )) = pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the raw lift must close its split down without a mixed command");
    };
    assert_eq!(down_raw, down.raw);
    assert_eq!(lift.link, None);
    assert!(pending.is_none());
    assert!(inbox.close(producer).is_ok());
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert!(onset.accepted());
    let release = bridge.service(&mut control, &mut audio).unwrap();
    assert!(release.accepted());
    assert_eq!(release.handoff.link, Some(onset.handoff.raw));
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unstaged_pedals.is_empty() && teardown.unoffered.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn quiescent_pedal_down_full_splits_and_redeems_its_staged_lift() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(
            candidate,
            &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
        )
        .unwrap();
    let (owner, generations) = ledger_tests::bridge_serial_owner_with_first_limits(
        256,
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
        InputCapacity::new(64).unwrap(),
    );
    let clock = owner.input(generations[0]).unwrap().clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generations[0], InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = RawStageBridge::with_raw(4, SerialRaw { owner, generations });
    bridge.frontier(Source::First, 100);
    for (source, at, status) in [
        (Source::Second, 90, 0xb0),
        (Source::Second, 91, 0xb1),
        (Source::First, 110, 0xb0),
        (Source::First, 111, 0xb1),
    ] {
        if source == Source::First && at == 110 {
            bridge.frontier(Source::Second, 200);
        }
        let occurrence = bridge.offer(source, at, input(status, 64, 127)).unwrap();
        let down = bridge
            .service_pedal(&mut control, &mut audio)
            .unwrap()
            .unwrap();
        assert_eq!(down.occurrence, occurrence);
        assert!(matches!(
            down.outcome,
            Some(MixedIngressOutcome::PedalDown(Ok(_)))
        ));
    }
    assert_eq!(bridge.stage.pressure(Source::First), (0, 2));
    assert_eq!(bridge.stage.pressure(Source::Second), (0, 2));
    assert_eq!(control.ingress_room(), 1);
    assert_eq!(
        control.ingress_outstanding,
        super::super::super::MixedIngressQueueCount::NONE
    );
    for (at, value) in [(120, 127), (121, 0)] {
        let _ = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input: input(0xb2, 64, value),
            })
            .unwrap();
    }
    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, down)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the effective pedal-down must reserve its stage lift place");
    };
    let Some(MixedSourceStep::Staged(_, lift)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the lift must redeem the stage reservation");
    };
    assert_ne!(down, lift);
    assert_eq!(bridge.stage.pressure(Source::First), (2, 2));
    let selected = bridge.stage.peek_next();
    assert_eq!(
        selected.map(|(source, packet)| (source, packet.occurrence)),
        Some((Source::First, down))
    );
    let last_id = control.last_ingress_id;
    assert_eq!(
        bridge.service_pedal(&mut control, &mut audio),
        Err(MixedPedalSubmitError::Full)
    );
    assert_eq!(bridge.stage.peek_next(), selected);
    assert_eq!(control.last_ingress_id, last_id);
    audio.service_test_ingress_queue();
    assert!(control.collect_ingress_result().is_none());
    assert_eq!(
        bridge.service_pedal(&mut control, &mut audio),
        Err(MixedPedalSubmitError::Full)
    );
    assert_eq!(bridge.stage.peek_next(), selected);
    let reserved = control.pedal_ledger.reserved();
    let redundant = control.pedal_ledger.redundant();
    let room = control.ingress_room();
    let Some(PedalDecision::Refused(split_down)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("the quiescent Full must split the selected protected down");
    };
    assert_eq!(split_down.occurrence, down);
    assert_eq!(
        split_down.disposition,
        SplitDisposition::PedalDown {
            reason: MixedPedalSubmitError::Full
        }
    );
    assert_eq!(bridge.split_pedals.len(), 1);
    assert_eq!(control.last_ingress_id, last_id);
    assert_eq!(control.pedal_ledger.reserved(), reserved);
    assert_eq!(control.pedal_ledger.redundant(), redundant);
    assert_eq!(control.ingress_room(), room);
    let Some(PedalDecision::Refused(split_lift)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("the reserved lift must close its split down");
    };
    assert_eq!(split_lift.occurrence, lift);
    assert_eq!(
        split_lift.disposition,
        SplitDisposition::PedalLiftAfterDown {
            down_raw: split_down.handoff.raw
        }
    );
    assert_ne!(split_lift.handoff.raw, split_down.handoff.raw);
    assert!(bridge.split_pedals.is_empty());
    assert_eq!(control.last_ingress_id, last_id);
    assert_eq!(control.pedal_ledger.reserved(), reserved);
    assert_eq!(control.pedal_ledger.redundant(), redundant);
    assert_eq!(control.ingress_room(), room);
    let split_scope = MixedLiveScope::new(
        MixedLiveSource::new(1),
        MidiChannel::new(3).expect("valid channel"),
    );
    assert!(!control.pedal_ledger.is_down(split_scope));
    assert!(!audio.occurrences.pedals_down().contains(&split_scope));
    assert_eq!(bridge.stage.pressure(Source::First), (0, 2));
    assert!(inbox.close(producer).is_ok());
    let (teardown, mut raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unoffered.is_empty());
    assert!(teardown.staged_pedal_lifts.is_empty());
    assert!(teardown.split_pedals.is_empty());
    assert_eq!(teardown.pedal_lifts.len(), 4);
    let mut remaining = teardown.raw_issued;
    for (source, generation) in [Source::First, Source::Second]
        .into_iter()
        .zip(raw.generations)
    {
        let frontier = raw
            .owner
            .advance_frontier(generation, InputTick::new(256))
            .unwrap();
        remaining.push((source, frontier, None));
    }
    let delivered = publish_serial(&mut raw, remaining);
    assert_eq!(
        delivered
            .iter()
            .filter(|receipt| matches!(receipt.observation, InputObservation::Message { .. }))
            .count(),
        6
    );
}

#[test]
fn in_flight_pedal_full_retains_selected_head_until_quiescent_split() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(
            candidate,
            &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
        )
        .unwrap();
    for channel in 10..13 {
        let scope = MixedLiveScope::new(
            MixedLiveSource::new(2),
            MidiChannel::new(channel).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(
                    MixedIngressOriginId(u64::from(channel)),
                    scope,
                    SampleTime::new(90),
                    true
                )
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        audio.service_test_ingress_queue();
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    let fourth = MixedLiveScope::new(
        MixedLiveSource::new(2),
        MidiChannel::new(13).expect("valid channel"),
    );
    assert!(matches!(
        control
            .submit_pedal(MixedIngressOriginId(13), fourth, SampleTime::new(95), true)
            .unwrap(),
        MixedPedalSubmitted::Command(..)
    ));
    assert_eq!(control.ingress_room(), 0);
    assert_ne!(
        control.ingress_outstanding,
        super::super::super::MixedIngressQueueCount::NONE
    );
    let mut bridge = RawStageBridge::new(2);
    bridge.frontier(Source::Second, 200);
    let down = bridge
        .offer(Source::First, 120, input(0xb2, 64, 127))
        .unwrap();
    let selected = bridge.stage.peek_next();
    let handoffs = bridge.handoffs.clone();
    let last_id = control.last_ingress_id;
    let reserved = control.pedal_ledger.reserved();
    let redundant = control.pedal_ledger.redundant();
    assert_eq!(
        bridge.service_pedal_or_refuse_full(&mut control, &mut audio),
        Err(MixedPedalSubmitError::Full)
    );
    assert_eq!(bridge.stage.peek_next(), selected);
    assert_eq!(bridge.handoffs, handoffs);
    assert!(bridge.split_pedals.is_empty());
    assert_eq!(control.last_ingress_id, last_id);
    assert_eq!(control.pedal_ledger.reserved(), reserved);
    assert_eq!(control.pedal_ledger.redundant(), redundant);
    audio.service_test_ingress_queue();
    assert!(matches!(
        control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::PedalDown(Ok(_))
    ));
    let Some(PedalDecision::Refused(split)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("quiescent Full must split the retained down");
    };
    assert_eq!(split.occurrence, down);
    assert_eq!(
        split.disposition,
        SplitDisposition::PedalDown {
            reason: MixedPedalSubmitError::Full
        }
    );
    assert_eq!(bridge.split_pedals.len(), 1);
}

#[test]
fn split_pedal_latches_fill_only_the_prepared_stage_bound() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(
            candidate,
            &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
        )
        .unwrap();
    for channel in 10..14 {
        let scope = MixedLiveScope::new(
            MixedLiveSource::new(3),
            MidiChannel::new(channel).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(
                    MixedIngressOriginId(u64::from(channel)),
                    scope,
                    SampleTime::new(90),
                    true
                )
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        audio.service_test_ingress_queue();
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    assert_eq!(control.ingress_room(), 1);
    let mut bridge = RawStageBridge::new(4);
    bridge.frontier(Source::Second, 115);
    for (source, base) in [(Source::First, 110), (Source::Second, 120)] {
        if source == Source::Second {
            bridge.frontier(Source::First, 200);
        }
        for channel in 0..3 {
            let at = base + u64::from(channel);
            let original = input(0xb0 + channel, 64, 127);
            let occurrence = bridge.offer(source, at, original).unwrap();
            let Some(PedalDecision::Refused(split)) = bridge
                .service_pedal_or_refuse_full(&mut control, &mut audio)
                .unwrap()
            else {
                panic!("each protected down must split at quiescent Full");
            };
            assert_eq!(split.occurrence, occurrence);
            assert_eq!(split.handoff.original, original);
        }
        assert_eq!(bridge.stage.pressure(source), (0, 3));
    }
    assert_eq!(
        bridge.split_pedals.len(),
        2 * (bridge.stage.cells_per_source - 1)
    );
    assert_eq!(control.ingress_room(), 1);
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert_eq!(teardown.split_pedals.len(), 6);
    assert_eq!(teardown.pedal_lifts.len(), 6);
    assert!(teardown.unoffered.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(issued.len(), 8); // Six pedal messages and two ordering frontiers.
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn split_pedal_latch_redeems_a_later_lift_then_allows_a_new_scope() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(
            candidate,
            &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
        )
        .unwrap();
    for channel in 10..14 {
        let scope = MixedLiveScope::new(
            MixedLiveSource::new(3),
            MidiChannel::new(channel).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(
                    MixedIngressOriginId(u64::from(channel)),
                    scope,
                    SampleTime::new(90),
                    true
                )
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        audio.service_test_ingress_queue();
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    let mut bridge = RawStageBridge::new(2);
    bridge.frontier(Source::Second, 200);
    let last_id = control.last_ingress_id;
    let down = bridge
        .offer(Source::First, 120, input(0xb2, 64, 127))
        .unwrap();
    let Some(PedalDecision::Refused(split)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("the protected down must split");
    };
    assert_eq!(split.occurrence, down);
    assert_eq!(bridge.stage.pressure(Source::First), (0, 1));
    let repeat = bridge
        .offer(Source::First, 121, input(0xb2, 64, 127))
        .unwrap();
    let Some(PedalDecision::Refused(repeated)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("a later repeat must use the split latch");
    };
    assert_eq!(repeated.occurrence, repeat);
    assert_eq!(
        repeated.disposition,
        SplitDisposition::RepeatedPedalDown {
            down_raw: split.handoff.raw
        }
    );
    assert_eq!(bridge.stage.pressure(Source::First), (0, 1));
    let lift = bridge
        .offer(Source::First, 122, input(0xb2, 64, 0))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (1, 0));
    let Some(PedalDecision::Refused(lifted)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("a later lift must redeem the split down's stage place");
    };
    assert_eq!(lifted.occurrence, lift);
    assert_eq!(
        lifted.disposition,
        SplitDisposition::PedalLiftAfterDown {
            down_raw: split.handoff.raw
        }
    );
    assert!(bridge.split_pedals.is_empty());
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
    assert_eq!(control.ingress_room(), 1);
    assert_eq!(control.last_ingress_id, last_id);
    let split_scope = MixedLiveScope::new(
        MixedLiveSource::new(1),
        MidiChannel::new(3).expect("valid channel"),
    );
    assert!(!control.pedal_ledger.is_down(split_scope));
    assert!(!audio.occurrences.pedals_down().contains(&split_scope));
    let prior = MixedLiveScope::new(
        MixedLiveSource::new(3),
        MidiChannel::new(10).expect("valid channel"),
    );
    assert!(matches!(
        control
            .submit_pedal(
                MixedIngressOriginId(100),
                prior,
                SampleTime::new(122),
                false
            )
            .unwrap(),
        MixedPedalSubmitted::Command(..)
    ));
    audio.service_test_ingress_queue();
    assert!(matches!(
        control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::Lift(Ok(_))
    ));
    assert_eq!(control.ingress_room(), 2);
    let admitted = bridge
        .offer(Source::First, 123, input(0xb3, 64, 127))
        .unwrap();
    let Some(PedalDecision::Admitted(result)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("a new scope must reach mixed after room returns");
    };
    assert_eq!(result.occurrence, admitted);
    assert!(matches!(
        result.outcome,
        Some(MixedIngressOutcome::PedalDown(Ok(_)))
    ));
    let admitted_raw = result.handoff.raw;
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.split_pedals.is_empty());
    assert_eq!(
        teardown.pedal_lifts,
        vec![(
            Source::First,
            MidiChannel::new(4).expect("valid channel"),
            admitted,
            admitted_raw
        )]
    );
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn quiescent_bend_keeps_one_command_place_after_maximum_pedal_reservations() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(
            candidate,
            &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
        )
        .unwrap();
    for channel in 1..=4 {
        let scope = MixedLiveScope::new(
            MixedLiveSource::new(1),
            MidiChannel::new(channel).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(
                    MixedIngressOriginId(u64::from(channel)),
                    scope,
                    SampleTime::new(90),
                    true
                )
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        audio.service_test_ingress_queue();
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    assert_eq!(control.pedal_ledger.reserved(), 4);
    assert_eq!(control.ingress_room(), 1);
    assert_eq!(
        control.ingress_outstanding,
        super::super::super::MixedIngressQueueCount::NONE
    );
    let bend_scope = MixedLiveScope::new(
        MixedLiveSource::new(1),
        MidiChannel::new(5).expect("valid channel"),
    );
    let first_value = Cents::new(50.0).unwrap();
    let (first_id, first_request) = control
        .submit_bend(
            MixedIngressOriginId(50),
            bend_scope,
            SampleTime::new(120),
            first_value,
        )
        .expect("the quiescent bend keeps the fifth command place");
    assert_eq!(control.ingress_room(), 0);
    assert_eq!(control.bend_credits_per_bend.as_usize(), 2);
    assert_eq!(control.bend_credits_free.as_usize(), 0);
    let refused_id = control.last_ingress_id;
    let second_value = Cents::new(75.0).unwrap();
    assert_eq!(
        control.submit_bend(
            MixedIngressOriginId(51),
            bend_scope,
            SampleTime::new(121),
            second_value,
        ),
        Err(MixedBendSubmitError::Full)
    );
    assert_eq!(control.last_ingress_id, refused_id);
    assert_ne!(
        control.ingress_outstanding,
        super::super::super::MixedIngressQueueCount::NONE
    );
    audio.service_test_ingress_queue();
    assert_eq!(
        control.submit_bend(
            MixedIngressOriginId(51),
            bend_scope,
            SampleTime::new(121),
            second_value,
        ),
        Err(MixedBendSubmitError::Full)
    );
    assert_eq!(control.last_ingress_id, refused_id);
    assert_eq!(control.bend_credits_free.as_usize(), 0);
    let first_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (first_result.id, first_result.request),
        (first_id, first_request)
    );
    let MixedIngressOutcome::Bend(Ok(first_bent)) = first_result.outcome else {
        panic!("the first bend must execute");
    };
    assert_eq!(first_bent.written().count(), 0);
    assert_eq!(control.ingress_room(), 1);
    assert_eq!(control.bend_credits_free.as_usize(), 0);
    let (second_id, second_request) = control
        .submit_bend(
            MixedIngressOriginId(51),
            bend_scope,
            SampleTime::new(121),
            second_value,
        )
        .expect("collection returns the ordinary bend place");
    assert_ne!(second_id, first_id);
    audio.service_test_ingress_queue();
    let second_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (second_result.id, second_result.request),
        (second_id, second_request)
    );
    assert!(matches!(
        second_result.outcome,
        MixedIngressOutcome::Bend(Ok(_))
    ));
    assert_eq!(control.ingress_room(), 1);
}

#[test]
fn split_pedal_latch_consumes_staged_repeat_after_peer_frees_command_room() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(
            candidate,
            &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
        )
        .unwrap();
    let mut bridge = RawStageBridge::new(5);
    bridge.frontier(Source::First, 100);
    for (source, at, status) in [
        (Source::Second, 90, 0xb0),
        (Source::Second, 91, 0xb1),
        (Source::First, 110, 0xb0),
        (Source::First, 111, 0xb1),
    ] {
        if source == Source::First && at == 110 {
            bridge.frontier(Source::Second, 115);
        }
        bridge.offer(source, at, input(status, 64, 127)).unwrap();
        assert!(matches!(
            bridge.service_pedal(&mut control, &mut audio).unwrap(),
            Some(PedalCombinedResult {
                outcome: Some(MixedIngressOutcome::PedalDown(Ok(_))),
                ..
            })
        ));
    }
    assert_eq!(control.ingress_room(), 1);
    let split_occurrence = bridge
        .offer(Source::First, 120, input(0xb2, 64, 127))
        .unwrap();
    let repeat_occurrence = bridge
        .offer(Source::First, 122, input(0xb2, 64, 127))
        .unwrap();
    let lift_occurrence = bridge
        .offer(Source::First, 123, input(0xb2, 64, 0))
        .unwrap();
    let peer_lift_occurrence = bridge
        .offer(Source::Second, 121, input(0xb0, 64, 0))
        .unwrap();
    let peer_same_channel_down = bridge
        .offer(Source::Second, 121, input(0xb2, 64, 127))
        .unwrap();
    let peer_same_channel_lift = bridge
        .offer(Source::Second, 121, input(0xb2, 64, 0))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (3, 2));
    let Some(PedalDecision::Refused(split_down)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("quiescent Full splits the protected down before its repeat");
    };
    assert_eq!(split_down.occurrence, split_occurrence);
    assert_eq!(
        split_down.disposition,
        SplitDisposition::PedalDown {
            reason: MixedPedalSubmitError::Full
        }
    );
    assert_eq!(bridge.split_pedals.len(), 1);
    let peer_lift = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(peer_lift.occurrence, peer_lift_occurrence);
    assert!(matches!(
        peer_lift.outcome,
        Some(MixedIngressOutcome::Lift(Ok(_)))
    ));
    assert_eq!(control.ingress_room(), 2);
    let peer_down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(peer_down.occurrence, peer_same_channel_down);
    assert!(matches!(
        peer_down.outcome,
        Some(MixedIngressOutcome::PedalDown(Ok(_)))
    ));
    let peer_same_lift = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(peer_same_lift.occurrence, peer_same_channel_lift);
    assert_eq!(peer_same_lift.paired_down_raw, Some(peer_down.handoff.raw));
    assert!(matches!(
        peer_same_lift.outcome,
        Some(MixedIngressOutcome::Lift(Ok(_)))
    ));
    assert_eq!(bridge.split_pedals.len(), 1);
    assert_eq!(control.ingress_room(), 2);
    bridge.frontier(Source::Second, 200);
    let last_id = control.last_ingress_id;
    let reserved = control.pedal_ledger.reserved();
    let redundant = control.pedal_ledger.redundant();
    let Some(PedalDecision::Refused(repeat)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("the staged repeat must use its split latch after room returns");
    };
    assert_eq!(repeat.occurrence, repeat_occurrence);
    assert_eq!(
        repeat.disposition,
        SplitDisposition::RepeatedPedalDown {
            down_raw: split_down.handoff.raw
        }
    );
    assert_eq!(control.last_ingress_id, last_id);
    assert_eq!(control.ingress_room(), 2);
    assert_eq!(control.pedal_ledger.reserved(), reserved);
    assert_eq!(control.pedal_ledger.redundant(), redundant);
    let Some(PedalDecision::Refused(lift)) = bridge
        .service_pedal_or_refuse_full(&mut control, &mut audio)
        .unwrap()
    else {
        panic!("the split down's lift must close the latch at its head");
    };
    assert_eq!(lift.occurrence, lift_occurrence);
    assert_eq!(
        lift.disposition,
        SplitDisposition::PedalLiftAfterDown {
            down_raw: split_down.handoff.raw
        }
    );
    assert!(bridge.split_pedals.is_empty());
    assert_eq!(control.last_ingress_id, last_id);
    assert_eq!(control.ingress_room(), 2);
    assert_eq!(control.pedal_ledger.reserved(), reserved);
    assert_eq!(control.pedal_ledger.redundant(), redundant);
    let scope = MixedLiveScope::new(
        MixedLiveSource::new(1),
        MidiChannel::new(3).expect("valid channel"),
    );
    assert!(!control.pedal_ledger.is_down(scope));
    assert!(!audio.occurrences.pedals_down().contains(&scope));
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unoffered.is_empty() && teardown.split_pedals.is_empty());
    assert_eq!(teardown.pedal_lifts.len(), 3);
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn split_pedal_teardown_names_either_reserved_or_staged_lift() {
    for lift_staged in [false, true] {
        let (prepared, candidate) = history_tests::one_shot_with_live(
            true,
            crate::quantities::HeldNoteCount::measured(2),
            EventCount::measured(2),
        );
        let (mut control, mut audio) = prepared
            .arm_one_shot(
                candidate,
                &history_tests::profile_with_ingress_depth(EventCount::measured(5)),
            )
            .unwrap();
        let mut bridge = RawStageBridge::new(4);
        bridge.frontier(Source::First, 100);
        for (source, at, status) in [
            (Source::Second, 90, 0xb0),
            (Source::Second, 91, 0xb1),
            (Source::First, 110, 0xb0),
            (Source::First, 111, 0xb1),
        ] {
            if source == Source::First && at == 110 {
                bridge.frontier(Source::Second, 200);
            }
            bridge.offer(source, at, input(status, 64, 127)).unwrap();
            assert!(matches!(
                bridge.service_pedal(&mut control, &mut audio).unwrap(),
                Some(PedalCombinedResult {
                    outcome: Some(MixedIngressOutcome::PedalDown(Ok(_))),
                    ..
                })
            ));
        }
        let down = bridge
            .offer(Source::First, 120, input(0xb2, 64, 127))
            .unwrap();
        if lift_staged {
            bridge
                .offer(Source::First, 121, input(0xb2, 64, 0))
                .unwrap();
        }
        let Some(PedalDecision::Refused(split)) = bridge
            .service_pedal_or_refuse_full(&mut control, &mut audio)
            .unwrap()
        else {
            panic!("the quiescent down must split before teardown");
        };
        assert_eq!(split.occurrence, down);
        let latch = SplitPedalLatch {
            source: Source::First,
            channel: MidiChannel::new(3).expect("valid channel"),
            occurrence: down,
            down_raw: split.handoff.raw,
        };
        assert_eq!(bridge.split_pedals, vec![latch]);
        let (teardown, raw, _ended) = bridge.tear_down(control, audio);
        let pending = if lift_staged {
            assert_eq!(teardown.unoffered.len(), 1);
            let lift_raw = teardown.unoffered[0].raw;
            assert_eq!(
                teardown.staged_pedal_lifts,
                vec![(lift_raw, latch.down_raw)]
            );
            assert_eq!(teardown.pedal_lifts.len(), 4);
            assert_eq!(teardown.unoffered[0].original, input(0xb2, 64, 0));
            SplitPedalPending::StagedLift(lift_raw)
        } else {
            assert!(teardown.unoffered.is_empty());
            assert_eq!(teardown.pedal_lifts.len(), 5);
            SplitPedalPending::ReservedLift
        };
        assert_eq!(teardown.split_pedals, vec![(latch, pending)]);
        let issued = teardown.raw_issued.clone();
        assert_eq!(
            settle_raw_by_cancellation(raw, &issued).bridge.len(),
            issued.len()
        );
    }
}

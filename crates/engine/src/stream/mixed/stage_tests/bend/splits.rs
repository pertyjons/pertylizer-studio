//! Splitting bends at key-ups, frontiers and full stages.
use super::*;

#[test]
fn completed_frontier_receipt_releases_the_same_waiting_source_bend() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (owner, generations) = ledger_tests::bridge_serial_owner(256);
    let mut bridge = BendBridge::with_raw(2, SerialRaw { owner, generations });
    let wheel = input(0xe0, 127, 127);
    for at in 100..107 {
        bridge.enqueue(Source::First, at, wheel);
    }
    bridge.frontier(Source::Second, 200);
    for at in 100..106 {
        let handoff = bridge.pump(Source::First).unwrap().unwrap();
        let (occurrence, served, outcome) =
            bridge.service(&mut control, &mut audio).unwrap().unwrap();
        assert_eq!(occurrence, Occurrence(at - 99));
        assert_eq!(served, handoff);
        assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    let head = bridge.source_heads[0].peek().unwrap();
    assert_eq!(head.occurrence, Occurrence(7));
    assert_eq!(bridge.raw_issued.len(), 6);
    assert_eq!(
        bridge.pump(Source::First),
        Err(BendPumpRefusal::RawPreflight(InputError::Full))
    );

    bridge.raw.owner.pump().unwrap();
    let mut samples = [0.0_f32; 128];
    bridge
        .raw
        .owner
        .render(AudioBlockMut::new(&mut samples, 128, ChannelLayout::Mono).unwrap())
        .unwrap();
    bridge.raw.owner.pump().unwrap();
    assert_eq!(
        bridge.pump(Source::First),
        Err(BendPumpRefusal::AwaitRaw(InputError::Full))
    );
    assert_eq!(bridge.source_heads[0].peek(), Some(head));
    assert_eq!(bridge.raw_issued.len(), 6);
    let generation = bridge.raw.generations[0];
    let mut receipts = Vec::new();
    while let Some(receipt) = bridge.raw.owner.collect_input(generation).unwrap() {
        receipts.push(receipt);
    }
    assert_eq!(receipts.len(), 1);
    assert_eq!(
        receipts[0].observation,
        InputObservation::Frontier {
            tick: InputTick::new(0),
        }
    );
    let retried = bridge.pump(Source::First).unwrap().unwrap();
    assert_eq!(retried.raw.serial(), bridge.raw_issued[5].1.serial() + 1);
    assert!(bridge.source_heads[0].is_empty());
    let (occurrence, served, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!(occurrence, head.occurrence);
    assert_eq!(served, retried);
    assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
}

#[test]
fn a_full_command_ring_keeps_the_selected_bend_ahead_of_its_peer() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let first_scope = BendBridge::scope(Source::First);
    let (onset_id, onset_request) = control
        .submit_onset(
            MixedIngressOriginId(60),
            first_scope,
            SampleTime::new(100),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let onset_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (onset_result.id, onset_result.request),
        (onset_id, onset_request)
    );
    assert!(matches!(
        onset_result.outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));

    // Typed pedal-downs keep one ring place each for their lifts. The remaining
    // place takes a typed zero bend on an empty scope, then no ordinary room is
    // left for the staged source head.
    let peer_scope = BendBridge::scope(Source::Second);
    let mut pressed = 0;
    while control.ingress_room() > 1 {
        let scope = MixedLiveScope::new(
            MixedLiveSource::new(u64::try_from(1000 + pressed).unwrap()),
            MidiChannel::new(1).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(
                    MixedIngressOriginId(u64::try_from(1000 + pressed).unwrap()),
                    scope,
                    SampleTime::new(110),
                    true,
                )
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        pressed += 1;
    }
    assert_eq!(control.ingress_room(), 1);
    let (filler_id, _) = control
        .submit_bend(
            MixedIngressOriginId(2000),
            peer_scope,
            SampleTime::new(110),
            Cents::ZERO,
        )
        .unwrap();
    assert_eq!(control.last_ingress_id, Some(filler_id));
    assert_eq!(2 * pressed + 2, control.ingress_capacity.as_usize());
    assert_eq!(control.ingress_room(), 0);

    let mut bridge = BendBridge::new(2);
    let first = bridge.enqueue(Source::First, 320, input(0xe0, 127, 127));
    let peer = bridge.enqueue(Source::Second, 321, input(0xe0, 0, 0));
    let first_raw = bridge.pump(Source::First).unwrap().unwrap();
    let peer_raw = bridge.pump(Source::Second).unwrap().unwrap();
    assert_eq!(bridge.stage.peek_next().unwrap().1.occurrence, first);
    let before = control.last_ingress_id;
    let credits_before = control.bend_credits_free;
    let scopes_before = control.bend_scopes.clone();
    assert_eq!(
        bridge.service(&mut control, &mut audio),
        Err(MixedBendSubmitError::Full)
    );
    assert_eq!(control.last_ingress_id, before);
    assert_eq!(control.bend_credits_free, credits_before);
    assert_eq!(control.bend_scopes, scopes_before);
    assert_eq!(bridge.stage.peek_next().unwrap().1.occurrence, first);
    assert_eq!(bridge.staged, vec![(first, first_raw), (peer, peer_raw)]);

    audio.service_test_ingress_queue();
    for _ in 0..pressed {
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    assert!(matches!(
        control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::Bend(Ok(_))
    ));
    assert!(control.collect_ingress_result().is_none());
    let (accepted_first, returned_first, first_outcome) =
        bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!((accepted_first, returned_first), (first, first_raw));
    let MixedIngressOutcome::Bend(Ok(first_bent)) = first_outcome else {
        panic!("retained first bend must apply");
    };
    assert_eq!(first_bent.executed_at(), SampleTime::new(320));
    assert_eq!(first_bent.written().count(), 1);

    assert_eq!(bridge.service(&mut control, &mut audio), Ok(None));
    assert_eq!(bridge.stage.peek_next(), None);
    assert_eq!(bridge.staged, vec![(peer, peer_raw)]);
    bridge.frontier(Source::First, 322);
    let (accepted_peer, returned_peer, peer_outcome) =
        bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!((accepted_peer, returned_peer), (peer, peer_raw));
    let MixedIngressOutcome::Bend(Ok(peer_bent)) = peer_outcome else {
        panic!("retained peer bend must apply");
    };
    assert_eq!(peer_bent.executed_at(), SampleTime::new(321));
    assert_eq!(peer_bent.written().count(), 0);
    assert_eq!(
        queued_bends(&audio),
        vec![(SampleTime::new(320), Cents::new(200.0).unwrap())]
    );
    drain(&mut audio);
    drain(&mut audio);
    assert!(queued_bends(&audio).is_empty());
    assert!(bridge.staged.is_empty());
}

#[test]
fn full_stage_splits_a_second_onset_and_its_key_up_without_spending_the_first_reservation() {
    for source in [Source::First, Source::Second] {
        let (prepared, candidate) = history_tests::one_shot_with_live(
            true,
            crate::quantities::HeldNoteCount::measured(1),
            EventCount::measured(1),
        );
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let raw = [raw_source_with_cells(0, 32), raw_source_with_cells(1, 32)];
        let generation = raw[source.index()].generation;
        let clock = raw[source.index()].input.clock().unwrap();
        let (mut producer, mut inbox) =
            SourceInbox::prepare(generation, InputCaptureHalt::detached_for_test(), clock);
        let mut bridge = RawStageBridge::with_raw(2, raw);
        let peer = if source == Source::First {
            Source::Second
        } else {
            Source::First
        };
        bridge.frontier(peer, 99);
        for (index, (at, input)) in [
            (100, input(0x90, 60, 100)),
            (101, input(0x90, 60, 100)),
            (102, input(0x80, 60, 0)),
            (103, input(0x80, 60, 0)),
        ]
        .into_iter()
        .enumerate()
        {
            let (_, queue) = producer
                .submit_owned(InputObservation::Message {
                    tick: InputTick::new(at),
                    arrival: SampleTime::new(at),
                    input,
                })
                .unwrap()
                .parts();
            assert_eq!(queue.serial(), u64::try_from(index + 1).unwrap());
        }
        let (_, frontier_queue) = producer
            .submit_owned(InputObservation::Frontier {
                tick: InputTick::new(104),
            })
            .unwrap()
            .parts();
        assert_eq!(frontier_queue.serial(), 5);
        let mut pending = None;
        let Some(MixedSourceStep::Staged(first_head, first_occurrence)) =
            pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
        else {
            panic!("the first onset must reserve its key-up place");
        };
        assert_eq!(bridge.stage.pressure(source), (1, 1));
        let Some(MixedSourceStep::Split(
            second_head,
            BridgeRefused::Lane {
                handoff: second_raw,
                reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
            },
        )) = pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
        else {
            panic!("a second onset cannot wait for the key-up behind it");
        };
        assert_eq!(second_raw.link, None);
        assert!(pending.is_none());
        assert_eq!(bridge.pending_source_bends, [None, None]);
        assert_eq!(bridge.stage.pressure(source), (1, 1));
        assert_eq!(inbox.peek_handoff().unwrap().stamp().queue().serial(), 3);
        let Some(MixedSourceStep::Staged(_, released_occurrence)) =
            pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
        else {
            panic!("the first key-up must redeem its reserved place");
        };
        assert_eq!(released_occurrence, first_occurrence);
        assert_eq!(bridge.stage.pressure(source), (2, 0));
        let Some(MixedSourceStep::Split(
            _,
            BridgeRefused::Lane {
                handoff: second_release,
                reason: LaneRefusal::UnstagedOnset,
            },
        )) = pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
        else {
            panic!("the split onset's key-up must keep its raw link without a stage cell");
        };
        assert_eq!(second_release.link, Some(second_raw.raw));
        assert_eq!(bridge.stage.pressure(source), (2, 0));
        assert!(matches!(
            pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source),
            Some(MixedSourceStep::Frontier(_))
        ));
        assert!(inbox.is_empty());
        assert!(pending.is_none());
        assert!(inbox.close(producer).is_ok());
        bridge.frontier(peer, 105);
        let onset = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(onset.occurrence, first_occurrence);
        assert!(onset.accepted());
        let released = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(released.handoff.link, Some(onset.handoff.raw));
        assert!(released.accepted());
        assert!(bridge.service(&mut control, &mut audio).is_none());
        assert_eq!(bridge.stage.pressure(source), (0, 0));
        assert_eq!(
            (
                first_head.stamp().queue().serial(),
                second_head.stamp().queue().serial()
            ),
            (1, 2)
        );
        let (teardown, raw, _) = bridge.tear_down(control, audio);
        assert!(teardown.unoffered.is_empty());
        assert!(teardown.reservations.is_empty());
        assert!(teardown.refused_onsets.is_empty());
        let issued = teardown.raw_issued;
        let issued_ids: Vec<_> = issued
            .iter()
            .filter_map(|(owner, id, _)| (*owner == source).then_some(*id))
            .collect();
        assert_eq!(issued_ids.len(), 5);
        assert_eq!(issued_ids[1], second_raw.raw);
        assert_eq!(issued_ids[3], second_release.raw);
        assert_eq!(
            settle_raw_by_cancellation(raw, &issued).bridge.len(),
            issued.len()
        );
    }
}

fn assert_newer_key_up_splits_an_already_pending_bend(source: Source, peer_frontier: SampleTime) {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let raw = [raw_source_with_cells(0, 32), raw_source_with_cells(1, 32)];
    let generation = raw[source.index()].generation;
    let clock = raw[source.index()].input.clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generation, InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = RawStageBridge::with_raw(2, raw);
    for (index, (at, input)) in [(100, input(0x90, 60, 100)), (101, input(0xe0, 127, 127))]
        .into_iter()
        .enumerate()
    {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input,
            })
            .unwrap()
            .parts();
        assert_eq!(queue.serial(), u64::try_from(index + 1).unwrap());
    }
    let peer = match source {
        Source::First => Source::Second,
        Source::Second => Source::First,
    };
    bridge.frontier(peer, peer_frontier.as_u64());
    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, note_id)) =
        pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
    else {
        panic!("the note reserves its key-up place");
    };
    let Some(MixedSourceStep::AwaitStage(bend_head, bend_raw)) =
        pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
    else {
        panic!("the bend is source-owned while no later edge exists");
    };
    assert!(inbox.is_empty());
    let (_, key_up_queue) = producer
        .submit_owned(InputObservation::Message {
            tick: InputTick::new(102),
            arrival: SampleTime::new(102),
            input: input(0x80, 60, 0),
        })
        .unwrap()
        .parts();
    assert_eq!(key_up_queue.serial(), 3);
    let command_before_split = control.last_ingress_id;
    assert_eq!(
        pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source),
        Some(MixedSourceStep::Split(
            bend_head,
            BridgeRefused::Lane {
                handoff: bend_raw,
                reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
            },
        ))
    );
    assert_eq!(control.last_ingress_id, command_before_split);
    assert_eq!(bend_raw.source, source);
    assert!(pending.is_none());
    assert!(bridge.pending_source_bends[source.index()].is_none());
    bridge.frontier(peer, 103);
    let Some(MixedSourceStep::Staged(key_up_head, release_id)) =
        pump_concrete_mixed_for_source(&mut bridge, &mut inbox, &mut pending, source)
    else {
        panic!("the protected key-up must pass the split bend");
    };
    assert_eq!(key_up_head.stamp().queue(), key_up_queue);
    assert_eq!(release_id, note_id);
    assert!(inbox.close(producer).is_ok());
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert!(onset.accepted());
    let release = bridge.service(&mut control, &mut audio).unwrap();
    assert!(release.accepted());
    assert_eq!(release.handoff.link, Some(onset.handoff.raw));
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    let issued = teardown.raw_issued.clone();
    let settled = settle_raw_by_cancellation(raw, &issued);
    assert_eq!(settled.bridge.len(), issued.len());
    let (_, bend_receipt) = settled
        .bridge
        .iter()
        .find(|(_, receipt)| receipt.id == bend_raw.raw)
        .expect("the split bend keeps its one raw receipt");
    assert_eq!(bend_receipt.observation, bend_head.observation());
}

#[test]
fn a_lagging_peer_frontier_splits_first_source_bend_for_its_key_up() {
    assert_newer_key_up_splits_an_already_pending_bend(Source::First, SampleTime::new(99));
}

#[test]
fn an_equal_peer_frontier_splits_first_source_bend_for_its_key_up() {
    assert_newer_key_up_splits_an_already_pending_bend(Source::First, SampleTime::new(100));
}

#[test]
fn a_lagging_peer_frontier_splits_second_source_bend_for_its_key_up() {
    assert_newer_key_up_splits_an_already_pending_bend(Source::Second, SampleTime::new(99));
}

#[test]
fn an_equal_peer_frontier_splits_second_source_bend_for_its_key_up() {
    assert_newer_key_up_splits_an_already_pending_bend(Source::Second, SampleTime::new(100));
}

#[test]
fn a_stage_split_zero_keeps_the_last_accepted_bend_until_a_later_zero_is_served() {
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
    for (index, (at, input)) in [
        (90, input(0xe0, 127, 127)),
        (100, input(0x90, 60, 100)),
        (101, input(0xe0, 0, 64)),
        (102, input(0x80, 60, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input,
            })
            .unwrap()
            .parts();
        assert_eq!(queue.serial(), u64::try_from(index + 1).unwrap());
    }
    bridge.frontier(Source::Second, 99);
    assert!(matches!(
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut None),
        Some(MixedSourceStep::Staged(_, _))
    ));
    let first = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert!(matches!(first.outcome, MixedIngressOutcome::Bend(Ok(_))));
    let scope = source_scope(Source::First, first.handoff.original);
    let positive = Cents::new(200.0).unwrap();
    assert_eq!(audio.occurrences.bend_of(scope), positive);

    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, note)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the note reserves a stage place for its key-up");
    };
    let id_before_split = control.last_ingress_id;
    let Some(MixedSourceStep::Split(
        split_head,
        BridgeRefused::Lane {
            handoff: split_zero,
            reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
        },
    )) = pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("a younger key-up requires a terminal sound split for the zero bend");
    };
    assert_eq!(split_head.stamp().queue().serial(), 3);
    assert_eq!(split_zero.original, input(0xe0, 0, 64));
    assert_eq!(control.last_ingress_id, id_before_split);
    assert_eq!(audio.occurrences.bend_of(scope), positive);
    assert!(pending.is_none());
    bridge.frontier(Source::Second, 105);
    let Some(MixedSourceStep::Staged(_, release)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the key-up redeems its reserved stage place");
    };
    assert_eq!(release, note);
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));

    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert!(onset.accepted());
    let released = bridge.service(&mut control, &mut audio).unwrap();
    assert!(released.accepted());
    assert_eq!(audio.occurrences.bend_of(scope), positive);
    assert_eq!(queued_bends(&audio), vec![(SampleTime::new(100), positive)]);

    let (_, later_queue) = producer
        .submit_owned(InputObservation::Message {
            tick: InputTick::new(103),
            arrival: SampleTime::new(103),
            input: input(0xe0, 0, 64),
        })
        .unwrap()
        .parts();
    assert_eq!(later_queue.serial(), 5);
    let Some(MixedSourceStep::Staged(_, _)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("a later zero bend reaches stage after the key-up drains");
    };
    let later = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert!(matches!(later.outcome, MixedIngressOutcome::Bend(Ok(_))));
    assert_eq!(audio.occurrences.bend_of(scope), Cents::ZERO);
    assert_eq!(later.handoff.at, SampleTime::new(103));
    assert!(inbox.close(producer).is_ok());
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    let issued = teardown.raw_issued.clone();
    assert_eq!(issued.len(), 7);
    assert_eq!(
        issued
            .iter()
            .filter_map(|(source, raw, _)| (*source == Source::First).then_some(*raw))
            .collect::<Vec<_>>(),
        vec![
            first.handoff.raw,
            onset.handoff.raw,
            split_zero.raw,
            released.handoff.raw,
            later.handoff.raw,
        ]
    );
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn a_source_frontier_splits_a_pending_bend_then_advances_raw_and_stage() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (control, audio) = prepared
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
    let mut bridge = RawStageBridge::with_raw(2, SerialRaw { owner, generations });
    for (at, input) in [(100, input(0x90, 60, 100)), (101, input(0xe0, 127, 127))] {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input,
            })
            .unwrap()
            .parts();
        assert_eq!(queue.serial(), at - 99);
    }
    bridge.frontier(Source::Second, 99);
    let mut pending = None;
    assert!(matches!(
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending),
        Some(MixedSourceStep::Staged(_, Occurrence(1)))
    ));
    let Some(MixedSourceStep::AwaitStage(bend_head, bend_raw)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the bend waits outside the source ring");
    };
    let (_, frontier_queue) = producer
        .submit_owned(InputObservation::Frontier {
            tick: InputTick::new(102),
        })
        .unwrap()
        .parts();
    assert_eq!(frontier_queue.serial(), 3);
    assert_eq!(
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending),
        Some(MixedSourceStep::Split(
            bend_head,
            BridgeRefused::Lane {
                handoff: bend_raw,
                reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
            },
        ))
    );
    let Some(MixedSourceStep::Frontier(frontier_head)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the raw and stage frontiers must pass the split bend");
    };
    assert_eq!(frontier_head.stamp().queue(), frontier_queue);
    assert_eq!(
        bridge.stage.lanes[0].last_offered,
        Some(SampleTime::new(102))
    );
    assert!(pending.is_none());
    assert!(inbox.close(producer).is_ok());
    let (teardown, mut raw, _ended) = bridge.tear_down(control, audio);
    assert_eq!(teardown.unoffered.len(), 1);
    assert_eq!(teardown.reservations.len(), 1);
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
            tick: InputTick::new(101),
            arrival: SampleTime::new(101),
            input: bend_raw.original,
        }
    );
    let InputOutcome::Delivered(SessionSourceOutcome::Published(record)) = &bend_receipt.outcome
    else {
        panic!("the pending split bend must reach the serial recorder: {bend_receipt:?}");
    };
    assert_eq!(
        record.capture,
        crate::recording::notes::CaptureDisposition::Recorded
    );
}

#[test]
fn younger_source_edges_split_a_full_stage_bend_before_raw_capture_continues() {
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
    let mut bridge = RawStageBridge::with_raw(4, raw);
    for (index, (at, input)) in [
        (100, input(0xb0, 64, 127)),
        (101, input(0x90, 60, 100)),
        (102, input(0xe0, 127, 127)),
        (103, input(0x80, 60, 0)),
        (104, input(0xb0, 64, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input,
            })
            .unwrap()
            .parts();
        assert_eq!(queue.serial(), u64::try_from(index + 1).unwrap());
    }
    bridge.frontier(Source::Second, 99);
    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, down_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("pedal-down must enter the mixed stage");
    };
    let Some(MixedSourceStep::Staged(_, note_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("note-on must enter the mixed stage");
    };
    let Some(MixedSourceStep::Split(
        bend_head,
        BridgeRefused::Lane {
            handoff: bend,
            reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
        },
    )) = pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("a queued successor requires a terminal bend split");
    };
    assert_eq!(bend_head.stamp().queue().serial(), 3);
    assert_eq!(bend.original, input(0xe0, 127, 127));
    assert!(pending.is_none());
    assert_eq!(inbox.peek_handoff().unwrap().stamp().queue().serial(), 4);
    let issued_after_split = bridge.raw_issued.len();
    for expected in 4..=5 {
        let Some(MixedSourceStep::Staged(head, occurrence)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("the protected key-up and lift must pass the split bend");
        };
        assert_eq!(head.stamp().queue().serial(), expected);
        assert_eq!(
            occurrence,
            if expected == 4 {
                note_id
            } else {
                Occurrence(3)
            }
        );
    }
    assert_eq!(bridge.raw_issued.len(), issued_after_split + 2);
    assert_eq!(bridge.stage.pressure(Source::First), (4, 0));
    assert!(inbox.close(producer).is_ok());

    bridge.frontier(Source::Second, 105);

    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, down_id);
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(onset.occurrence, note_id);
    assert!(onset.accepted());
    let release = bridge.service(&mut control, &mut audio).unwrap();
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
        panic!("the lift must retire the note after the split bend");
    };
    assert_eq!(retired.retired().collect::<Vec<_>>(), vec![onset.handle]);
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn a_split_source_bend_reaches_the_serial_recorder_with_its_note_pair() {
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
    for (index, (at, input)) in [
        (100, input(0xb0, 64, 127)),
        (101, input(0x90, 60, 100)),
        (102, input(0xe0, 127, 127)),
        (103, input(0x80, 60, 0)),
        (104, input(0xb0, 64, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input,
            })
            .unwrap()
            .parts();
        assert_eq!(queue.serial(), u64::try_from(index + 1).unwrap());
    }
    bridge.frontier(Source::Second, 99);
    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, down_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("serial pedal-down must reach mixed stage");
    };
    let Some(MixedSourceStep::Staged(_, note_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("serial note-on must reach mixed stage");
    };
    let Some(MixedSourceStep::Split(
        bend_head,
        BridgeRefused::Lane {
            handoff: split_bend,
            reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
        },
    )) = pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the stage-full serial bend splits before the key-up");
    };
    assert_eq!(bend_head.stamp().queue().serial(), 3);
    let Some(MixedSourceStep::Staged(_, release_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the reserved key-up must reach mixed stage");
    };
    assert_eq!(release_id, note_id);
    let Some(MixedSourceStep::Staged(_, _)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the reserved lift must reach mixed stage");
    };
    assert!(inbox.close(producer).is_ok());
    bridge.frontier(Source::Second, 105);
    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, down_id);
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(onset.occurrence, note_id);
    assert!(onset.accepted());
    let release = bridge.service(&mut control, &mut audio).unwrap();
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
        panic!("the serial lift must retire the sustained note");
    };
    assert_eq!(retired.retired().collect::<Vec<_>>(), vec![onset.handle]);

    let (teardown, mut raw, _ended) = bridge.tear_down(control, audio);
    assert!(
        teardown.unoffered.is_empty()
            && teardown.reservations.is_empty()
            && teardown.pedal_lifts.is_empty()
            && teardown.unstaged_pedals.is_empty()
            && teardown.refused_onsets.is_empty()
    );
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
        .find(|receipt| receipt.id == split_bend.raw)
        .unwrap();
    assert_eq!(bend_receipt.observation, bend_head.observation());
    assert_eq!(bend_receipt.matched_onset, None);
    for raw_id in [split_bend.raw, onset.handoff.raw, release.handoff.raw] {
        let receipt = delivered
            .iter()
            .find(|receipt| receipt.id == raw_id)
            .unwrap();
        let InputOutcome::Delivered(SessionSourceOutcome::Published(record)) = &receipt.outcome
        else {
            panic!("the raw edge must reach the serial recorder: {receipt:?}");
        };
        assert_eq!(
            record.capture,
            crate::recording::notes::CaptureDisposition::Recorded
        );
    }
    assert_eq!(
        recorded_occurrence(&delivered, onset.handoff.raw),
        recorded_occurrence(&delivered, release.handoff.raw)
    );
}

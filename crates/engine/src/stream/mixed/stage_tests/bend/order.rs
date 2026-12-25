//! Bend order, stamps and results.
use super::*;

#[test]
fn a_late_bend_returns_a_terminal_result_and_releases_its_stage_place() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let scope = BendBridge::scope(Source::First);
    let _onset = control
        .submit_onset(
            MixedIngressOriginId(1),
            scope,
            SampleTime::new(200),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    assert!(matches!(
        control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));

    let mut bridge = BendBridge::new(2);
    let early = bridge.enqueue(Source::First, 100, input(0xe0, 127, 127));
    let later = bridge.enqueue(Source::First, 201, input(0xe0, 0, 0));
    let early_raw = bridge.pump(Source::First).unwrap().unwrap();
    let later_raw = bridge.pump(Source::First).unwrap().unwrap();
    bridge.frontier(Source::First, 202);
    bridge.frontier(Source::Second, 202);

    let (seen, handoff, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!((seen, handoff), (early, early_raw));
    assert!(matches!(
        outcome,
        MixedIngressOutcome::Bend(Err(super::super::super::occurrence::MixedBendRefused::Ingress(
            IngressRefused::NonMonotoneStamp { time, last }
        ))) if time == SampleTime::new(100) && last == SampleTime::new(200)
    ));
    assert_eq!(bridge.stage.peek_next().unwrap().1.occurrence, later);
    assert_eq!(bridge.staged, vec![(later, later_raw)]);

    let (seen, handoff, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!((seen, handoff), (later, later_raw));
    assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    assert!(bridge.stage.peek_next().is_none());
    assert!(bridge.staged.is_empty());
}

#[test]
fn same_source_bends_keep_channel_and_command_order() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let first_note_scope = source_scope(Source::First, input(0x90, 60, 100));
    let second_note_scope = source_scope(Source::First, input(0x91, 61, 100));
    let submitted: Vec<_> = [
        (1, first_note_scope, 90, 60),
        (2, second_note_scope, 91, 61),
    ]
    .into_iter()
    .map(|(origin, scope, at, key)| {
        control
            .submit_onset(
                MixedIngressOriginId(origin),
                scope,
                SampleTime::new(at),
                crate::quantities::MidiNote::new(key).unwrap(),
                crate::quantities::Velocity::FULL,
            )
            .unwrap()
    })
    .collect();
    audio.service_test_ingress_queue();
    let identities: Vec<_> = submitted
        .into_iter()
        .map(|(command, request)| {
            let result = control.collect_ingress_result().unwrap();
            assert_eq!((result.id, result.request), (command, request));
            let MixedIngressOutcome::Onset(Ok(identity)) = result.outcome else {
                panic!("both channel notes must sound");
            };
            identity
        })
        .collect();
    assert_ne!(identities[0], identities[1]);
    let mut bridge = BendBridge::new(2);
    let first_input = input(0xe1, 127, 127);
    let second_input = input(0xe0, 0, 0);
    let first = bridge.enqueue(Source::First, 100, first_input);
    let second = bridge.enqueue(Source::First, 101, second_input);
    let first_raw = bridge.pump(Source::First).unwrap().unwrap();
    let second_raw = bridge.pump(Source::First).unwrap().unwrap();
    bridge.frontier(Source::Second, 102);

    let (first_seen, first_handoff, first_command, first_request) =
        bridge.submit_next(&mut control).unwrap().unwrap();
    let (second_seen, second_handoff, second_command, second_request) =
        bridge.submit_next(&mut control).unwrap().unwrap();
    assert_eq!((first_seen, first_handoff), (first, first_raw));
    assert_eq!((second_seen, second_handoff), (second, second_raw));
    assert_ne!(first_command, second_command);
    let first_scope = source_scope(Source::First, first_input);
    let second_scope = source_scope(Source::First, second_input);
    assert_ne!(first_scope, second_scope);
    assert!(matches!(
        first_request,
        MixedIngressRequest::Bend { scope, at, .. }
            if scope == first_scope && at == SampleTime::new(100)
    ));
    assert!(matches!(
        second_request,
        MixedIngressRequest::Bend { scope, at, .. }
            if scope == second_scope && at == SampleTime::new(101)
    ));
    assert!(bridge.stage.peek_next().is_none() && bridge.staged.is_empty());
    assert_eq!(
        control
            .bend_scopes
            .iter()
            .flatten()
            .filter(|cell| cell.scope == first_scope || cell.scope == second_scope)
            .count(),
        2
    );

    audio.service_test_ingress_queue();
    for (command, request) in [
        (first_command, first_request),
        (second_command, second_request),
    ] {
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (command, request));
        assert!(matches!(result.outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    let mut queue = vec![None; audio.test_ingress.queue_capacity()];
    let len = audio.test_ingress.copy_queue_for_test(&mut queue).unwrap();
    let written: Vec<_> = queue
        .into_iter()
        .take(len)
        .flatten()
        .filter_map(|(event, _)| match event.payload() {
            EventPayload::Bend { identity, cents } => {
                Some((identity, cents, event.envelope().time()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        written,
        vec![
            (
                identities[1],
                Cents::new(200.0).unwrap(),
                SampleTime::new(100)
            ),
            (
                identities[0],
                Cents::new(-200.0).unwrap(),
                SampleTime::new(101)
            ),
        ]
    );
}

#[test]
fn physical_bend_push_moves_the_older_bend_out_of_stage_in_bend_bridge() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = BendBridge::new(2);
    let first = bridge.enqueue(Source::First, 100, input(0xe0, 127, 127));
    let second = bridge.enqueue(Source::First, 101, input(0xe0, 0, 0));
    let first_raw = bridge.pump(Source::First).unwrap().unwrap();
    let second_raw = bridge.pump(Source::First).unwrap().unwrap();
    bridge.frontier(Source::Second, 102);
    while control
        .ingress_commands
        .0
        .try_push(super::super::super::MixedIngressCommand {
            owner: control.ingress_owner,
            id: super::super::super::MixedIngressCommandId(u64::MAX),
            request: MixedIngressRequest::Panic {
                origin: MixedIngressOriginId(900),
                at: SampleTime::new(90),
            },
            bend_credits: super::super::super::MixedIngressQueueCount::NONE,
        })
        .is_ok()
    {}
    assert!(control.ingress_room() > 0);
    assert_eq!(
        bridge.submit_next(&mut control),
        Err(MixedBendSubmitError::PhysicalPush)
    );
    let minted = control.ingress_command_pending.as_ref().unwrap().id;
    assert_eq!(bridge.stage.peek_next().unwrap().1.occurrence, second);
    assert_eq!(bridge.staged, vec![(second, second_raw)]);
    assert_eq!(
        bridge.terminal_bends,
        vec![TerminalBendSubmission {
            occurrence: first,
            handoff: first_raw,
            command: minted,
        }]
    );
    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("a physical command push failure ends the mixed owner");
    };
    assert_eq!(
        ended
            .ingress
            .pending_command
            .as_ref()
            .map(|packet| packet.id),
        Some(minted)
    );
    assert_eq!(
        ended
            .ingress
            .terminal_control
            .as_ref()
            .unwrap()
            .outstanding_commands
            .iter()
            .filter(|packet| packet.id == minted)
            .count(),
        1
    );
    assert_eq!(bridge.raw_issued.len(), 2);
    assert_eq!(bridge.raw_issued[0].1, first_raw.raw);
    assert_eq!(bridge.raw_issued[1].1, second_raw.raw);
}

#[test]
fn actual_source_bends_keep_stage_places_and_order_when_the_command_ring_is_full() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let scope = BendBridge::scope(Source::First);
    let (onset, request) = control
        .submit_onset(
            MixedIngressOriginId(100),
            scope,
            SampleTime::new(100),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (onset, request));
    assert!(matches!(result.outcome, MixedIngressOutcome::Onset(Ok(_))));

    let mut pressed = 0;
    while control.ingress_room() > 1 {
        let id = u64::try_from(1000 + pressed).unwrap();
        let peer_scope = MixedLiveScope::new(
            MixedLiveSource::new(id),
            MidiChannel::new(1).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(
                    MixedIngressOriginId(id),
                    peer_scope,
                    SampleTime::new(110),
                    true
                )
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        pressed += 1;
    }
    let (filler, _) = control
        .submit_bend(
            MixedIngressOriginId(2000),
            BendBridge::scope(Source::Second),
            SampleTime::new(110),
            Cents::ZERO,
        )
        .unwrap();
    assert_eq!(control.ingress_room(), 0);

    let (owner, generations) = ledger_tests::bridge_serial_owner(512);
    let clock = owner.input(generations[0]).unwrap().clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generations[0], InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = BendBridge::with_raw(2, SerialRaw { owner, generations });
    let mut pending_head = None;
    let originals = [
        (320, 330, input(0xe0, 127, 127)),
        (321, 331, input(0xe0, 0, 0)),
    ]
    .map(|(tick, arrival, input)| InputObservation::Message {
        tick: InputTick::new(tick),
        arrival: SampleTime::new(arrival),
        input,
    });
    let queues = originals.map(|observation| producer.submit_owned(observation).unwrap().parts().1);
    bridge.frontier(Source::Second, 322);
    let (first, first_raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
        .unwrap()
        .unwrap();
    let (second, second_raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
        .unwrap()
        .unwrap();
    assert_eq!(
        (first.stamp().queue(), second.stamp().queue()),
        (queues[0], queues[1])
    );
    assert_eq!(bridge.raw_issued.len(), 2);
    assert!(inbox.is_empty());
    assert!(inbox.close(producer).is_ok());

    let before = control.last_ingress_id;
    let credits_before = control.bend_credits_free;
    assert_eq!(
        bridge.service(&mut control, &mut audio),
        Err(MixedBendSubmitError::Full)
    );
    assert_eq!(control.last_ingress_id, before);
    assert_eq!(control.bend_credits_free, credits_before);
    assert_eq!(
        bridge.stage.peek_next().unwrap().1.occurrence,
        Occurrence(1)
    );
    assert_eq!(
        bridge.staged,
        vec![(Occurrence(1), first_raw), (Occurrence(2), second_raw)]
    );

    audio.service_test_ingress_queue();
    for _ in 0..pressed {
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    let filler_result = control.collect_ingress_result().unwrap();
    assert_eq!(filler_result.id, filler);
    assert!(matches!(
        filler_result.outcome,
        MixedIngressOutcome::Bend(Ok(_))
    ));
    assert!(control.collect_ingress_result().is_none());

    for (expected, raw) in [(Occurrence(1), first_raw), (Occurrence(2), second_raw)] {
        let (occurrence, returned, outcome) =
            bridge.service(&mut control, &mut audio).unwrap().unwrap();
        assert_eq!((occurrence, returned), (expected, raw));
        assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    assert_eq!(bridge.service(&mut control, &mut audio), Ok(None));
    assert!(bridge.staged.is_empty());
    assert_eq!(
        queued_bends(&audio),
        vec![
            (SampleTime::new(320), Cents::new(200.0).unwrap()),
            (SampleTime::new(321), Cents::new(-200.0).unwrap()),
        ]
    );
}

#[test]
fn source_stage_and_command_refusals_keep_seventeen_bends_in_order() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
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
    let mut bridge = BendBridge::with_raw(2, SerialRaw { owner, generations });
    let mut pending_head = None;
    let originals: Vec<_> = (0..=SOURCE_CELLS)
        .map(|index| {
            let at = 100 + u64::try_from(index).unwrap();
            InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input: if index % 2 == 0 {
                    input(0xe0, 127, 127)
                } else {
                    input(0xe0, 0, 0)
                },
            }
        })
        .collect();
    let mut queue_ids = Vec::new();
    for observation in originals.iter().take(SOURCE_CELLS) {
        queue_ids.push(producer.submit_owned(*observation).unwrap().parts().1);
    }
    let token = match producer.submit_owned(originals[SOURCE_CELLS]) {
        Err(SourceOwnedSendError::Retry(token)) => token,
        other => panic!("source ring must return its owned retry token: {other:?}"),
    };
    assert_eq!(
        token.attempt().serial(),
        u64::try_from(SOURCE_CELLS + 1).unwrap()
    );
    assert_eq!(inbox.peek_handoff().unwrap().stamp().queue(), queue_ids[0]);
    let token = match producer.retry_owned(token) {
        Err(SourceOwnedSendError::Retry(token)) => token,
        other => panic!("full source ring must retain the same attempt: {other:?}"),
    };
    assert_eq!(
        token.attempt().serial(),
        u64::try_from(SOURCE_CELLS + 1).unwrap()
    );
    assert_eq!(inbox.peek_handoff().unwrap().stamp().queue(), queue_ids[0]);
    bridge.frontier(Source::Second, 200);

    // Exhaust ordinary command room while the producer still owns its seventeenth
    // attempt. The same run will also fill the two-cell stage below.
    let mut pressed = 0;
    while control.ingress_room() > 0 {
        let id = u64::try_from(1000 + pressed).unwrap();
        let peer = MixedLiveScope::new(MixedLiveSource::new(id), MidiChannel::CH1);
        assert!(matches!(
            control
                .submit_pedal(MixedIngressOriginId(id), peer, SampleTime::new(90), true)
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        pressed += 1;
    }
    assert_eq!(control.ingress_room(), 0);

    let mut raw_ids = Vec::new();
    let (first, first_raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
        .unwrap()
        .unwrap();
    assert_eq!(first.stamp().queue(), queue_ids[0]);
    raw_ids.push(first_raw.raw);
    let (attempt, last_queue) = producer.retry_owned(token).unwrap().parts();
    assert_eq!(attempt.serial(), u64::try_from(SOURCE_CELLS + 1).unwrap());
    assert_eq!(
        last_queue.serial(),
        u64::try_from(SOURCE_CELLS + 1).unwrap()
    );
    queue_ids.push(last_queue);
    assert_eq!(inbox.peek_handoff().unwrap().stamp().queue(), queue_ids[1]);

    let (second, second_raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
        .unwrap()
        .unwrap();
    assert_eq!(second.stamp().queue(), queue_ids[1]);
    raw_ids.push(second_raw.raw);
    let blocked = inbox.peek_handoff().unwrap();
    assert_eq!(blocked.stamp().queue(), queue_ids[2]);
    assert_eq!(
        pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head),
        Err(BendPumpRefusal::Stage(StageRefusal::NoPacketCredit))
    );
    assert_eq!(inbox.peek_handoff(), Some(blocked));
    assert_eq!(pending_head, Some(blocked));
    let third_raw = bridge.raw_pending[0].unwrap();
    assert_eq!(bridge.raw_issued.len(), 3);
    let before = control.last_ingress_id;
    assert_eq!(
        bridge.submit_next(&mut control),
        Err(MixedBendSubmitError::Full)
    );
    assert_eq!(control.last_ingress_id, before);
    assert_eq!(
        bridge.stage.peek_next().unwrap().1.occurrence,
        Occurrence(1)
    );
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));

    audio.service_test_ingress_queue();
    for _ in 0..pressed {
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    let (occurrence, handoff, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!((occurrence, handoff), (Occurrence(1), first_raw));
    assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));

    let (third, retried_raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
        .unwrap()
        .unwrap();
    assert_eq!(third, blocked);
    assert_eq!(retried_raw, third_raw);
    assert_eq!(bridge.raw_issued.len(), 3);
    raw_ids.push(retried_raw.raw);
    for expected in 2..=3 {
        let (occurrence, handoff, outcome) =
            bridge.service(&mut control, &mut audio).unwrap().unwrap();
        assert_eq!(occurrence.0, u64::try_from(expected).unwrap());
        assert_eq!(handoff.raw, raw_ids[expected - 1]);
        assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    for expected in 4..=SOURCE_CELLS + 1 {
        let (head, raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
            .unwrap()
            .unwrap();
        assert_eq!(head.stamp().queue(), queue_ids[expected - 1]);
        raw_ids.push(raw.raw);
        let (occurrence, handoff, outcome) =
            bridge.service(&mut control, &mut audio).unwrap().unwrap();
        assert_eq!(occurrence.0, u64::try_from(expected).unwrap());
        assert_eq!(handoff.raw, raw.raw);
        assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    assert!(inbox.is_empty());
    assert!(inbox.close(producer).is_ok());
    assert_eq!(bridge.raw_issued.len(), originals.len());

    for generation in generations {
        let frontier = bridge
            .raw
            .owner
            .advance_frontier(generation, InputTick::new(256))
            .unwrap();
        assert_eq!(frontier.generation(), generation);
    }
    bridge.raw.owner.pump().unwrap();
    let mut samples = [0.0_f32; 512];
    bridge
        .raw
        .owner
        .render(AudioBlockMut::new(&mut samples, 512, ChannelLayout::Mono).unwrap())
        .unwrap();
    bridge.raw.owner.pump().unwrap();
    let mut receipts = Vec::new();
    while let Some(receipt) = bridge.raw.owner.collect_input(generations[0]).unwrap() {
        if matches!(receipt.observation, InputObservation::Message { .. }) {
            receipts.push((receipt.id, receipt.observation));
        }
    }
    assert_eq!(
        receipts,
        raw_ids.into_iter().zip(originals).collect::<Vec<_>>()
    );
}

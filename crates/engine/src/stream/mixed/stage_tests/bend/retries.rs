//! Bends retried after a full ring or stage.
use super::*;

#[test]
fn actual_source_bends_retry_a_full_command_ring_into_callback_order() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let scope = BendBridge::scope(Source::First);
    let _onset = control
        .submit_onset(
            MixedIngressOriginId(1),
            scope,
            SampleTime::new(100),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    assert!(matches!(
        control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));

    // Fill the ordinary command places while each pedal keeps its lift place.
    let mut pressed = 0;
    while control.ingress_room() > 1 {
        let id = u64::try_from(1000 + pressed).unwrap();
        let peer = MixedLiveScope::new(
            MixedLiveSource::new(id),
            MidiChannel::new(1).expect("valid channel"),
        );
        assert!(matches!(
            control
                .submit_pedal(MixedIngressOriginId(id), peer, SampleTime::new(90), true)
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        pressed += 1;
    }
    let (filler, _) = control
        .submit_bend(
            MixedIngressOriginId(2000),
            BendBridge::scope(Source::Second),
            SampleTime::new(100),
            Cents::ZERO,
        )
        .unwrap();
    assert_eq!(control.ingress_room(), 0);

    let (owner, generations) = ledger_tests::bridge_serial_owner_with_first_limits(
        256,
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
        InputCapacity::new(64).unwrap(),
    );
    let clock = owner.input(generations[0]).unwrap().clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generations[0], InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = BendBridge::with_raw(2, SerialRaw { owner, generations });
    let mut queue_ids = Vec::new();
    for (tick, wheel) in [(110, input(0xe0, 127, 127)), (111, input(0xe0, 0, 0))] {
        queue_ids.push(
            producer
                .submit_owned(InputObservation::Message {
                    tick: InputTick::new(tick),
                    arrival: SampleTime::new(tick),
                    input: wheel,
                })
                .unwrap()
                .parts()
                .1,
        );
    }
    bridge.frontier(Source::Second, 200);
    let mut pending_head = None;
    let (first_source, first_raw) = pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
        .unwrap()
        .unwrap();
    let (second_source, second_raw) =
        pump_concrete_bend(&mut bridge, &mut inbox, &mut pending_head)
            .unwrap()
            .unwrap();
    assert_eq!(first_source.stamp().queue(), queue_ids[0]);
    assert_eq!(second_source.stamp().queue(), queue_ids[1]);
    assert_eq!(first_source.stamp().mapped_at(), SampleTime::new(110));
    assert_eq!(second_source.stamp().mapped_at(), SampleTime::new(111));
    assert_ne!(first_raw.raw, second_raw.raw);
    assert!(inbox.close(producer).is_ok());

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
    assert_eq!(
        bridge.staged,
        vec![(Occurrence(1), first_raw), (Occurrence(2), second_raw)]
    );

    let mut actual = [0.0_f32; 384];
    audio
        .render_private(AudioBlockMut::new(&mut actual[..128], 128, ChannelLayout::Mono).unwrap())
        .unwrap();
    // The first 64 host frames are priming carry, so this has opened only
    // quantum zero. Both bends are still ahead of the engine clock.
    assert_eq!(audio.audio.renderer.clock(), SampleTime::new(64));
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

    let first = bridge.submit_next(&mut control).unwrap().unwrap();
    let second = bridge.submit_next(&mut control).unwrap().unwrap();
    assert_eq!((first.0, first.1), (Occurrence(1), first_raw));
    assert_eq!((second.0, second.1), (Occurrence(2), second_raw));
    assert!(bridge.stage.peek_next().is_none());
    assert!(bridge.staged.is_empty());
    audio
        .render_private(AudioBlockMut::new(&mut actual[128..], 256, ChannelLayout::Mono).unwrap())
        .unwrap();
    for submitted in [first, second] {
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (submitted.2, submitted.3));
        let MixedIngressOutcome::Bend(Ok(bent)) = result.outcome else {
            panic!("source bend must write one live occurrence");
        };
        assert_eq!(bent.written().count(), 1);
    }
    assert!(control.collect_ingress_result().is_none());
    assert_eq!(audio.audio.renderer.diagnostics().late_events(), 0);

    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut reference_control, mut reference) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let _note = reference_control
        .submit_onset(
            MixedIngressOriginId(1),
            scope,
            SampleTime::new(100),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    reference.service_test_ingress_queue();
    assert!(matches!(
        reference_control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));
    for (at, cents) in [(110, 200.0), (111, -200.0)] {
        let _bend = reference_control
            .submit_bend(
                MixedIngressOriginId(at),
                scope,
                SampleTime::new(at),
                Cents::new(cents).unwrap(),
            )
            .unwrap();
    }
    reference.service_test_ingress_queue();
    for _ in 0..2 {
        let MixedIngressOutcome::Bend(Ok(bent)) =
            reference_control.collect_ingress_result().unwrap().outcome
        else {
            panic!("reference bend must write one live occurrence");
        };
        assert_eq!(bent.written().count(), 1);
    }
    let mut expected = [0.0_f32; 384];
    reference
        .render_private(AudioBlockMut::new(&mut expected, 384, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert_eq!(reference.audio.renderer.diagnostics().late_events(), 0);
    assert_eq!(actual, expected);
}

#[test]
fn raw_full_preserves_the_next_bend_without_minting_or_faulting() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (onset, request) = control
        .submit_onset(
            MixedIngressOriginId(90),
            BendBridge::scope(Source::First),
            SampleTime::new(90),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (onset, request));
    assert!(matches!(result.outcome, MixedIngressOutcome::Onset(Ok(_))));

    let mut bridge = BendBridge::with_raw_cells(2, 6);
    let wheel = input(0xe0, 127, 127);
    for at in 100..106 {
        bridge.enqueue(Source::First, at, wheel);
    }
    bridge.frontier(Source::Second, 200);
    for at in 100..104 {
        let raw = bridge.pump(Source::First).unwrap().unwrap();
        let (occurrence, handed, outcome) =
            bridge.service(&mut control, &mut audio).unwrap().unwrap();
        assert_eq!(occurrence, Occurrence(at - 99));
        assert_eq!(handed, raw);
        assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    assert_eq!(
        queued_bends(&audio)
            .iter()
            .map(|(at, _)| at.as_u64())
            .collect::<Vec<_>>(),
        vec![100, 101, 102, 103]
    );
    assert_eq!(bridge.raw_issued.len(), 4);
    assert!(
        bridge
            .raw_issued
            .windows(2)
            .all(|pair| pair[0].1.serial() < pair[1].1.serial())
    );
    let head = bridge.source_heads[0].peek().unwrap();
    assert_eq!(head.occurrence, Occurrence(5));
    let occupied = bridge.raw[0].input.pressure().occupied();
    for _ in 0..2 {
        assert_eq!(
            bridge.pump(Source::First),
            Err(BendPumpRefusal::RawPreflight(InputError::Full))
        );
        assert_eq!(bridge.source_heads[0].peek(), Some(head));
        assert_eq!(bridge.raw_pending[0], None);
        assert_eq!(bridge.raw_issued.len(), 4);
        assert_eq!(bridge.raw[0].input.pressure().occupied(), occupied);
        assert_eq!(bridge.raw[0].input.discontinuity(), None);
    }
}

#[test]
fn full_source_ring_retries_the_same_bend_after_exact_head_commit() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = BendBridge::new(2);
    let wheel = input(0xe0, 127, 127);
    for at in 100..132 {
        bridge.enqueue(Source::First, at, wheel);
    }
    assert_eq!(bridge.source_heads[0].len(), 32);
    let next = bridge.next_occurrence;
    let refused = bridge.try_enqueue(Source::First, 132, wheel).unwrap_err();
    assert_eq!(refused.occurrence, Occurrence(next));
    assert_eq!(bridge.next_occurrence, next);
    assert_eq!(
        bridge.source_heads[0].peek().unwrap().at,
        SampleTime::new(100)
    );

    let raw = bridge.pump(Source::First).unwrap().unwrap();
    assert_eq!(bridge.source_heads[0].len(), 31);
    assert_eq!(
        bridge.try_enqueue(Source::First, 132, wheel),
        Ok(Occurrence(next))
    );
    assert_eq!(bridge.source_heads[0].len(), 32);
    bridge.frontier(Source::Second, 200);
    let (occurrence, handed, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!(occurrence, Occurrence(1));
    assert_eq!(handed, raw);
    assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    assert_eq!(
        bridge.source_heads[0].peek().unwrap().at,
        SampleTime::new(101)
    );
    for at in 101..=132 {
        let admitted = bridge.pump(Source::First).unwrap().unwrap();
        let (occurrence, handed, outcome) =
            bridge.service(&mut control, &mut audio).unwrap().unwrap();
        assert_eq!(occurrence, Occurrence(at - 99));
        assert_eq!(handed, admitted);
        assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    }
    assert!(bridge.source_heads[0].is_empty());
    assert_eq!(bridge.next_occurrence, 34);
}

#[test]
fn raw_and_stage_keep_exact_bend_heads_until_credits_return() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = BendBridge::new(2);
    let first_scope = BendBridge::scope(Source::First);
    for key in [60, 61] {
        let (_, _) = control
            .submit_onset(
                MixedIngressOriginId(u64::from(key)),
                first_scope,
                SampleTime::new(100),
                crate::quantities::MidiNote::new(key).unwrap(),
                crate::quantities::Velocity::FULL,
            )
            .unwrap();
    }
    audio.service_test_ingress_queue();
    while control.collect_ingress_result().is_some() {}

    let wheel = input(0xe0, 127, 127);
    let budget = audio.test_ingress.mixed_bend_budget();
    assert!(budget >= 6 && budget % 2 == 0);
    for at in 110..110 + u64::try_from(budget / 2).unwrap() {
        bridge.enqueue(Source::First, at, wheel);
        bridge.pump(Source::First).unwrap();
        bridge.frontier(Source::Second, at + 1);
        assert!(matches!(
            bridge.service(&mut control, &mut audio),
            Ok(Some((_, _, MixedIngressOutcome::Bend(Ok(_)))))
        ));
    }
    assert_eq!(queued_bends(&audio).len(), budget);
    let issued_before = bridge.raw_issued.len();
    let blocked = bridge.enqueue(Source::First, 320, wheel);
    let later = bridge.enqueue(Source::First, 321, input(0xe0, 0, 0));
    let last = bridge.enqueue(Source::First, 322, wheel);
    let first_raw = bridge.pump(Source::First).unwrap().unwrap();
    let second_raw = bridge.pump(Source::First).unwrap().unwrap();
    assert_eq!(
        bridge.pump(Source::First),
        Err(BendPumpRefusal::Stage(StageRefusal::NoPacketCredit))
    );
    let third_raw = bridge.raw_pending[0].unwrap();
    assert_eq!(bridge.raw_issued.len(), issued_before + 3);
    assert_eq!(
        (
            third_raw.source,
            third_raw.link,
            third_raw.original,
            third_raw.at
        ),
        (Source::First, None, wheel, SampleTime::new(322))
    );
    bridge.frontier(Source::Second, 323);
    let id_before = control.last_ingress_id;
    assert!(matches!(
        bridge.service(&mut control, &mut audio),
        Err(MixedBendSubmitError::Credits { .. })
    ));
    assert_eq!(control.last_ingress_id, id_before);
    assert_eq!(bridge.stage.peek_next().unwrap().1.occurrence, blocked);
    assert_eq!(
        bridge.stage.lanes[0]
            .entries
            .back()
            .unwrap()
            .packet
            .occurrence,
        later
    );
    assert_eq!(bridge.source_heads[0].peek().unwrap().occurrence, last);
    assert_eq!(
        bridge.pump(Source::First),
        Err(BendPumpRefusal::Stage(StageRefusal::NoPacketCredit))
    );
    assert_eq!(bridge.raw_pending[0], Some(third_raw));
    assert_eq!(bridge.raw_issued.len(), issued_before + 3);

    drain(&mut audio);
    assert!(queued_bends(&audio).is_empty());
    let (_, retried_raw, result) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!(retried_raw, first_raw);
    let MixedIngressOutcome::Bend(Ok(retried)) = result else {
        panic!("retained bend was accepted");
    };
    assert_eq!(retried.executed_at(), SampleTime::new(320));
    assert_eq!(queued_bends(&audio).len(), 2);
    assert_eq!(queued_bends(&audio)[0].0, SampleTime::new(320));

    let (_, handed, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!(handed, second_raw);
    assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    assert_eq!(bridge.pump(Source::First).unwrap(), Some(third_raw));
    assert_eq!(bridge.raw_issued.len(), issued_before + 3);
    assert_eq!(bridge.source_heads[0].len(), 0);
    let (_, handed, outcome) = bridge.service(&mut control, &mut audio).unwrap().unwrap();
    assert_eq!(handed, third_raw);
    assert!(matches!(outcome, MixedIngressOutcome::Bend(Ok(_))));
    assert_eq!(
        queued_bends(&audio)
            .iter()
            .map(|(at, cents)| (at.as_u64(), cents.as_f32()))
            .collect::<Vec<_>>(),
        vec![
            (320, 200.0),
            (320, 200.0),
            (321, -200.0),
            (321, -200.0),
            (322, 200.0),
            (322, 200.0),
        ]
    );
    drain(&mut audio);
    assert!(queued_bends(&audio).is_empty());
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
    assert!(bridge.staged.is_empty());
}

#[test]
fn bent_onset_keeps_its_raw_and_stage_custody_at_the_minimum_bend_budget() {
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
    assert_eq!(audio.test_ingress.mixed_bend_budget(), 2);
    let scope = BendBridge::scope(Source::First);
    let (old_command, old_request) = control
        .submit_onset(
            MixedIngressOriginId(60),
            scope,
            SampleTime::new(100),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let old_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (old_result.id, old_result.request),
        (old_command, old_request)
    );
    let MixedIngressOutcome::Onset(Ok(old_identity)) = old_result.outcome else {
        panic!("old onset accepted");
    };
    drain(&mut audio);

    let (bend_command, bend_request) = control
        .submit_bend(
            MixedIngressOriginId(70),
            scope,
            SampleTime::new(300),
            Cents::new(30.0).unwrap(),
        )
        .unwrap();
    assert_eq!(control.bend_credits_free.as_usize(), 0);
    let mut bridge = RawStageBridge::new(2);
    let offered = bridge
        .offer(Source::First, 300, input(0x90, 61, 100))
        .unwrap();
    bridge.frontier(Source::Second, 301);
    let original_handoff = bridge.handoffs[0].2;
    let old_id = control.last_ingress_id;
    let old_handles = control.occurrence_ledger.held();
    assert_eq!(
        bridge.try_service_onset_in_scope(&mut control, &mut audio, scope),
        Err(MixedOnsetSubmitError::BendCredit)
    );
    assert_eq!(control.last_ingress_id, old_id);
    assert_eq!(control.occurrence_ledger.held(), old_handles);
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
    assert_eq!(bridge.stage.peek_next().unwrap().1.occurrence, offered);
    assert_eq!(bridge.handoffs, vec![(offered, false, original_handoff)]);

    audio.service_test_ingress_queue();
    let bend_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (bend_result.id, bend_result.request),
        (bend_command, bend_request)
    );
    let MixedIngressOutcome::Bend(Ok(bent)) = bend_result.outcome else {
        panic!("the earlier bend must apply");
    };
    assert_eq!(bent.written().count(), 1);
    assert_eq!(control.bend_credit_return.pending().as_usize(), 1);
    let accepted = bridge
        .try_service_onset_in_scope(&mut control, &mut audio, scope)
        .unwrap()
        .unwrap();
    assert_eq!(accepted.handoff, original_handoff);
    assert_eq!(accepted.occurrence, offered);
    let MixedDisposition::Result(MixedIngressOutcome::Onset(Ok(new_identity))) =
        accepted.disposition
    else {
        panic!("retained onset accepted after unused credit returned");
    };
    assert_ne!(old_identity, new_identity);
    assert_eq!(bridge.stage.pressure(Source::First), (0, 1));
    let mut queue = vec![None; audio.test_ingress.queue_capacity()];
    let len = audio.test_ingress.copy_queue_for_test(&mut queue).unwrap();
    let live: Vec<_> = queue
        .into_iter()
        .take(len)
        .flatten()
        .map(|(event, _)| event)
        .collect();
    assert_eq!(live.len(), 3);
    assert!(
        matches!(live[0].payload(), EventPayload::Bend { identity, cents } if identity == old_identity && cents == Cents::new(30.0).unwrap())
    );
    assert!(
        matches!(live[1].payload(), EventPayload::Note { identity, edge: NoteEdge::On { .. } } if identity == new_identity)
    );
    assert!(
        matches!(live[2].payload(), EventPayload::Bend { identity, cents } if identity == new_identity && cents == Cents::new(30.0).unwrap())
    );
    assert!(
        live.iter()
            .all(|event| event.envelope().time() == SampleTime::new(300))
    );
}

//! Independent bends from two sources.
use super::*;

#[test]
fn pending_source_bend_shutdown_pairs_its_queue_head_and_raw_receipt() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (control, audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let raw = [raw_source_with_cells(0, 32), raw_source(1)];
    let generation = raw[0].generation;
    let clock = raw[0].input.clock().unwrap();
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
    bridge.frontier(Source::Second, 102);
    let mut pending = None;
    assert!(matches!(
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending),
        Some(MixedSourceStep::Staged(_, Occurrence(1)))
    ));
    let Some(MixedSourceStep::AwaitStage(head, handoff)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the bend waits outside an empty source ring");
    };
    assert!(inbox.is_empty());
    assert_eq!(pending, Some((head, handoff)));
    let cancelled = cancel_pending_source_bend(&mut bridge, &mut pending).unwrap();
    assert_eq!(
        cancelled,
        PendingBendCancellation {
            source: head,
            raw: handoff
        }
    );
    assert!(pending.is_none());
    assert!(bridge.pending_source_bends[0].is_none());
    assert!(inbox.close(producer).is_ok());

    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert_eq!(teardown.reservations.len(), 1);
    assert_eq!(teardown.unoffered.len(), 1);
    assert!(
        teardown
            .unoffered
            .iter()
            .all(|entry| entry.raw != cancelled.raw.raw)
    );
    assert!(
        teardown
            .raw_issued
            .contains(&(Source::First, cancelled.raw.raw, None))
    );
    let issued = teardown.raw_issued.clone();
    let settled = settle_raw_by_cancellation(raw, &issued);
    assert_eq!(settled.bridge.len(), issued.len());
    let (_, receipt) = settled
        .bridge
        .iter()
        .find(|(_, receipt)| receipt.id == cancelled.raw.raw)
        .unwrap();
    assert_eq!(receipt.observation, cancelled.source.observation());
    assert_eq!(receipt.matched_onset, None);
}

#[test]
fn two_source_inboxes_keep_independent_pending_bends_through_mixed_results() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let raw = [raw_source_with_cells(0, 32), raw_source_with_cells(1, 32)];
    let (mut first_producer, mut first_inbox) = SourceInbox::prepare(
        raw[0].generation,
        InputCaptureHalt::detached_for_test(),
        raw[0].input.clock().unwrap(),
    );
    let (mut second_producer, mut second_inbox) = SourceInbox::prepare(
        raw[1].generation,
        InputCaptureHalt::detached_for_test(),
        raw[1].input.clock().unwrap(),
    );
    let mut bridge = RawStageBridge::with_raw(2, raw);
    let send = |producer: &mut SourceProducer, at, input| {
        producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input,
            })
            .unwrap()
            .parts()
            .1
    };
    let first_note = send(&mut first_producer, 100, input(0x90, 60, 100));
    let second_note = send(&mut second_producer, 101, input(0x91, 61, 100));
    let first_bend = send(&mut first_producer, 102, input(0xe0, 127, 127));
    let second_bend = send(&mut second_producer, 103, input(0xe1, 127, 127));
    let mut first_pending = None;
    let mut second_pending = None;
    let Some(MixedSourceStep::Staged(first_head, first_occurrence)) =
        pump_concrete_mixed_for_source(
            &mut bridge,
            &mut first_inbox,
            &mut first_pending,
            Source::First,
        )
    else {
        panic!("first source onset must stage");
    };
    let Some(MixedSourceStep::Staged(second_head, second_occurrence)) =
        pump_concrete_mixed_for_source(
            &mut bridge,
            &mut second_inbox,
            &mut second_pending,
            Source::Second,
        )
    else {
        panic!("second source onset must stage");
    };
    assert_eq!(first_head.stamp().queue(), first_note);
    assert_eq!(second_head.stamp().queue(), second_note);
    let Some(MixedSourceStep::AwaitStage(first_head, first_raw)) = pump_concrete_mixed_for_source(
        &mut bridge,
        &mut first_inbox,
        &mut first_pending,
        Source::First,
    ) else {
        panic!("first bend keeps its source-owned place");
    };
    let Some(MixedSourceStep::AwaitStage(second_head, second_raw)) = pump_concrete_mixed_for_source(
        &mut bridge,
        &mut second_inbox,
        &mut second_pending,
        Source::Second,
    ) else {
        panic!("second bend keeps its own source-owned place");
    };
    assert_eq!(first_head.stamp().queue(), first_bend);
    assert_eq!(second_head.stamp().queue(), second_bend);
    assert_eq!(first_pending, Some((first_head, first_raw)));
    assert_eq!(second_pending, Some((second_head, second_raw)));
    let first_release = send(&mut first_producer, 104, input(0x80, 60, 0));
    let second_release = send(&mut second_producer, 105, input(0x81, 61, 0));
    for (inbox, pending, source, head, raw) in [
        (
            &mut first_inbox,
            &mut first_pending,
            Source::First,
            first_head,
            first_raw,
        ),
        (
            &mut second_inbox,
            &mut second_pending,
            Source::Second,
            second_head,
            second_raw,
        ),
    ] {
        assert_eq!(
            pump_concrete_mixed_for_source(&mut bridge, inbox, pending, source),
            Some(MixedSourceStep::AwaitStage(head, raw)),
            "a selected older stage head prevents a sound-path split"
        );
    }
    let first_onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(first_onset.occurrence, first_occurrence);
    assert!(first_onset.accepted());
    let Some(MixedSourceStep::Staged(retried, first_bend_occurrence)) =
        pump_concrete_mixed_for_source(
            &mut bridge,
            &mut first_inbox,
            &mut first_pending,
            Source::First,
        )
    else {
        panic!("first bend must take its freed stage place");
    };
    assert_eq!(retried, first_head);
    let second_onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(second_onset.occurrence, second_occurrence);
    assert!(second_onset.accepted());
    let Some(MixedSourceStep::Staged(retried, second_bend_occurrence)) =
        pump_concrete_mixed_for_source(
            &mut bridge,
            &mut second_inbox,
            &mut second_pending,
            Source::Second,
        )
    else {
        panic!("second bend must take its freed stage place");
    };
    assert_eq!(retried, second_head);
    assert!(first_pending.is_none() && second_pending.is_none());
    assert_eq!(bridge.pending_source_bends, [None, None]);
    let Some(MixedSourceStep::Staged(first_key_up, first_released)) =
        pump_concrete_mixed_for_source(
            &mut bridge,
            &mut first_inbox,
            &mut first_pending,
            Source::First,
        )
    else {
        panic!("first protected key-up must stage");
    };
    let Some(MixedSourceStep::Staged(second_key_up, second_released)) =
        pump_concrete_mixed_for_source(
            &mut bridge,
            &mut second_inbox,
            &mut second_pending,
            Source::Second,
        )
    else {
        panic!("second protected key-up must stage");
    };
    assert_eq!(first_key_up.stamp().queue(), first_release);
    assert_eq!(second_key_up.stamp().queue(), second_release);
    assert_eq!(
        (first_released, second_released),
        (first_occurrence, second_occurrence)
    );
    let first_result = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    let second_result = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(
        (first_result.occurrence, first_result.handoff.raw),
        (first_bend_occurrence, first_raw.raw)
    );
    assert_eq!(
        (second_result.occurrence, second_result.handoff.raw),
        (second_bend_occurrence, second_raw.raw)
    );
    for (result, handle) in [
        (first_result, first_onset.handle),
        (second_result, second_onset.handle),
    ] {
        let MixedIngressOutcome::Bend(Ok(written)) = result.outcome else {
            panic!("each source bend must reach mixed audio");
        };
        assert_eq!(written.written().collect::<Vec<_>>(), vec![handle]);
    }
    let first_key_up_result = bridge.service(&mut control, &mut audio).unwrap();
    assert!(
        bridge.service(&mut control, &mut audio).is_none(),
        "the later key-up waits for the first source's frontier"
    );
    let (_, first_frontier) = first_producer
        .submit_owned(InputObservation::Frontier {
            tick: InputTick::new(106),
        })
        .unwrap()
        .parts();
    let Some(MixedSourceStep::Frontier(frontier)) = pump_concrete_mixed_for_source(
        &mut bridge,
        &mut first_inbox,
        &mut first_pending,
        Source::First,
    ) else {
        panic!("the first source must close the second release's time");
    };
    assert_eq!(frontier.stamp().queue(), first_frontier);
    let second_key_up_result = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(
        first_key_up_result.handoff.link,
        Some(first_onset.handoff.raw)
    );
    assert_eq!(
        second_key_up_result.handoff.link,
        Some(second_onset.handoff.raw)
    );
    assert!(first_inbox.close(first_producer).is_ok());
    assert!(second_inbox.close(second_producer).is_ok());
    let (teardown, raw, _) = bridge.tear_down(control, audio);
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn a_serviceable_stage_head_keeps_bend_sound_independent_of_younger_arrival() {
    fn run(younger_already_queued: bool) -> (Vec<(SampleTime, Cents)>, Vec<u64>) {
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
        let observations = [
            (100, input(0xb0, 64, 127)),
            (101, input(0x90, 60, 100)),
            (102, input(0xe0, 127, 127)),
            (103, input(0x80, 60, 0)),
            (104, input(0xb0, 64, 0)),
        ];
        let offer = |producer: &mut SourceProducer, (at, input)| {
            producer
                .submit_owned(InputObservation::Message {
                    tick: InputTick::new(at),
                    arrival: SampleTime::new(at),
                    input,
                })
                .unwrap()
                .parts()
                .1
        };
        for observation in observations
            .iter()
            .take(if younger_already_queued { 5 } else { 3 })
        {
            let queue = offer(&mut producer, *observation);
            assert_eq!(queue.serial(), observation.0 - 99);
        }
        bridge.frontier(Source::Second, 105);
        let mut pending = None;
        let Some(MixedSourceStep::Staged(_, down_id)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("pedal-down must stage");
        };
        let Some(MixedSourceStep::Staged(_, note_id)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("note-on must stage");
        };
        let Some(MixedSourceStep::AwaitStage(bend_head, bend_raw)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("a selectable older pedal-down must keep the bend pending");
        };
        assert_eq!(bend_head.stamp().queue().serial(), 3);
        let issued_before_retry = bridge.raw_issued.len();
        if younger_already_queued {
            assert_eq!(
                pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending),
                Some(MixedSourceStep::AwaitStage(bend_head, bend_raw))
            );
        }
        assert_eq!(bridge.raw_issued.len(), issued_before_retry);
        let down = bridge
            .service_pedal(&mut control, &mut audio)
            .unwrap()
            .unwrap();
        assert_eq!(down.occurrence, down_id);
        if !younger_already_queued {
            for observation in observations.iter().skip(3) {
                let queue = offer(&mut producer, *observation);
                assert_eq!(queue.serial(), observation.0 - 99);
            }
        }
        let Some(MixedSourceStep::Staged(retried, bend_id)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("the bend must take the older head's freed place");
        };
        assert_eq!(retried, bend_head);
        assert_eq!(bridge.raw_issued.len(), issued_before_retry);
        assert!(pending.is_none());
        for serial in 4..=5 {
            let Some(MixedSourceStep::Staged(head, _)) =
                pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
            else {
                panic!("protected younger edges must stage behind the bend");
            };
            assert_eq!(head.stamp().queue().serial(), serial);
        }
        assert!(inbox.close(producer).is_ok());
        let onset = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(onset.occurrence, note_id);
        assert!(onset.accepted());
        let bend = bridge
            .service_bend(&mut control, &mut audio)
            .unwrap()
            .unwrap();
        assert_eq!((bend.occurrence, bend.handoff.raw), (bend_id, bend_raw.raw));
        let MixedIngressOutcome::Bend(Ok(written)) = bend.outcome else {
            panic!("the selected bend must write the note");
        };
        assert_eq!(written.written().collect::<Vec<_>>(), vec![onset.handle]);
        let release = bridge.service(&mut control, &mut audio).unwrap();
        assert_eq!(release.occurrence, note_id);
        assert_eq!(release.handoff.link, Some(onset.handoff.raw));
        let lift = bridge
            .service_pedal(&mut control, &mut audio)
            .unwrap()
            .unwrap();
        assert_eq!(lift.paired_down_raw, Some(down.handoff.raw));
        assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
        let bends = queued_bends(&audio);
        assert_eq!(
            bends,
            vec![(SampleTime::new(102), Cents::new(200.0).unwrap())]
        );
        let (teardown, raw, _ended) = bridge.tear_down(control, audio);
        let ids = teardown
            .raw_issued
            .iter()
            .filter_map(|(source, id, _)| (*source == Source::First).then_some(id.serial()))
            .collect();
        let issued = teardown.raw_issued.clone();
        assert_eq!(
            settle_raw_by_cancellation(raw, &issued).bridge.len(),
            issued.len()
        );
        (bends, ids)
    }

    assert_eq!(run(true), run(false));
}

#[test]
fn a_selected_peer_head_keeps_a_full_stage_bend_until_its_older_note_can_drain() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let raw = [raw_source_with_cells(0, 32), raw_source_with_cells(1, 32)];
    let generation = raw[0].generation;
    let clock = raw[0].input.clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generation, InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = RawStageBridge::with_raw(2, raw);
    let peer_bend = bridge
        .offer(Source::Second, 99, input(0xe1, 0, 64))
        .unwrap();
    bridge.frontier(Source::Second, 103);
    for (index, (at, input)) in [
        (100, input(0x90, 60, 100)),
        (101, input(0xe0, 127, 127)),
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
    let mut pending = None;
    let Some(MixedSourceStep::Staged(_, note_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the first source note must reserve its key-up place");
    };
    assert_eq!(
        bridge.stage.peek_next().map(|(source, _)| source),
        Some(Source::Second)
    );
    let Some(MixedSourceStep::AwaitStage(bend_head, bend_raw)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the selected peer head must prevent an early bend split");
    };
    let issued_before_retry = bridge.raw_issued.len();
    let peer = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(peer.occurrence, peer_bend);
    assert_eq!(
        bridge.stage.peek_next().map(|(source, _)| source),
        Some(Source::First)
    );
    assert_eq!(
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending),
        Some(MixedSourceStep::AwaitStage(bend_head, bend_raw))
    );
    assert_eq!(bridge.raw_issued.len(), issued_before_retry);
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(onset.occurrence, note_id);
    assert!(onset.accepted());
    let Some(MixedSourceStep::Staged(retried, bend_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the bend must take its note's freed stage place");
    };
    assert_eq!(retried, bend_head);
    assert_eq!(bridge.raw_issued.len(), issued_before_retry);
    assert!(pending.is_none());
    let Some(MixedSourceStep::Staged(_, released_id)) =
        pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
    else {
        panic!("the younger key-up must redeem its reserved place");
    };
    assert_eq!(released_id, note_id);
    let bend = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!((bend.occurrence, bend.handoff.raw), (bend_id, bend_raw.raw));
    let MixedIngressOutcome::Bend(Ok(written)) = bend.outcome else {
        panic!("the selected bend must write the note");
    };
    assert_eq!(written.written().collect::<Vec<_>>(), vec![onset.handle]);
    let release = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(release.handoff.link, Some(onset.handoff.raw));
    assert_eq!(
        queued_bends(&audio),
        vec![(SampleTime::new(101), Cents::new(200.0).unwrap())]
    );
    assert!(inbox.close(producer).is_ok());
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn six_channels_keep_bend_scope_places_with_a_five_place_command_ring() {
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
    assert_eq!(control.ingress_capacity.as_usize(), 5);
    assert_eq!(control.bend_scopes.len(), 32);
    let (owner, generations) = ledger_tests::bridge_serial_owner_with_first_limits(
        256,
        InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
        InputCapacity::new(64).unwrap(),
    );
    let clock = owner.input(generations[0]).unwrap().clock().unwrap();
    let (mut producer, mut inbox) =
        SourceInbox::prepare(generations[0], InputCaptureHalt::detached_for_test(), clock);
    let mut bridge = RawStageBridge::with_raw(2, SerialRaw { owner, generations });
    bridge.frontier(Source::Second, 200);
    let mut issued = Vec::new();
    for (at, original) in (100..106)
        .zip(1..=6)
        .map(|(at, channel)| (at, input(0xe0 + channel - 1, 127, 127)))
        .chain([(106, input(0xe0, 0, 64))])
    {
        let (_, queue) = producer
            .submit_owned(InputObservation::Message {
                tick: InputTick::new(at),
                arrival: SampleTime::new(at),
                input: original,
            })
            .unwrap()
            .parts();
        let mut pending = None;
        let Some(MixedSourceStep::Staged(head, occurrence)) =
            pump_concrete_mixed(&mut bridge, &mut inbox, &mut pending)
        else {
            panic!("a bend from an admitted source must take its stage place");
        };
        assert_eq!(head.stamp().queue(), queue);
        let result = bridge
            .service_bend(&mut control, &mut audio)
            .unwrap()
            .unwrap();
        assert_eq!(result.occurrence, occurrence);
        assert_eq!(result.handoff.original, original);
        assert!(matches!(result.outcome, MixedIngressOutcome::Bend(Ok(_))));
        issued.push(result.handoff.raw);
    }
    assert_eq!(issued.len(), 7);
    assert_eq!(control.bend_scopes.iter().flatten().count(), 5);
    for channel in 1..=6 {
        let scope = MixedLiveScope::new(
            MixedLiveSource::new(1),
            MidiChannel::new(channel).expect("valid channel"),
        );
        assert_eq!(
            audio.occurrences.bend_of(scope),
            if channel == 1 {
                Cents::ZERO
            } else {
                Cents::new(200.0).unwrap()
            }
        );
    }
    assert!(inbox.close(producer).is_ok());
    let (teardown, mut raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unoffered.is_empty() && teardown.reservations.is_empty());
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
    for raw_id in issued {
        let receipt = delivered
            .iter()
            .find(|receipt| receipt.id == raw_id)
            .unwrap();
        assert!(matches!(
            &receipt.outcome,
            InputOutcome::Delivered(SessionSourceOutcome::Published(record))
                if record.capture == crate::recording::notes::CaptureDisposition::Recorded
        ));
    }
}

//! Sustain pedals, key-ups and refused presses.
use super::*;

#[test]
fn raw_pedal_lift_redeems_its_stage_place_behind_sustained_note() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(3);
    let down_id = bridge
        .offer(Source::First, 100, input(0xb0, 64, 127))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
    bridge.frontier(Source::Second, 105);
    let selected = bridge.stage.peek_next();
    assert!(bridge.service(&mut control, &mut audio).is_none());
    assert_eq!(bridge.stage.peek_next(), selected);
    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, down_id);
    assert_eq!(down.handoff.link, None);
    assert!(
        matches!(down.outcome, Some(MixedIngressOutcome::PedalDown(Ok(_)))),
        "unexpected pedal-down result: {:?}",
        down.outcome
    );
    assert_eq!(bridge.stage.pressure(Source::First), (0, 1));

    let note_id = bridge
        .offer(Source::First, 101, input(0x90, 60, 100))
        .unwrap();
    assert_eq!(
        bridge.offer(Source::First, 102, input(0x80, 60, 0)),
        Ok(note_id)
    );
    let lift_id = bridge
        .offer(Source::First, 103, input(0xb0, 64, 0))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (3, 0));
    assert!(bridge.pedal_downs.is_empty());
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(onset.occurrence, note_id);
    assert!(onset.accepted());
    let key_up = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(key_up.occurrence, note_id);
    assert_eq!(
        key_up.disposition,
        MixedDisposition::Result(MixedIngressOutcome::Sustained(onset.handle))
    );
    let lift = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(lift.occurrence, lift_id);
    assert_eq!(lift.handoff.link, None);
    assert_eq!(lift.paired_down_raw, Some(down.handoff.raw));
    let Some(MixedIngressOutcome::Lift(Ok(lifted))) = lift.outcome else {
        panic!("the selected lift must retire the sustained note");
    };
    assert_eq!(lifted.retired().collect::<Vec<_>>(), vec![onset.handle]);
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));

    let (teardown, raw, ended) = bridge.tear_down(control, audio);
    assert!(
        teardown.unoffered.is_empty()
            && teardown.reservations.is_empty()
            && teardown.pedal_lifts.is_empty()
    );
    assert_eq!(ended.ingress.holds_outstanding, EventCount::measured(0));
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn one_raw_stage_orders_pedal_note_bend_release_and_lift() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(5);
    let down_id = bridge
        .offer(Source::First, 100, input(0xb0, 64, 127))
        .unwrap();
    let note_id = bridge
        .offer(Source::First, 101, input(0x90, 60, 100))
        .unwrap();
    let bend_id = bridge
        .offer(Source::First, 102, input(0xe0, 127, 127))
        .unwrap();
    assert_eq!(
        bridge.offer(Source::First, 103, input(0x80, 60, 0)),
        Ok(note_id)
    );
    let lift_id = bridge
        .offer(Source::First, 104, input(0xb0, 64, 0))
        .unwrap();
    bridge.frontier(Source::Second, 105);
    assert_eq!(bridge.stage.pressure(Source::First), (5, 0));
    let selected = bridge.stage.peek_next();
    assert_eq!(bridge.service_bend(&mut control, &mut audio), Ok(None));
    assert!(bridge.service(&mut control, &mut audio).is_none());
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
    let onset = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(onset.occurrence, note_id);
    assert!(onset.accepted());
    let mut pressed = 0;
    while control.ingress_room() > 0 {
        let id = u64::try_from(1000 + pressed).unwrap();
        let peer = MixedLiveScope::new(MixedLiveSource::new(id), MidiChannel::CH1);
        assert!(matches!(
            control
                .submit_pedal(MixedIngressOriginId(id), peer, SampleTime::new(102), true)
                .unwrap(),
            MixedPedalSubmitted::Command(..)
        ));
        pressed += 1;
    }
    let selected_bend = bridge.stage.peek_next();
    let before = control.last_ingress_id;
    assert_eq!(
        bridge.service_bend(&mut control, &mut audio),
        Err(MixedBendSubmitError::Full)
    );
    assert_eq!(bridge.stage.peek_next(), selected_bend);
    assert_eq!(bridge.handoffs.len(), 3);
    assert_eq!(control.last_ingress_id, before);
    audio.service_test_ingress_queue();
    for _ in 0..pressed {
        assert!(matches!(
            control.collect_ingress_result().unwrap().outcome,
            MixedIngressOutcome::PedalDown(Ok(_))
        ));
    }
    let bend = bridge
        .service_bend(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(bend.occurrence, bend_id);
    assert_eq!(bend.handoff.original, input(0xe0, 127, 127));
    let MixedIngressOutcome::Bend(Ok(written)) = bend.outcome else {
        panic!("the selected bend must write the held note");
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
    assert_eq!(lift.occurrence, lift_id);
    assert_eq!(lift.paired_down_raw, Some(down.handoff.raw));
    let Some(MixedIngressOutcome::Lift(Ok(retired))) = lift.outcome else {
        panic!("the selected lift must retire the sustained note");
    };
    assert_eq!(retired.retired().collect::<Vec<_>>(), vec![onset.handle]);
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));

    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unoffered.is_empty() && teardown.pedal_lifts.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn raw_pedal_down_full_keeps_its_head_and_staged_lift_for_retry() {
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
    let filler_scope = MixedLiveScope::new(MixedLiveSource::new(999), MidiChannel::CH1);
    assert!(matches!(
        control
            .submit_pedal(
                MixedIngressOriginId(90),
                filler_scope,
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
    let (filler, filler_request) = control
        .submit_bend(
            MixedIngressOriginId(91),
            filler_scope,
            SampleTime::new(91),
            crate::quantities::Cents::ZERO,
        )
        .unwrap();
    assert_eq!(control.ingress_room(), 1);

    let mut bridge = RawStageBridge::new(2);
    let down_id = bridge
        .offer(Source::First, 100, input(0xb0, 64, 127))
        .unwrap();
    let lift_id = bridge
        .offer(Source::First, 101, input(0xb0, 64, 0))
        .unwrap();
    bridge.frontier(Source::Second, 102);
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
    let selected = bridge.stage.peek_next();
    assert_eq!(selected.unwrap().1.occurrence, down_id);
    assert_eq!(control.last_ingress_id, Some(filler));
    assert_eq!(
        bridge.service_pedal(&mut control, &mut audio),
        Err(MixedPedalSubmitError::Full)
    );
    assert_eq!(bridge.stage.peek_next(), selected);
    assert_eq!(bridge.handoffs.len(), 2);
    assert_eq!(control.last_ingress_id, Some(filler));

    audio.service_test_ingress_queue();
    let drained = control.collect_ingress_result().unwrap();
    assert_eq!((drained.id, drained.request), (filler, filler_request));
    assert!(matches!(drained.outcome, MixedIngressOutcome::Bend(Ok(_))));
    assert_eq!(control.ingress_room(), 2);
    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, down_id);
    assert!(matches!(
        down.outcome,
        Some(MixedIngressOutcome::PedalDown(Ok(_)))
    ));
    let lift = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(lift.occurrence, lift_id);
    assert_eq!(lift.paired_down_raw, Some(down.handoff.raw));
    assert!(matches!(
        lift.outcome,
        Some(MixedIngressOutcome::Lift(Ok(_)))
    ));
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));

    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(
        teardown.unoffered.is_empty()
            && teardown.reservations.is_empty()
            && teardown.pedal_lifts.is_empty()
    );
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn repeated_raw_pedal_down_uses_one_cell_without_another_lift_reservation() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(2);
    let first = bridge
        .offer(Source::First, 100, input(0xb0, 64, 127))
        .unwrap();
    bridge.frontier(Source::Second, 104);
    let down = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(down.occurrence, first);
    assert!(matches!(
        down.outcome,
        Some(MixedIngressOutcome::PedalDown(Ok(_)))
    ));

    let repeated = bridge
        .offer(Source::First, 101, input(0xb0, 64, 127))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
    let lift = bridge
        .offer(Source::First, 102, input(0xb0, 64, 0))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (2, 0));
    let duplicate = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!((duplicate.occurrence, duplicate.outcome), (repeated, None));
    let lifted = bridge
        .service_pedal(&mut control, &mut audio)
        .unwrap()
        .unwrap();
    assert_eq!(lifted.occurrence, lift);
    assert_eq!(lifted.paired_down_raw, Some(down.handoff.raw));
    assert!(matches!(
        lifted.outcome,
        Some(MixedIngressOutcome::Lift(Ok(_)))
    ));
    assert_eq!(bridge.stage.pressure(Source::First), (0, 0));
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.pedal_lifts.is_empty() && teardown.unoffered.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn stage_refused_raw_pedal_down_links_repeated_down_and_lift_without_commands() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(1),
        EventCount::measured(1),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(2);
    let note = bridge
        .offer(Source::First, 100, input(0x90, 60, 100))
        .unwrap();
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
    let Err(BridgeRefused::Lane {
        handoff: down,
        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
    }) = bridge.offer(Source::First, 101, input(0xb0, 64, 127))
    else {
        panic!("a full stage splits the raw pedal-down");
    };
    assert_eq!(down.link, None);
    assert_eq!(bridge.unstaged_pedal_downs.len(), 1);
    for (at, original) in [(102, input(0xb0, 64, 127)), (103, input(0xb0, 64, 0))] {
        let Err(BridgeRefused::Lane {
            handoff,
            reason: LaneRefusal::UnstagedPedal { down_raw },
        }) = bridge.offer(Source::First, at, original)
        else {
            panic!("later raw pedal edges keep the split down's identity");
        };
        assert_eq!(
            (handoff.original, handoff.at, handoff.link),
            (original, SampleTime::new(at), None)
        );
        assert_eq!(down_raw, down.raw);
    }
    assert!(bridge.unstaged_pedal_downs.is_empty());
    assert_eq!(bridge.stage.pressure(Source::First), (1, 1));
    assert_eq!(
        bridge.offer(Source::First, 104, input(0x80, 60, 0)),
        Ok(note)
    );
    bridge.frontier(Source::Second, 105);
    assert!(bridge.service(&mut control, &mut audio).unwrap().accepted());
    assert!(bridge.service(&mut control, &mut audio).unwrap().accepted());
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unstaged_pedals.is_empty() && teardown.pedal_lifts.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn notes_after_a_stage_refused_pedal_down_retire_without_mixed_sustain() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(2),
        EventCount::measured(2),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut bridge = RawStageBridge::new(2);
    let first = bridge
        .offer(Source::First, 100, input(0x90, 60, 100))
        .unwrap();
    let Err(BridgeRefused::Lane {
        handoff: down,
        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
    }) = bridge.offer(Source::First, 101, input(0xb0, 64, 127))
    else {
        panic!("the raw pedal-down must split at a full stage");
    };
    assert_eq!(
        bridge.offer(Source::First, 102, input(0x80, 60, 0)),
        Ok(first)
    );
    bridge.frontier(Source::Second, 106);
    assert!(bridge.service(&mut control, &mut audio).unwrap().accepted());
    assert!(bridge.service(&mut control, &mut audio).unwrap().accepted());

    let later = bridge
        .offer(Source::First, 103, input(0x90, 61, 100))
        .unwrap();
    assert_eq!(
        bridge.offer(Source::First, 104, input(0x80, 61, 0)),
        Ok(later)
    );
    assert!(bridge.service(&mut control, &mut audio).unwrap().accepted());
    let later_release = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(later_release.occurrence, later);
    assert!(
        later_release.accepted(),
        "mixed has no pedal-down to sustain it"
    );
    let Err(BridgeRefused::Lane {
        handoff: lift,
        reason: LaneRefusal::UnstagedPedal { down_raw },
    }) = bridge.offer(Source::First, 105, input(0xb0, 64, 0))
    else {
        panic!("the raw lift closes the earlier stage split");
    };
    assert_eq!((down_raw, lift.link), (down.raw, None));
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.unstaged_pedals.is_empty() && teardown.pedal_lifts.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn source_and_channel_scopes_keep_independent_live_pedals() {
    let (prepared, candidate) = history_tests::one_shot_with_live(
        true,
        crate::quantities::HeldNoteCount::measured(3),
        EventCount::measured(3),
    );
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let note = input(0x90, 60, 100);
    let first_scope = source_scope(Source::First, note);
    let second_scope = source_scope(Source::Second, note);
    assert_ne!(first_scope, second_scope);
    assert_ne!(
        first_scope,
        source_scope(Source::First, input(0x91, 60, 100))
    );
    let pedal = control
        .submit_pedal(
            MixedIngressOriginId(90),
            first_scope,
            SampleTime::new(90),
            true,
        )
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
    let first = bridge.offer(Source::First, 100, note).unwrap();
    let other_channel = bridge
        .offer(Source::First, 101, input(0x91, 61, 100))
        .unwrap();
    let second = bridge.offer(Source::Second, 102, note).unwrap();
    assert_eq!(
        bridge.offer(Source::First, 110, input(0x80, 60, 0)),
        Ok(first)
    );
    assert_eq!(
        bridge.offer(Source::First, 111, input(0x81, 61, 0)),
        Ok(other_channel)
    );
    assert_eq!(
        bridge.offer(Source::Second, 112, input(0x80, 60, 0)),
        Ok(second)
    );
    bridge.frontier(Source::First, 113);
    let first_on = bridge.service(&mut control, &mut audio).unwrap();
    let other_on = bridge.service(&mut control, &mut audio).unwrap();
    let second_on = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(
        (
            first_on.occurrence,
            other_on.occurrence,
            second_on.occurrence
        ),
        (first, other_channel, second)
    );
    assert!(first_on.accepted() && other_on.accepted() && second_on.accepted());
    assert_ne!(first_on.handle, second_on.handle);
    let first_off = bridge.service(&mut control, &mut audio).unwrap();
    let other_off = bridge.service(&mut control, &mut audio).unwrap();
    let second_off = bridge.service(&mut control, &mut audio).unwrap();
    assert_eq!(
        (
            first_off.occurrence,
            other_off.occurrence,
            second_off.occurrence
        ),
        (first, other_channel, second)
    );
    assert_eq!(first_off.handle, first_on.handle);
    assert_eq!(other_off.handle, other_on.handle);
    assert_eq!(second_off.handle, second_on.handle);
    assert_eq!(
        first_off.disposition,
        MixedDisposition::Result(MixedIngressOutcome::Sustained(first_on.handle))
    );
    assert!(other_off.accepted() && second_off.accepted());
    assert!(bridge.stage.peek_next().is_none());

    let (teardown, raw, ended) = bridge.tear_down(control, audio);
    assert_eq!(ended.ingress.holds_outstanding, EventCount::measured(1));
    assert!(teardown.unoffered.is_empty() && teardown.reservations.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

#[test]
fn in_flight_full_keeps_the_source_head_for_retry() {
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
    let _prior = control
        .submit_onset(
            MixedIngressOriginId(1),
            super::super::TEST_SCOPE,
            SampleTime::new(100),
            crate::quantities::MidiNote::new(60).unwrap(),
            crate::quantities::Velocity::FULL,
        )
        .unwrap();
    assert_eq!(control.ingress_outstanding.as_usize(), 1);
    assert_eq!(control.ingress_room(), 1);
    let mut bridge = RawStageBridge::new(4);
    bridge.frontier(Source::Second, 200);
    let waiting = bridge
        .offer(Source::First, 101, input(0x90, 61, 100))
        .unwrap();
    let selected = bridge.stage.peek_next();
    let handoff = bridge.handoffs[0].2;
    let command = control.last_ingress_id;
    assert_eq!(
        bridge.service_onset_or_refuse_full(&mut control, &mut audio, super::super::TEST_SCOPE),
        Err(MixedOnsetSubmitError::Full)
    );
    assert_eq!(bridge.stage.peek_next(), selected);
    assert_eq!(bridge.handoffs[0].2, handoff);
    assert_eq!(control.last_ingress_id, command);
    assert!(bridge.refused_onsets.is_empty());
    audio.service_test_ingress_queue();
    let prior = control.collect_ingress_result().unwrap();
    assert!(matches!(prior.outcome, MixedIngressOutcome::Onset(Ok(_))));
    assert_eq!(control.ingress_room(), 2);
    let retried = bridge
        .service_onset_or_refuse_full(&mut control, &mut audio, super::super::TEST_SCOPE)
        .unwrap()
        .unwrap();
    let OnsetDecision::Admitted(retried) = retried else {
        panic!("draining the earlier command restores onset room");
    };
    assert_eq!(retried.occurrence, waiting);
    assert_eq!(retried.handoff, handoff);
    assert!(bridge.refused_onsets.is_empty());
    let (teardown, raw, _ended) = bridge.tear_down(control, audio);
    assert!(teardown.refused_onsets.is_empty());
    let issued = teardown.raw_issued.clone();
    assert_eq!(
        settle_raw_by_cancellation(raw, &issued).bridge.len(),
        issued.len()
    );
}

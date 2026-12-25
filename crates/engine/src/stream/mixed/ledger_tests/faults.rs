//! Terminal faults and command order.
use super::*;

#[test]
fn out_of_order_mixed_command_silences_the_complete_callback() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let invalid = super::super::MixedIngressCommand {
        owner: control.ingress_owner,
        id: MixedIngressCommandId(2),
        request: MixedIngressRequest::Panic {
            origin: MixedIngressOriginId(1),
            at: SampleTime::new(140),
        },
        bend_credits: super::super::MixedIngressQueueCount::NONE,
    };
    let invalid_id = invalid.id;
    assert!(control.ingress_commands.0.try_push(invalid).is_ok());
    let mut first = [1.0_f32; 256];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut first, 256, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressCommandOrder)
    );
    assert!(first.iter().all(|sample| *sample == 0.0));
    assert_eq!(
        audio
            .invalid_ingress_command
            .as_ref()
            .map(|packet| packet.id),
        Some(invalid_id)
    );
    assert_eq!(audio.last_served_ingress_id, None);
    assert!(
        control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(
        control.submit_onset(
            MixedIngressOriginId(2),
            super::super::TEST_SCOPE,
            SampleTime::new(141),
            MidiNote::new(61).unwrap(),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::Halted)
    );
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Halted)
    );
    let mut later = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut later, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::Faulted)
    );
    assert!(later.iter().all(|sample| *sample == 0.0));
    assert!(audio.audio.renderer.diagnostics().needs_reprepare());
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("invalid command must end the mixed owner");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(
        ended
            .ingress
            .invalid_command
            .as_ref()
            .map(|packet| packet.id),
        Some(invalid_id)
    );
    assert_eq!(ended.ingress.last_served_id, None);
}

#[test]
fn foreign_mixed_command_with_the_expected_id_faults_before_audio_mutation() {
    let (prepared_a, candidate_a) = history_tests::one_shot_with_boundary_on(true);
    let (mut control_a, mut audio_a) = prepared_a
        .arm_one_shot(candidate_a, &history_tests::mixed_profile())
        .unwrap();
    let (prepared_b, candidate_b) = history_tests::one_shot_with_boundary_on(true);
    let (mut control_b, mut audio_b) = prepared_b
        .arm_one_shot(candidate_b, &history_tests::mixed_profile())
        .unwrap();
    let onset = |control: &mut MixedOneShotControl| {
        control
            .submit_onset(
                MixedIngressOriginId(1),
                super::super::TEST_SCOPE,
                SampleTime::new(140),
                MidiNote::new(60).unwrap(),
                Velocity::FULL,
            )
            .unwrap()
    };
    let (id_a, request_a) = onset(&mut control_a);
    let (id_b, request_b) = onset(&mut control_b);
    assert_eq!((id_a, request_a), (id_b, request_b));
    assert_ne!(control_a.ingress_owner, control_b.ingress_owner);
    let foreign = audio_a.ingress_commands.0.try_pop().unwrap();
    let own = audio_b.ingress_commands.0.try_pop().unwrap();
    assert_eq!((foreign.id, foreign.request), (own.id, own.request));
    let foreign_fields = (foreign.owner, foreign.id, foreign.request);
    assert!(control_b.ingress_commands.0.try_push(foreign).is_ok());

    let mut output = [1.0_f32; 256];
    assert_eq!(
        audio_b.render_private(AudioBlockMut::new(&mut output, 256, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressCommandOrder)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    assert_eq!(
        audio_b.invalid_ingress_command.as_ref().map(|packet| (
            packet.owner,
            packet.id,
            packet.request
        )),
        Some(foreign_fields)
    );
    assert_eq!(audio_b.last_served_ingress_id, None);
    assert!(audio_b.occurrences.occupied().is_empty());
    assert_eq!(audio_b.test_ingress.holds_outstanding(), EventCount::NONE);
    let MixedCollection::Ended(ended) = control_b.collect(audio_b).unwrap() else {
        panic!("foreign command must end the mixed owner");
    };
    assert_eq!(
        ended
            .ingress
            .invalid_command
            .map(|packet| (packet.owner, packet.id, packet.request)),
        Some(foreign_fields)
    );
}

#[test]
fn duplicate_mixed_command_cannot_release_a_live_occurrence() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let (id, onset) = control
        .submit_onset(
            origin,
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = onset else {
        panic!("onset request");
    };
    let invalid = super::super::MixedIngressCommand {
        owner: control.ingress_owner,
        id,
        request: MixedIngressRequest::Release {
            origin,
            occurrence,
            at: SampleTime::new(150),
        },
        bend_credits: super::super::MixedIngressQueueCount::NONE,
    };
    assert!(control.ingress_commands.0.try_push(invalid).is_ok());
    audio.service_test_ingress_queue();
    assert_eq!(
        audio
            .invalid_ingress_command
            .as_ref()
            .map(|packet| packet.id),
        Some(id)
    );
    assert_eq!(audio.last_served_ingress_id, Some(id));
    assert_eq!(
        audio.test_ingress.holds_outstanding(),
        EventCount::measured(1)
    );
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Halted)
    );
    assert_eq!(
        control
            .ingress_results
            .0
            .try_peek()
            .map(|result| (result.id, result.request)),
        Some((id, onset))
    );
    let mut block = [1.0_f32; 128];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut block, 64, ChannelLayout::Stereo).unwrap()),
        Err(MixedOneShotRenderError::IngressCommandOrder)
    );
    assert!(block.iter().all(|sample| *sample == 0.0));
    assert!(audio.audio.renderer.diagnostics().needs_reprepare());
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("duplicate command must end the mixed owner");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(
        ended
            .ingress
            .invalid_command
            .as_ref()
            .map(|packet| packet.id),
        Some(id)
    );
    assert_eq!(ended.ingress.last_served_id, Some(id));
    assert_eq!(ended.ingress.uncollected_results.len(), 1);
    assert_eq!(
        (
            ended.ingress.uncollected_results[0].id,
            ended.ingress.uncollected_results[0].request
        ),
        (id, onset)
    );
}

#[test]
fn terminal_command_order_fault_reports_unanswered_packets_and_reservations() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let (onset_id, onset) = control
        .submit_onset(
            origin,
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let invalid = super::super::MixedIngressCommand {
        owner: control.ingress_owner,
        id: onset_id,
        request: MixedIngressRequest::Panic {
            origin,
            at: SampleTime::new(141),
        },
        bend_credits: super::super::MixedIngressQueueCount::NONE,
    };
    assert!(control.ingress_commands.0.try_push(invalid).is_ok());
    let (panic_id, panic_request) = control.submit_panic(origin, SampleTime::new(142)).unwrap();
    let bend_credits_free = control.bend_credits_free;
    audio.service_test_ingress_queue();
    assert_eq!(
        audio
            .invalid_ingress_command
            .as_ref()
            .map(|packet| packet.id),
        Some(onset_id)
    );
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("terminal command fault must permit joined teardown");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    let report = &ended.ingress;
    let custody = report.terminal_control.as_ref().unwrap();
    assert_eq!(
        report.invalid_command.as_ref().map(|packet| packet.id),
        Some(onset_id)
    );
    assert_eq!(report.last_served_id, Some(onset_id));
    assert_eq!(
        custody.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        custody.release_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        custody.pedal_reserved,
        super::super::MixedIngressQueueCount::NONE
    );
    assert_eq!(custody.panic_inflight, Some(panic_id));
    assert_eq!(custody.bend_credits_free, bend_credits_free);
    assert_eq!(
        custody.bend_credits_return_pending,
        super::super::MixedIngressQueueCount::NONE
    );
    assert!(custody.bend_scopes.is_empty());
    assert_eq!(report.uncollected_results.len(), 1);
    assert_eq!(report.uncollected_results[0].id, onset_id);
    assert_eq!(report.uncollected_results[0].request, onset);
    assert_eq!(report.unserved_commands.len(), 1);
    assert_eq!(report.unserved_commands[0].id, panic_id);
    assert_eq!(report.unserved_commands[0].request, panic_request);
    assert!(report.pending_result.is_none());
}

#[test]
fn terminal_render_fault_collects_an_unanswered_mixed_result() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (id, request) = control
        .submit_onset(
            MixedIngressOriginId(1),
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let mut first = [0.0_f32; 128];
    audio
        .render_private(AudioBlockMut::new(&mut first, 128, ChannelLayout::Mono).unwrap())
        .unwrap();
    audio.test_fail_after_ingress_at = Some(SampleTime::new(128));
    let mut faulted = [1.0_f32; 128];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut faulted, 128, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::InjectedAfterIngress)
    );
    assert!(faulted.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("terminal render fault must permit joined teardown");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    let report = &ended.ingress;
    let custody = report.terminal_control.as_ref().unwrap();
    assert!(report.invalid_command.is_none());
    assert_eq!(
        custody.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        custody.release_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(report.uncollected_results.len(), 1);
    assert_eq!(
        (
            report.uncollected_results[0].id,
            report.uncollected_results[0].request
        ),
        (id, request)
    );
}

#[test]
fn a_lost_reserved_command_place_terminally_retains_release_custody() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, _audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let at = SampleTime::new(140);
    let (_, onset) = control
        .submit_onset(
            origin,
            super::super::TEST_SCOPE,
            at,
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = onset else {
        panic!("onset request");
    };
    let (_, down) = match control
        .submit_pedal(origin, super::super::TEST_SCOPE, at, true)
        .unwrap()
    {
        super::super::MixedPedalSubmitted::Command(id, request) => (id, request),
        super::super::MixedPedalSubmitted::Redundant => panic!("the first down is effective"),
    };
    let MixedIngressRequest::Pedal { down: true, .. } = down else {
        panic!("pedal-down request");
    };

    // Break the private queue/count invariant. The release must become an
    // outstanding unsent command, while the untouched lift keeps its place.
    fill_physical_command_ring(&mut control, origin, at);
    let last_id = control.last_ingress_id;
    assert_eq!(
        control.submit_release(origin, occurrence, at),
        Err(MixedReleaseSubmitError::PhysicalPush)
    );
    let pending_id = control.ingress_command_pending.as_ref().unwrap().id;
    assert_eq!(control.last_ingress_id, Some(pending_id));
    assert_eq!(pending_id.0, last_id.unwrap().0 + 1);
    assert!(
        control
            .occurrence_ledger
            .is_releasing(occurrence, pending_id)
    );
    assert_eq!(
        control.release_reserved,
        super::super::MixedIngressQueueCount::NONE
    );
    assert!(
        control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(
        control.submit_pedal(origin, super::super::TEST_SCOPE, at, false),
        Err(MixedPedalSubmitError::Halted)
    );
    assert_eq!(control.pedal_ledger.reserved(), 1);
    assert!(control.pedal_ledger.is_down(super::super::TEST_SCOPE));
    assert_eq!(control.last_ingress_id, Some(pending_id));

    // The accounting guard can also refuse before reaching the physical ring.
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut counted, _audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (_, onset) = counted
        .submit_onset(
            origin,
            super::super::TEST_SCOPE,
            at,
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = onset else {
        panic!("onset request");
    };
    assert!(matches!(
        counted.submit_pedal(origin, super::super::TEST_SCOPE, at, true),
        Ok(super::super::MixedPedalSubmitted::Command(..))
    ));
    counted.ingress_outstanding = counted.ingress_capacity;
    let last_id = counted.last_ingress_id;
    assert_eq!(
        counted.submit_release(origin, occurrence, at),
        Err(MixedReleaseSubmitError::ReservedPlaceUnavailable(
            occurrence
        ))
    );
    assert_eq!(
        counted.release_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert!(counted.occurrence_ledger.is_open(occurrence));
    assert_eq!(
        counted.submit_pedal(origin, super::super::TEST_SCOPE, at, false),
        Err(MixedPedalSubmitError::ReservedPlaceUnavailable)
    );
    assert_eq!(counted.pedal_ledger.reserved(), 1);
    assert!(counted.pedal_ledger.is_down(super::super::TEST_SCOPE));
    assert_eq!(counted.last_ingress_id, last_id);
}

#[test]
fn physical_pedal_press_failure_keeps_its_lift_place_and_pending_packet() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let at = SampleTime::new(140);
    fill_physical_command_ring(&mut control, origin, at);
    assert_eq!(
        control.submit_pedal(origin, super::super::TEST_SCOPE, at, true),
        Err(MixedPedalSubmitError::PhysicalPush)
    );
    let pending_id = control.ingress_command_pending.as_ref().unwrap().id;
    assert_eq!(control.last_ingress_id, Some(pending_id));
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(control.pedal_ledger.reserved(), 1);
    assert!(control.pedal_ledger.is_down(super::super::TEST_SCOPE));
    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("pedal press push failure must be terminal");
    };
    assert_eq!(
        ended.report.fault,
        Some(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert_eq!(
        ended
            .ingress
            .pending_command
            .as_ref()
            .map(|command| command.id),
        Some(pending_id)
    );
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(
        custody.pedal_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(custody.outstanding_commands.len(), 1);
}

#[test]
fn physical_pedal_lift_failure_moves_its_reserved_place_to_pending_packet() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let at = SampleTime::new(140);
    assert!(matches!(
        control.submit_pedal(origin, super::super::TEST_SCOPE, at, true),
        Ok(super::super::MixedPedalSubmitted::Command(..))
    ));
    audio.service_test_ingress_queue();
    assert!(control.collect_ingress_result().is_some());
    assert_eq!(control.pedal_ledger.reserved(), 1);
    fill_physical_command_ring(&mut control, origin, at);
    assert_eq!(
        control.submit_pedal(origin, super::super::TEST_SCOPE, at, false),
        Err(MixedPedalSubmitError::PhysicalPush)
    );
    let pending_id = control.ingress_command_pending.as_ref().unwrap().id;
    assert_eq!(control.pedal_ledger.reserved(), 0);
    assert!(!control.pedal_ledger.is_down(super::super::TEST_SCOPE));
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("pedal lift push failure must be terminal");
    };
    assert_eq!(
        ended
            .ingress
            .pending_command
            .as_ref()
            .map(|command| command.id),
        Some(pending_id)
    );
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(
        custody.pedal_reserved,
        super::super::MixedIngressQueueCount::NONE
    );
    assert_eq!(
        custody.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
}

#[test]
fn physical_panic_failure_keeps_protected_place_and_pending_packet() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let at = SampleTime::new(140);
    fill_physical_command_ring(&mut control, origin, at);
    assert_eq!(
        control.submit_panic(origin, at),
        Err(MixedPanicSubmitError::PhysicalPush)
    );
    let pending_id = control.ingress_command_pending.as_ref().unwrap().id;
    assert_eq!(control.panic_inflight, Some(pending_id));
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount::NONE
    );
    assert_eq!(control.ingress_journal.len(), 1);
    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("Panic push failure must be terminal");
    };
    assert_eq!(
        ended
            .ingress
            .pending_command
            .as_ref()
            .map(|command| command.id),
        Some(pending_id)
    );
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(custody.panic_inflight, Some(pending_id));
    assert_eq!(custody.outstanding_commands.len(), 1);
}

#[test]
fn terminal_halt_keeps_ledger_cell_when_raw_credit_settles_later() {
    let mut model = Model::new(limits(1), 2);
    let id = model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .unwrap();
    assert_eq!(model.service(ModelSource::First, true, false), id);
    model.collect_result(id).unwrap();
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 60, 0)),
        Ok(ReleaseOffer::Queued(id))
    );
    assert_eq!(model.service_release(ModelSource::First).id, id);
    model.fault(
        ModelSource::Second,
        input(0x91, 61, 100),
        TerminalReason::Order,
    );
    model.settle_fake_raw_release(id).unwrap();
    assert_eq!(model.used.tracker, 0);
    assert_eq!(model.used.ledger, 1);
    assert_eq!(model.entries.len(), 1);
}

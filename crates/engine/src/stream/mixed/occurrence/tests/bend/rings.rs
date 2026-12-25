//! Full command and result rings.
use super::*;

#[test]
fn full_command_ring_terminally_retains_bend_and_silences_audio() {
    let (mut control, mut audio) = armed_with(true, 1);
    let (writer, reader) = HeapRb::<MixedIngressCommand>::new(1).split();
    control.ingress_commands = OpaqueQueue(writer);
    audio.ingress_commands = OpaqueQueue(reader);

    let first = control
        .submit_bend(ORIGIN, scope(1, 1), SampleTime::new(100), cents(10.0))
        .unwrap();
    let free_before = control.bend_credits_free;
    assert_eq!(
        control.submit_bend(ORIGIN, scope(1, 2), SampleTime::new(101), cents(20.0)),
        Err(MixedBendSubmitError::PhysicalPush)
    );
    let pending = control.ingress_command_pending.as_ref().unwrap();
    assert_eq!(pending.id.0, first.0.0 + 1);
    assert_eq!(pending.bend_credits, control.bend_credits_per_bend);
    assert_eq!(control.last_ingress_id, Some(pending.id));
    assert_eq!(control.ingress_journal.len(), 2);
    assert_eq!(control.ingress_outstanding, MixedIngressQueueCount(2));
    assert_eq!(
        control.bend_credits_free.as_usize(),
        free_before.as_usize() - control.bend_credits_per_bend.as_usize()
    );
    let expected_free = control.bend_credits_free;
    assert!(control.scope_may_bend(scope(1, 2)));
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(super::super::super::super::MixedIngressResultCollectError::Halted)
    );
    assert_eq!(
        control.submit_bend(ORIGIN, scope(1, 3), SampleTime::new(102), cents(30.0)),
        Err(MixedBendSubmitError::Halted)
    );

    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("terminal command push must end the pair");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(
        ended.report.fault,
        Some(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert_eq!(
        ended
            .ingress
            .pending_command
            .as_ref()
            .map(|command| command.id.0),
        Some(first.0.0 + 1)
    );
    assert_eq!(ended.ingress.unserved_commands.len(), 1);
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(custody.outstanding_commands.len(), 2);
    assert_eq!(custody.bend_credits_free, expected_free);
    assert!(
        custody
            .bend_scopes
            .iter()
            .any(|cell| cell.scope == scope(1, 2) && cell.latest.0 == first.0.0 + 1)
    );
}

#[test]
fn full_command_ring_keeps_bent_onsets_release_place_and_inherited_credit() {
    let (mut control, mut audio) = armed_with(true, 1);
    let bent_scope = scope(1, 1);
    let first = control
        .submit_bend(ORIGIN, bent_scope, SampleTime::new(100), cents(10.0))
        .unwrap();
    assert_eq!(control.last_ingress_id, Some(first.0));
    audio.service_test_ingress_queue();
    assert!(control.collect_ingress_result().is_some());
    assert!(control.scope_may_bend(bent_scope));

    let (writer, reader) = HeapRb::<MixedIngressCommand>::new(1).split();
    control.ingress_commands = OpaqueQueue(writer);
    audio.ingress_commands = OpaqueQueue(reader);
    let filler = control
        .submit_bend(ORIGIN, scope(1, 2), SampleTime::new(101), cents(20.0))
        .unwrap();
    assert_eq!(control.last_ingress_id, Some(filler.0));
    let free_before = control.bend_credits_free;
    assert_eq!(
        control.submit_onset(
            ORIGIN,
            bent_scope,
            SampleTime::new(102),
            key(60),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::PhysicalPush)
    );
    let pending = control.ingress_command_pending.as_ref().unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = pending.request else {
        panic!("pending onset must keep its handle");
    };
    assert!(control.occurrence_ledger.is_open(occurrence));
    assert_eq!(control.release_reserved, MixedIngressQueueCount(1));
    assert_eq!(pending.bend_credits, MixedIngressQueueCount(1));
    assert_eq!(
        control.bend_credits_free.as_usize(),
        free_before.as_usize() - 1
    );
    assert_eq!(control.ingress_outstanding, MixedIngressQueueCount(2));
    let pending_id = pending.id;
    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("onset push failure must be terminal");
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
    assert_eq!(custody.release_reserved, MixedIngressQueueCount(1));
    assert_eq!(custody.outstanding_commands.len(), 2);
}

#[test]
fn full_command_ring_keeps_unbent_onsets_release_place_without_bend_credit() {
    let (mut control, mut audio) = armed_with(true, 1);
    let (writer, reader) = HeapRb::<MixedIngressCommand>::new(1).split();
    control.ingress_commands = OpaqueQueue(writer);
    audio.ingress_commands = OpaqueQueue(reader);
    let filler = control
        .submit_bend(ORIGIN, scope(1, 1), SampleTime::new(100), cents(10.0))
        .unwrap();
    let free_before = control.bend_credits_free;
    assert_eq!(
        control.submit_onset(
            ORIGIN,
            scope(1, 2),
            SampleTime::new(101),
            key(60),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::PhysicalPush)
    );
    let pending = control.ingress_command_pending.as_ref().unwrap();
    assert_eq!(pending.id.0, filler.0.0 + 1);
    assert_eq!(pending.bend_credits, MixedIngressQueueCount::NONE);
    assert_eq!(control.bend_credits_free, free_before);
    assert_eq!(control.release_reserved, MixedIngressQueueCount(1));
    assert_eq!(control.ingress_outstanding, MixedIngressQueueCount(2));
}

#[test]
fn full_command_ring_moves_key_up_place_to_pending_command_at_teardown() {
    let (mut control, mut audio) = armed_with(true, 1);
    let (writer, reader) = HeapRb::<MixedIngressCommand>::new(1).split();
    control.ingress_commands = OpaqueQueue(writer);
    audio.ingress_commands = OpaqueQueue(reader);
    let (onset_id, onset) = control
        .submit_onset(
            ORIGIN,
            scope(1, 1),
            SampleTime::new(100),
            key(60),
            Velocity::FULL,
        )
        .unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = onset else {
        panic!("onset owns one handle");
    };
    assert_eq!(control.release_reserved, MixedIngressQueueCount(1));
    assert_eq!(
        control.submit_release(ORIGIN, occurrence, SampleTime::new(101)),
        Err(MixedReleaseSubmitError::PhysicalPush)
    );
    let pending_id = control.ingress_command_pending.as_ref().unwrap().id;
    assert_eq!(pending_id.0, onset_id.0 + 1);
    assert!(
        control
            .occurrence_ledger
            .is_releasing(occurrence, pending_id)
    );
    assert_eq!(control.release_reserved, MixedIngressQueueCount::NONE);
    assert_eq!(control.ingress_outstanding, MixedIngressQueueCount(2));
    assert_eq!(control.ingress_journal.len(), 2);

    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("key-up push failure must be terminal");
    };
    assert_eq!(
        ended
            .ingress
            .pending_command
            .as_ref()
            .map(|command| command.id),
        Some(pending_id)
    );
    assert_eq!(ended.ingress.unserved_commands.len(), 1);
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(custody.release_reserved, MixedIngressQueueCount::NONE);
    assert_eq!(custody.ingress_outstanding, MixedIngressQueueCount(2));
    assert_eq!(custody.outstanding_commands.len(), 2);
}

#[test]
fn full_result_ring_terminally_retains_bends_and_unserved_commands() {
    let (mut control, mut audio) = armed_with(true, 1);
    // Deliberately make the physical result ring smaller than the arm-time
    // reservation to exercise the otherwise unreachable failed-push path.
    let (writer, reader) = HeapRb::<MixedIngressResult>::new(1).split();
    control.ingress_results = OpaqueQueue(reader);
    audio.ingress_results = OpaqueQueue(writer);

    let selected_scope = scope(1, 1);
    let mut submitted = Vec::new();
    for (at, value) in [(100, 10.0), (101, 20.0), (102, 0.0)] {
        submitted.push(
            control
                .submit_bend(ORIGIN, selected_scope, SampleTime::new(at), cents(value))
                .expect("all three bends have reserved command places"),
        );
    }

    audio.service_test_ingress_queue();
    assert_eq!(audio.last_served_ingress_id, Some(submitted[1].0));
    let pending = audio
        .ingress_result_pending
        .as_ref()
        .expect("second result has one owner");
    assert_eq!((pending.id, pending.request), submitted[1]);
    assert!(
        matches!(pending.outcome, MixedIngressOutcome::Bend(Ok(bent)) if bent.executed_at() == SampleTime::new(101))
    );
    assert_eq!(
        audio
            .ingress_commands
            .0
            .try_peek()
            .map(|command| (command.id, command.request)),
        Some(submitted[2])
    );

    assert!(audio.ingress_halt.load(Ordering::Acquire));
    audio.service_test_ingress_queue();
    assert_eq!(audio.last_served_ingress_id, Some(submitted[1].0));
    assert_eq!(
        audio
            .ingress_result_pending
            .as_ref()
            .map(|result| (result.id, result.request)),
        Some(submitted[1])
    );
    assert_eq!(
        audio
            .ingress_commands
            .0
            .try_peek()
            .map(|command| (command.id, command.request)),
        Some(submitted[2])
    );

    let mut observing = [1.0_f32; 128];
    assert_eq!(
        audio
            .render_private(AudioBlockMut::new(&mut observing, 64, ChannelLayout::Stereo).unwrap()),
        Err(MixedOneShotRenderError::IngressResultPush)
    );
    assert!(observing.iter().all(|sample| *sample == 0.0));
    let mut later = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut later, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::Faulted)
    );
    assert!(later.iter().all(|sample| *sample == 0.0));

    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("result push fault must end the pair");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(
        ended.report.fault,
        Some(MixedOneShotRenderError::IngressResultPush)
    );
    assert_eq!(
        ended
            .ingress
            .uncollected_results
            .iter()
            .map(|result| (result.id, result.request))
            .collect::<Vec<_>>(),
        vec![submitted[0]]
    );
    assert_eq!(
        ended
            .ingress
            .pending_result
            .as_ref()
            .map(|result| (result.id, result.request)),
        Some(submitted[1])
    );
    assert_eq!(
        ended
            .ingress
            .unserved_commands
            .iter()
            .map(|command| (command.id, command.request))
            .collect::<Vec<_>>(),
        vec![submitted[2]]
    );
    assert_eq!(
        ended
            .ingress
            .terminal_control
            .as_ref()
            .unwrap()
            .outstanding_commands
            .iter()
            .map(|entry| (entry.id, entry.request))
            .collect::<Vec<_>>(),
        submitted
    );
}

#[test]
fn result_push_fault_in_later_quantum_silences_whole_callback() {
    let (mut control, mut audio) = armed_with(true, 1);
    let (writer, reader) = HeapRb::<MixedIngressResult>::new(1).split();
    control.ingress_results = OpaqueQueue(reader);
    audio.ingress_results = OpaqueQueue(writer);

    let mut first_half = [0.0_f32; 100];
    audio
        .render_private(AudioBlockMut::new(&mut first_half, 100, ChannelLayout::Mono).unwrap())
        .unwrap();
    assert_eq!(audio.audio.renderer.carry_frames(), 28);

    let (_reference_control, mut reference_audio) = armed_with(true, 1);
    let mut reference_first = [0.0_f32; 100];
    reference_audio
        .render_private(AudioBlockMut::new(&mut reference_first, 100, ChannelLayout::Mono).unwrap())
        .unwrap();
    let mut reference_observing = [0.0_f32; 256];
    reference_audio
        .render_private(
            AudioBlockMut::new(&mut reference_observing, 256, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
    assert!(
        reference_observing[..28]
            .iter()
            .any(|sample| *sample != 0.0)
    );

    for (at, value) in [(300, 10.0), (301, 20.0), (302, 0.0)] {
        let (_id, _request) = control
            .submit_bend(ORIGIN, scope(1, 1), SampleTime::new(at), cents(value))
            .unwrap();
    }
    let mut observing = [1.0_f32; 256];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut observing, 256, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressResultPush)
    );
    assert!(observing.iter().all(|sample| *sample == 0.0));
}

#[test]
fn malformed_bend_result_stamp_scope_shape_or_members_keeps_command_custody() {
    for fault in 0..5 {
        let (scope_a, scope_b) = (scope(1, 1), scope(2, 1));
        let (mut control, mut audio) = armed_with(true, 3);
        let a = onset_in(&mut control, scope_a, 100, 60);
        let b = onset_in(&mut control, scope_b, 101, 61);
        let c = onset_in(&mut control, scope_a, 102, 62);
        audio.service_test_ingress_queue();
        let _onsets = collect_all(&mut control);
        let request = bend_at(&mut control, scope_a, 120, 30.0);
        let id = control.last_ingress_id.unwrap();
        audio.service_test_ingress_queue();
        let actual = control.ingress_results.0.try_pop().unwrap();
        let MixedIngressOutcome::Bend(Ok(mut bent)) = actual.outcome else {
            panic!("the actual bend applied");
        };
        match fault {
            0 => bent.executed_at = SampleTime::new(121),
            1 => bent.members[0] = Some(b),
            2 => {
                bent.members[0] = None;
                bent.members[1] = Some(a);
            }
            3 => {
                assert_eq!(bent.written().collect::<Vec<_>>(), vec![a, c]);
                bent.members[1] = None;
            }
            4 => {
                assert_eq!(bent.written().collect::<Vec<_>>(), vec![a, c]);
                bent.members[1] = None;
                bent.members[2] = Some(c);
                assert_eq!(bent.written().collect::<Vec<_>>(), vec![a, c]);
            }
            _ => unreachable!(),
        }
        let forged = MixedIngressResult {
            outcome: MixedIngressOutcome::Bend(Ok(bent)),
            ..actual
        };
        let expected_result = forged.fields();
        assert!(audio.ingress_results.0.try_push(forged).is_ok());
        assert!(control.collect_ingress_result_checked().is_err());
        assert_eq!(
            control
                .invalid_ingress_result
                .as_ref()
                .map(MixedIngressResult::fields),
            Some(expected_result)
        );
        assert_eq!(control.ingress_outstanding, credits(1));
        assert_eq!(
            control.ingress_journal.front().map(|packet| packet.id),
            Some(id)
        );
        assert_eq!(
            control.ingress_journal.front().map(|packet| packet.request),
            Some(request)
        );
        assert!(
            control
                .bend_scopes
                .iter()
                .flatten()
                .any(|cell| cell.scope == scope_a && !cell.accepted_nonzero)
        );
    }
}

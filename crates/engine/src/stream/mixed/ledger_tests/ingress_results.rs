//! Mixed ingress results and their retained credit.
use super::*;

#[test]
fn mixed_audio_queue_returns_exact_ingress_results_without_audio_service_allocation() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let (first_id, first) = control
        .submit_onset(
            MixedIngressOriginId(1),
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let (second_id, second) = control
        .submit_onset(
            MixedIngressOriginId(2),
            super::super::TEST_SCOPE,
            SampleTime::new(150),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let (
        MixedIngressRequest::Onset {
            occurrence: first_occurrence,
            ..
        },
        MixedIngressRequest::Onset {
            occurrence: second_occurrence,
            ..
        },
    ) = (first, second)
    else {
        panic!("onset submits return onset requests");
    };
    assert_ne!(first_occurrence, second_occurrence);
    assert!(control.collect_ingress_result().is_none());
    audio = std::thread::spawn(move || {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| audio.service_test_ingress_queue()),
            0
        );
        audio
    })
    .join()
    .unwrap();
    let first_result = control.collect_ingress_result().unwrap();
    let second_result = control.collect_ingress_result().unwrap();
    assert_eq!((first_result.id, first_result.request), (first_id, first));
    assert_eq!(
        (second_result.id, second_result.request),
        (second_id, second)
    );
    let MixedIngressOutcome::Onset(Ok(first_identity)) = first_result.outcome else {
        panic!("first ingress result must retain its minted identity");
    };
    let MixedIngressOutcome::Onset(Ok(second_identity)) = second_result.outcome else {
        panic!("second ingress result must retain its minted identity");
    };
    assert_ne!(first_identity, second_identity);
    assert!(control.collect_ingress_result().is_none());

    let (first_release_id, first_release) = control
        .submit_release(
            MixedIngressOriginId(1),
            first_occurrence,
            SampleTime::new(160),
        )
        .unwrap();
    let (second_release_id, second_release) = control
        .submit_release(
            MixedIngressOriginId(2),
            second_occurrence,
            SampleTime::new(170),
        )
        .unwrap();
    audio = std::thread::spawn(move || {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| audio.service_test_ingress_queue()),
            0
        );
        audio
    })
    .join()
    .unwrap();
    assert_eq!(
        control.collect_ingress_result(),
        Some(super::super::MixedIngressResult {
            owner: control.ingress_owner,
            id: first_release_id,
            request: first_release,
            outcome: MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: first_occurrence,
                cause: MixedRetireCause::Released(first_identity),
            })),
        })
    );
    assert_eq!(
        control.collect_ingress_result(),
        Some(super::super::MixedIngressResult {
            owner: control.ingress_owner,
            id: second_release_id,
            request: second_release,
            outcome: MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: second_occurrence,
                cause: MixedRetireCause::Released(second_identity),
            })),
        })
    );
    assert_eq!(audio.test_ingress.holds_outstanding(), EventCount::NONE);
    assert!(control.collect_ingress_result().is_none());
}

#[test]
fn mixed_ingress_result_reservation_returns_full_request_until_collected() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let at = SampleTime::new(140);
    let key = MidiNote::new(60).unwrap();
    let capacity = control.ingress_capacity.as_usize();
    assert!(capacity >= 2 && capacity % 2 == 0);
    // Each onset takes its own place and reserves one for its release.
    let mut submitted = Vec::new();
    let mut open = Vec::new();
    for _ in 0..capacity / 2 {
        let (id, request) = control
            .submit_onset(origin, super::super::TEST_SCOPE, at, key, Velocity::FULL)
            .unwrap();
        let MixedIngressRequest::Onset { occurrence, .. } = request else {
            panic!("onset request");
        };
        submitted.push((id, request));
        open.push(occurrence);
    }
    assert_eq!(
        control.submit_onset(origin, super::super::TEST_SCOPE, at, key, Velocity::FULL),
        Err(MixedOnsetSubmitError::Full)
    );
    let forged = MixedIngressRequest::Onset {
        origin,
        occurrence: open[0],
        scope: super::super::TEST_SCOPE,
        at,
        key,
        velocity: Velocity::FULL,
    };
    assert_eq!(
        control.submit_ingress(forged),
        Err(MixedIngressSubmitError::Full(forged))
    );
    audio.service_test_ingress_queue();
    assert_eq!(
        control.submit_onset(origin, super::super::TEST_SCOPE, at, key, Velocity::FULL),
        Err(MixedOnsetSubmitError::Full)
    );
    // A full ring still carries every open handle's release.
    submitted.push(control.submit_release(origin, open[0], at).unwrap());
    assert_eq!(
        control.submit_onset(origin, super::super::TEST_SCOPE, at, key, Velocity::FULL),
        Err(MixedOnsetSubmitError::Full)
    );
    // Each result returns the full request its command carried.
    for expected in &submitted[..2] {
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), *expected);
    }
    submitted.push(
        control
            .submit_onset(origin, super::super::TEST_SCOPE, at, key, Velocity::FULL)
            .unwrap(),
    );
    audio.service_test_ingress_queue();
    let mut remaining = submitted[2..].to_vec();
    while let Some(result) = control.collect_ingress_result() {
        let position = remaining
            .iter()
            .position(|expected| *expected == (result.id, result.request))
            .expect("every result returns its own submitted request");
        let _settled = remaining.remove(position);
    }
    assert!(remaining.is_empty());
}

#[test]
fn mixed_ingress_command_id_exhaustion_halts_without_spending_places() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let submit = |control: &mut MixedOneShotControl| {
        control.submit_onset(
            MixedIngressOriginId(1),
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
    };
    let (_, open) = submit(&mut control).unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = open else {
        panic!("onset request");
    };
    control.last_ingress_id = Some(super::super::MixedIngressCommandId(u64::MAX));
    assert_eq!(
        submit(&mut control),
        Err(MixedOnsetSubmitError::IdentityExhausted)
    );
    assert_eq!(
        control.submit_release(MixedIngressOriginId(1), occurrence, SampleTime::new(150)),
        Err(MixedReleaseSubmitError::Halted)
    );
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    // Neither refusal minted a handle or spent the open handle's reserved place.
    assert_eq!(control.occurrence_ledger.held(), 1);
    assert_eq!(
        control.release_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert!(control.occurrence_ledger.is_open(occurrence));
    assert!(
        control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Halted)
    );
    assert_eq!(submit(&mut control), Err(MixedOnsetSubmitError::Halted));
    let mut output = [1.0_f32; 64];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut output, 64, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("identity exhaustion must end the pair");
    };
    assert_eq!(ended.ingress.unserved_commands.len(), 1);
    assert_eq!(
        ended
            .ingress
            .terminal_control
            .as_ref()
            .unwrap()
            .release_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        ended
            .ingress
            .terminal_control
            .as_ref()
            .unwrap()
            .terminal_identity_fault,
        Some(super::super::MixedIngressIdentityFault::CommandId)
    );
}

#[test]
fn exhausted_command_id_precedes_command_room_and_bend_credit_refusals() {
    for short_credit in [false, true] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
        let (mut control, _audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        control.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
        if short_credit {
            control.bend_credits_free = super::super::MixedIngressQueueCount::NONE;
        } else {
            control.ingress_outstanding = control.ingress_capacity;
        }
        let prior_outstanding = control.ingress_outstanding;
        let prior_free = control.bend_credits_free;
        assert_eq!(
            control.submit_bend(
                MixedIngressOriginId(1),
                super::super::TEST_SCOPE,
                SampleTime::new(140),
                Cents::new(20.0).unwrap(),
            ),
            Err(super::super::occurrence::MixedBendSubmitError::IdentityExhausted)
        );
        assert!(
            control
                .ingress_halt
                .load(std::sync::atomic::Ordering::Acquire)
        );
        assert_eq!(control.ingress_outstanding, prior_outstanding);
        assert_eq!(control.bend_credits_free, prior_free);
        assert_eq!(
            control.last_ingress_id,
            Some(MixedIngressCommandId(u64::MAX))
        );
        assert!(control.ingress_command_pending.is_none());
        assert_eq!(
            control.terminal_identity_fault,
            Some(super::super::MixedIngressIdentityFault::CommandId)
        );
    }
}

#[test]
fn typed_identity_exhaustion_precedes_other_submit_refusals() {
    let arm = || {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
        prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap()
    };
    let origin = MixedIngressOriginId(1);
    let at = SampleTime::new(140);
    let (mut onset, _audio) = arm();
    onset.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    onset.ingress_outstanding = onset.ingress_capacity;
    assert_eq!(
        onset.submit_onset(
            origin,
            super::super::TEST_SCOPE,
            at,
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::IdentityExhausted)
    );
    assert_eq!(
        onset.terminal_identity_fault,
        Some(super::super::MixedIngressIdentityFault::CommandId)
    );

    let (mut inherited, _audio) = arm();
    inherited.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    inherited.bend_scopes[0] = Some(super::super::MixedBendScopeCell {
        scope: super::super::TEST_SCOPE,
        latest: MixedIngressCommandId(1),
        accepted_nonzero: true,
    });
    inherited.bend_credits_free = super::super::MixedIngressQueueCount::NONE;
    assert_eq!(
        inherited.submit_onset(
            origin,
            super::super::TEST_SCOPE,
            at,
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::IdentityExhausted)
    );
    assert_eq!(
        inherited.bend_credits_free,
        super::super::MixedIngressQueueCount::NONE
    );

    let (mut pedal, _audio) = arm();
    pedal.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    pedal.ingress_outstanding = pedal.ingress_capacity;
    assert_eq!(
        pedal.submit_pedal(origin, super::super::TEST_SCOPE, at, true),
        Err(MixedPedalSubmitError::IdentityExhausted)
    );
    assert_eq!(pedal.pedal_ledger.reserved(), 0);

    let (mut release, _audio) = arm();
    let (_, request) = release
        .submit_onset(
            origin,
            super::super::TEST_SCOPE,
            at,
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let MixedIngressRequest::Onset { occurrence, .. } = request else {
        panic!("onset owns one handle");
    };
    release.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    release.ingress_outstanding = release.ingress_capacity;
    assert_eq!(
        release.submit_release(origin, occurrence, SampleTime::new(141)),
        Err(MixedReleaseSubmitError::IdentityExhausted(occurrence))
    );
    assert!(release.occurrence_ledger.is_open(occurrence));
    assert_eq!(
        release.release_reserved,
        super::super::MixedIngressQueueCount(1)
    );

    let (mut panic, _audio) = arm();
    assert!(panic.submit_panic(origin, at).is_ok());
    panic.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    assert_eq!(
        panic.submit_panic(origin, SampleTime::new(141)),
        Err(MixedPanicSubmitError::IdentityExhausted)
    );
    assert!(
        panic
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
}

#[test]
fn retired_key_up_reports_not_open_before_exhausted_command_id() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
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
        panic!("onset owns one handle");
    };
    audio.service_test_ingress_queue();
    assert!(control.collect_ingress_result().is_some());
    let released = control.submit_release(origin, occurrence, SampleTime::new(141));
    assert!(released.is_ok());
    audio.service_test_ingress_queue();
    assert!(control.collect_ingress_result().is_some());
    control.last_ingress_id = Some(MixedIngressCommandId(u64::MAX));
    assert_eq!(
        control.submit_release(origin, occurrence, SampleTime::new(142)),
        Err(MixedReleaseSubmitError::NotOpen(occurrence))
    );
    assert!(
        !control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(
        control.last_ingress_id,
        Some(MixedIngressCommandId(u64::MAX))
    );
}

#[test]
fn mixed_ingress_result_channel_returns_non_monotone_refusal_with_original() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let _later = control
        .submit_onset(
            MixedIngressOriginId(1),
            super::super::TEST_SCOPE,
            SampleTime::new(150),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    let (earlier_id, earlier) = control
        .submit_onset(
            MixedIngressOriginId(2),
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let _accepted = control.collect_ingress_result().unwrap();
    assert_eq!(
        control.collect_ingress_result(),
        Some(super::super::MixedIngressResult {
            owner: control.ingress_owner,
            id: earlier_id,
            request: earlier,
            outcome: MixedIngressOutcome::Onset(Err(IngressRefused::NonMonotoneStamp {
                time: SampleTime::new(140),
                last: SampleTime::new(150),
            })),
        })
    );
}

#[test]
fn mixed_collection_retains_unresolved_ingress_command_and_result_owners() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, audio) = prepared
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
    let refusal = control.collect(audio).unwrap_err();
    assert_eq!(
        refusal.reason,
        super::super::MixedCollectionError::IngressResultPending
    );
    let super::super::MixedCollectionRefusal {
        control, mut audio, ..
    } = *refusal;
    audio.service_test_ingress_queue();
    let refusal = control.collect(audio).unwrap_err();
    assert_eq!(
        refusal.reason,
        super::super::MixedCollectionError::IngressResultPending
    );
    let super::super::MixedCollectionRefusal {
        mut control, audio, ..
    } = *refusal;
    let result = control.collect_ingress_result().unwrap();
    assert_eq!((result.id, result.request), (id, request));
    assert!(matches!(result.outcome, MixedIngressOutcome::Onset(Ok(_))));
    assert!(matches!(
        control.collect(audio).unwrap(),
        MixedCollection::Ended(_)
    ));
}

#[test]
fn equal_source_payloads_keep_distinct_mixed_origins_and_results() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(2), 4);
    let note = input(0x90, 60, 100);
    let at = Some(SampleTime::new(140));
    let first = model.submit_at(ModelSource::First, note, at).unwrap();
    let second = model.submit_at(ModelSource::Second, note, at).unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), first);
    assert_eq!(model.service(ModelSource::Second, false, true), second);
    let (first_command, first_request) = model.submit_ingress_onset(&mut control, first).unwrap();
    let (second_command, second_request) =
        model.submit_ingress_onset(&mut control, second).unwrap();
    let MixedIngressRequest::Onset {
        origin: first_origin,
        occurrence: first_occurrence,
        scope: first_scope,
        at: first_at,
        key: first_key,
        velocity: first_velocity,
    } = first_request
    else {
        panic!("first source must submit an onset");
    };
    let MixedIngressRequest::Onset {
        origin: second_origin,
        occurrence: second_occurrence,
        scope: second_scope,
        at: second_at,
        key: second_key,
        velocity: second_velocity,
    } = second_request
    else {
        panic!("second source must submit an onset");
    };
    assert_eq!(
        (first_at, first_key, first_velocity),
        (second_at, second_key, second_velocity)
    );
    assert_eq!(first_origin, MixedIngressOriginId(first.0));
    assert_eq!(second_origin, MixedIngressOriginId(second.0));
    assert_ne!(first_origin, second_origin);
    assert_eq!(
        (first_scope, second_scope),
        (super::super::TEST_SCOPE, super::super::TEST_SCOPE)
    );
    assert_ne!(first_occurrence, second_occurrence);
    assert_ne!(first_command, second_command);
    audio.service_test_ingress_queue();
    let first_result = control.collect_ingress_result().unwrap();
    let second_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        model.apply_ingress_onset_result(second, &first_result),
        Err(IngressResultBindError::WrongCommand)
    );
    model
        .apply_ingress_onset_result(first, &first_result)
        .unwrap();
    model
        .apply_ingress_onset_result(second, &second_result)
        .unwrap();
    let IngressDisposition::Accepted(first_identity) = model.entry_mut(first).ingress_disposition
    else {
        panic!("first equal-valued onset must be accepted");
    };
    let IngressDisposition::Accepted(second_identity) = model.entry_mut(second).ingress_disposition
    else {
        panic!("second equal-valued onset must be accepted");
    };
    assert_ne!(first_identity, second_identity);
}

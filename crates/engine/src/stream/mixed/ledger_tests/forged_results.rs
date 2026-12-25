//! Forged, mismatched and duplicate results.
use super::*;

#[test]
fn foreign_mixed_result_with_the_expected_id_faults_without_settlement() {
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
    let _ = onset(&mut control_a);
    let (id_b, request_b) = onset(&mut control_b);
    audio_a.service_test_ingress_queue();
    let foreign = control_a.ingress_results.0.try_pop().unwrap();
    assert_ne!(foreign.owner, control_b.ingress_owner);
    let foreign = MixedIngressResult {
        id: id_b,
        request: request_b,
        ..foreign
    };
    let expected_result = foreign.fields();
    assert!(audio_b.ingress_results.0.try_push(foreign).is_ok());
    let outstanding = control_b.ingress_outstanding;
    let reserved = control_b.release_reserved;

    assert_eq!(
        control_b.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: id_b,
            expected: Some(id_b),
        })
    );
    assert_eq!(
        control_b
            .invalid_ingress_result
            .as_ref()
            .map(MixedIngressResult::fields),
        Some(expected_result)
    );
    assert_eq!(control_b.ingress_outstanding, outstanding);
    assert_eq!(control_b.release_reserved, reserved);
    assert_eq!(
        control_b.ingress_journal.front().map(|packet| packet.id),
        Some(id_b)
    );
    let mut output = [1.0_f32; 256];
    assert_eq!(
        audio_b.render_private(AudioBlockMut::new(&mut output, 256, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(output.iter().all(|sample| *sample == 0.0));
    let MixedCollection::Ended(ended) = control_b.collect(audio_b).unwrap() else {
        panic!("foreign result must end the mixed owner");
    };
    assert_eq!(
        ended
            .ingress
            .invalid_result
            .as_ref()
            .map(MixedIngressResult::fields),
        Some(expected_result)
    );
}

#[test]
fn mismatched_mixed_result_halts_audio_without_settling_its_command() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let (id, request) = control
        .submit_onset(
            origin,
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            MidiNote::new(60).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    audio.service_test_ingress_queue();
    let actual = control.ingress_results.0.try_pop().unwrap();
    assert_eq!((actual.id, actual.request), (id, request));
    let forged = MixedIngressResult {
        request: MixedIngressRequest::Panic {
            origin,
            at: SampleTime::new(141),
        },
        ..actual
    };
    let expected_result = forged.fields();
    assert!(audio.ingress_results.0.try_push(forged).is_ok());
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: id,
            expected: Some(id),
        })
    );
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: id,
            expected: Some(id),
        })
    );
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        control.release_reserved,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        control.ingress_journal.front().map(|packet| packet.id),
        Some(id)
    );
    let mut block = [1.0_f32; 256];
    assert_eq!(
        audio.render_private(AudioBlockMut::new(&mut block, 256, ChannelLayout::Mono).unwrap()),
        Err(MixedOneShotRenderError::IngressTransferHalt)
    );
    assert!(block.iter().all(|sample| *sample == 0.0));
    assert!(audio.audio.renderer.diagnostics().needs_reprepare());
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("invalid result must end the mixed owner");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(
        ended
            .ingress
            .invalid_result
            .as_ref()
            .map(MixedIngressResult::fields),
        Some(expected_result)
    );
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(custody.outstanding_commands.len(), 1);
    assert_eq!(custody.outstanding_commands[0].id, id);
    assert_eq!(custody.outstanding_commands[0].request, request);
}

#[test]
fn reordered_mixed_result_retains_both_unsettled_commands() {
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
    let MixedIngressRequest::Onset { occurrence, .. } = onset else {
        panic!("onset request");
    };
    let (release_id, release) = control
        .submit_release(origin, occurrence, SampleTime::new(150))
        .unwrap();
    audio.service_test_ingress_queue();
    let first = control.ingress_results.0.try_pop().unwrap();
    assert_eq!((first.id, first.request), (onset_id, onset));
    let second = control.ingress_results.0.try_pop().unwrap();
    assert_eq!((second.id, second.request), (release_id, release));
    let first_fields = first.fields();
    let second_fields = second.fields();
    assert!(audio.ingress_results.0.try_push(second).is_ok());
    assert!(audio.ingress_results.0.try_push(first).is_ok());
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: release_id,
            expected: Some(onset_id),
        })
    );
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(2)
    );
    assert_eq!(control.occurrence_ledger.held(), 1);
    let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
        panic!("result order fault must permit terminal teardown");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(
        ended
            .ingress
            .invalid_result
            .as_ref()
            .map(MixedIngressResult::fields),
        Some(second_fields)
    );
    assert_eq!(
        ended
            .ingress
            .uncollected_results
            .iter()
            .map(MixedIngressResult::fields)
            .collect::<Vec<_>>(),
        vec![first_fields]
    );
    let custody = ended.ingress.terminal_control.as_ref().unwrap();
    assert_eq!(custody.outstanding_commands.len(), 2);
    assert_eq!(custody.outstanding_commands[0].id, onset_id);
    assert_eq!(custody.outstanding_commands[1].id, release_id);
}

#[test]
fn release_result_naming_another_occurrence_cannot_reopen_its_handle() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let origin = MixedIngressOriginId(1);
    let (_, onset) = control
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
    audio.service_test_ingress_queue();
    assert!(matches!(
        control.collect_ingress_result().unwrap().outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));
    let other = control.occurrence_ledger.vacant().unwrap();
    let (id, request) = control
        .submit_release(origin, occurrence, SampleTime::new(150))
        .unwrap();
    audio.service_test_ingress_queue();
    let actual = control.ingress_results.0.try_pop().unwrap();
    let MixedIngressOutcome::Release(Ok(retired)) = actual.outcome else {
        panic!("the actual release retired its own occurrence");
    };
    let forged = MixedIngressResult {
        outcome: MixedIngressOutcome::Release(Ok(MixedRetired {
            occurrence: other,
            cause: retired.cause,
        })),
        ..actual
    };
    let expected_result = forged.fields();
    assert!(audio.ingress_results.0.try_push(forged).is_ok());
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: id,
            expected: Some(id),
        })
    );
    assert_eq!(
        control
            .invalid_ingress_result
            .as_ref()
            .map(MixedIngressResult::fields),
        Some(expected_result)
    );
    assert!(control.occurrence_ledger.is_releasing(occurrence, id));
    assert_eq!(
        control.release_reserved,
        super::super::MixedIngressQueueCount::NONE
    );
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
    assert_eq!(
        control.ingress_journal.front().map(|packet| packet.request),
        Some(request)
    );
}

#[test]
fn a_typed_onset_handle_refusal_cannot_hide_a_pending_sound_member() {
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
    let MixedIngressRequest::Onset { occurrence, .. } = request else {
        panic!("typed onset request");
    };
    audio.service_test_ingress_queue();
    let actual = control.ingress_results.0.try_pop().unwrap();
    assert!(matches!(actual.outcome, MixedIngressOutcome::Onset(Ok(_))));
    let forged = MixedIngressResult {
        outcome: MixedIngressOutcome::Handle(MixedHandleRefused::Occupied),
        ..actual
    };
    let expected_result = forged.fields();
    assert!(audio.ingress_results.0.try_push(forged).is_ok());
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: id,
            expected: Some(id),
        })
    );
    assert_eq!(
        control
            .invalid_ingress_result
            .as_ref()
            .map(MixedIngressResult::fields),
        Some(expected_result)
    );
    assert!(control.occurrence_ledger.is_pending(occurrence));
    assert_eq!(
        control.ingress_journal.front().map(|packet| packet.id),
        Some(id)
    );
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(1)
    );
}

#[test]
fn an_earlier_forged_onset_cannot_settle_a_later_typed_onsets_handle() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut audio) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let occurrence = control.occurrence_ledger.vacant().unwrap();
    let forged_request = MixedIngressRequest::Onset {
        origin: MixedIngressOriginId(99),
        occurrence,
        scope: super::super::TEST_SCOPE,
        at: SampleTime::new(140),
        key: MidiNote::new(60).unwrap(),
        velocity: Velocity::FULL,
    };
    let forged_id = control.submit_ingress(forged_request).unwrap();
    let (typed_id, typed_request) = control
        .submit_onset(
            MixedIngressOriginId(1),
            super::super::TEST_SCOPE,
            SampleTime::new(141),
            MidiNote::new(61).unwrap(),
            Velocity::FULL,
        )
        .unwrap();
    assert_eq!(
        typed_request,
        MixedIngressRequest::Onset {
            origin: MixedIngressOriginId(1),
            occurrence,
            scope: super::super::TEST_SCOPE,
            at: SampleTime::new(141),
            key: MidiNote::new(61).unwrap(),
            velocity: Velocity::FULL,
        }
    );
    audio.service_test_ingress_queue();
    assert_eq!(
        control.collect_ingress_result_checked(),
        Err(MixedIngressResultCollectError::Protocol {
            received: forged_id,
            expected: Some(forged_id),
        })
    );
    assert!(
        control
            .occurrence_ledger
            .is_pending_from(occurrence, typed_id)
    );
    assert_eq!(
        control.ingress_journal.front().map(|packet| packet.id),
        Some(forged_id)
    );
    assert_eq!(
        control.ingress_outstanding,
        super::super::MixedIngressQueueCount(2)
    );
}

#[test]
fn a_typed_release_handle_refusal_or_wrong_cause_cannot_reopen_its_cell() {
    for handle_refusal in [true, false] {
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
        let (mut control, mut audio) = prepared
            .arm_one_shot(candidate, &history_tests::mixed_profile())
            .unwrap();
        let (_, onset) = control
            .submit_onset(
                MixedIngressOriginId(1),
                super::super::TEST_SCOPE,
                SampleTime::new(140),
                MidiNote::new(60).unwrap(),
                Velocity::FULL,
            )
            .unwrap();
        let MixedIngressRequest::Onset { occurrence, .. } = onset else {
            panic!("typed onset request");
        };
        audio.service_test_ingress_queue();
        let onset_result = control.collect_ingress_result().unwrap();
        let MixedIngressOutcome::Onset(Ok(identity)) = onset_result.outcome else {
            panic!("typed onset accepted");
        };
        let (id, request) = control
            .submit_release(MixedIngressOriginId(1), occurrence, SampleTime::new(150))
            .unwrap();
        audio.service_test_ingress_queue();
        let actual = control.ingress_results.0.try_pop().unwrap();
        assert!(matches!(
            actual.outcome,
            MixedIngressOutcome::Release(Ok(_))
        ));
        let outcome = if handle_refusal {
            MixedIngressOutcome::Handle(MixedHandleRefused::NotOpen)
        } else {
            MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence,
                cause: MixedRetireCause::AfterPanic(identity),
            }))
        };
        let forged = MixedIngressResult { outcome, ..actual };
        let expected_result = forged.fields();
        assert!(audio.ingress_results.0.try_push(forged).is_ok());
        assert_eq!(
            control.collect_ingress_result_checked(),
            Err(MixedIngressResultCollectError::Protocol {
                received: id,
                expected: Some(id),
            })
        );
        assert_eq!(
            control
                .invalid_ingress_result
                .as_ref()
                .map(MixedIngressResult::fields),
            Some(expected_result)
        );
        assert!(control.occurrence_ledger.is_releasing(occurrence, id));
        assert!(control.occurrence_ledger.is_sounding(occurrence));
        assert_eq!(
            control.ingress_journal.front().map(|packet| packet.request),
            Some(request)
        );
        assert_eq!(
            control.ingress_outstanding,
            super::super::MixedIngressQueueCount(1)
        );
    }
}

#[test]
fn wrong_kind_and_duplicate_results_fault_before_ledger_mutation() {
    for duplicate in [false, true] {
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
        let MixedIngressRequest::Onset { occurrence, .. } = request else {
            panic!("onset request");
        };
        audio.service_test_ingress_queue();
        let actual = control.ingress_results.0.try_pop().unwrap();
        let forged = if duplicate {
            let actual_fields = actual.fields();
            let duplicate_result = MixedIngressResult {
                owner: actual.owner,
                id: actual.id,
                request: actual.request,
                outcome: actual.outcome,
            };
            assert!(audio.ingress_results.0.try_push(actual).is_ok());
            assert_eq!(
                control
                    .collect_ingress_result_checked()
                    .unwrap()
                    .as_ref()
                    .map(MixedIngressResult::fields),
                Some(actual_fields)
            );
            duplicate_result
        } else {
            MixedIngressResult {
                outcome: MixedIngressOutcome::Sustained(occurrence),
                ..actual
            }
        };
        let expected_result = forged.fields();
        assert!(audio.ingress_results.0.try_push(forged).is_ok());
        assert_eq!(
            control.collect_ingress_result_checked(),
            Err(MixedIngressResultCollectError::Protocol {
                received: id,
                expected: (!duplicate).then_some(id),
            })
        );
        assert_eq!(
            control
                .invalid_ingress_result
                .as_ref()
                .map(MixedIngressResult::fields),
            Some(expected_result)
        );
        assert_eq!(
            control.ingress_outstanding,
            super::super::MixedIngressQueueCount(usize::from(!duplicate))
        );
        assert!(control.occurrence_ledger.is_open(occurrence));
        assert_eq!(control.ingress_journal.len(), usize::from(!duplicate));
    }
}

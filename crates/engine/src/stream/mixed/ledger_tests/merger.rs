//! Merged source order, frontiers and stamps.
use super::*;

#[test]
fn merger_credit_alone_cannot_admit_out_of_order_mixed_ingress() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut mixed) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let epoch = issue_epoch().unwrap();
    let (mut first_raw, first_generation) = bridge_raw_input(epoch, 0);
    let (mut second_raw, second_generation) = bridge_raw_input(epoch, 1);
    let mut model = Model::new(limits(2), 4).with_raw_capacity(InputCapacity::new(8).unwrap());

    let first_note = input(0x90, 60, 100);
    let first_id = model
        .submit_at(ModelSource::First, first_note, Some(SampleTime::new(150)))
        .unwrap();
    let (served, _first_key, first_input) =
        model.service_with_input(ModelSource::First, true, true);
    assert_eq!(served, first_id);
    let first_raw_id = first_raw
        .offer_message(
            first_generation,
            InputTick::new(150),
            SampleTime::new(150),
            first_input,
        )
        .unwrap();
    model.bind_raw_onset(first_id, first_raw_id).unwrap();
    let (first_command, first_request) =
        model.submit_ingress_onset(&mut control, first_id).unwrap();

    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::Ready
    );
    let second_note = input(0x90, 60, 110);
    let second_id = model
        .submit_at(ModelSource::Second, second_note, Some(SampleTime::new(140)))
        .unwrap();
    let (served, _second_key, second_input) =
        model.service_with_input(ModelSource::Second, true, true);
    assert_eq!(served, second_id);
    let second_raw_id = second_raw
        .offer_message(
            second_generation,
            InputTick::new(140),
            SampleTime::new(140),
            second_input,
        )
        .unwrap();
    model.bind_raw_onset(second_id, second_raw_id).unwrap();
    let (second_command, second_request) =
        model.submit_ingress_onset(&mut control, second_id).unwrap();
    mixed.service_test_ingress_queue();
    let first_result = control.collect_ingress_result().unwrap();
    let second_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (first_result.id, first_result.request),
        (first_command, first_request)
    );
    assert_eq!(
        (second_result.id, second_result.request),
        (second_command, second_request)
    );
    assert_eq!(
        model.apply_ingress_onset_result(second_id, &first_result),
        Err(IngressResultBindError::WrongCommand)
    );
    assert_eq!(
        model.apply_ingress_onset_result(
            first_id,
            &MixedIngressResult {
                request: second_request,
                ..first_result
            }
        ),
        Err(IngressResultBindError::WrongRequest)
    );
    assert_eq!(
        model.apply_ingress_onset_result(
            first_id,
            &MixedIngressResult {
                outcome: MixedIngressOutcome::Release(Err(IngressRefused::ReleaseGroup)),
                ..first_result
            }
        ),
        Err(IngressResultBindError::WrongOutcome)
    );
    assert_eq!(
        model.entry_mut(second_id).ingress_disposition,
        IngressDisposition::Pending
    );
    assert_eq!(
        model.entry_mut(first_id).ingress_disposition,
        IngressDisposition::Pending
    );
    model
        .apply_ingress_onset_result(first_id, &first_result)
        .unwrap();
    let MixedIngressOutcome::Onset(Ok(first_identity)) = first_result.outcome else {
        panic!("first source must keep its accepted mixed identity");
    };
    assert_eq!(
        model.entry_mut(first_id).ingress_disposition,
        IngressDisposition::Accepted(first_identity)
    );
    assert_eq!(
        model.apply_ingress_onset_result(first_id, &first_result),
        Err(IngressResultBindError::State)
    );
    assert_eq!(
        second_result.outcome,
        MixedIngressOutcome::Onset(Err(IngressRefused::NonMonotoneStamp {
            time: SampleTime::new(140),
            last: SampleTime::new(150),
        }))
    );
    model
        .apply_ingress_onset_result(second_id, &second_result)
        .unwrap();
    assert_eq!(
        model.entry_mut(second_id).ingress_disposition,
        IngressDisposition::Refused(IngressRefused::NonMonotoneStamp {
            time: SampleTime::new(140),
            last: SampleTime::new(150),
        })
    );
    assert_eq!(
        mixed.test_ingress.holds_outstanding(),
        EventCount::measured(1)
    );
    assert_eq!(model.used.tracker, 2);
    assert_eq!(model.used.ingress, 1);
}

#[test]
fn serviced_source_frontier_orders_two_source_mixed_commands() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut mixed) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(2), 4);
    let late = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(model.next_merged_onset(), None);
    let early = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::Second, early))
    );
    let (early_command, early_request) = model.submit_ingress_onset(&mut control, early).unwrap();
    assert_eq!(model.next_merged_onset(), None);
    assert!(model.advance_merge_frontier(ModelSource::Second, SampleTime::new(151)));
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::First, late))
    );
    let (late_command, late_request) = model.submit_ingress_onset(&mut control, late).unwrap();
    mixed.service_test_ingress_queue();
    for (id, command, request) in [
        (early, early_command, early_request),
        (late, late_command, late_request),
    ] {
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (command, request));
        assert!(matches!(result.outcome, MixedIngressOutcome::Onset(Ok(_))));
        model.apply_ingress_onset_result(id, &result).unwrap();
    }
}

#[test]
fn merged_release_precedes_later_peer_onset_and_keeps_its_identity() {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
    let (mut control, mut mixed) = prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .unwrap();
    let mut model = Model::new(limits(2), 4);
    let first = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    let second = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(
        model.offer_release_at(
            ModelSource::First,
            input(0x80, 60, 0),
            Some(SampleTime::new(145)),
        ),
        Ok(ReleaseOffer::Queued(first))
    );

    assert_eq!(
        model.next_merged_stamped(),
        Some((ModelSource::First, MergedHeadKind::Onset))
    );
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::First, first))
    );
    let (first_command, first_request) = model.submit_ingress_onset(&mut control, first).unwrap();
    mixed.service_test_ingress_queue();
    let first_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (first_result.id, first_result.request),
        (first_command, first_request)
    );
    let MixedIngressOutcome::Onset(Ok(first_identity)) = first_result.outcome else {
        panic!("first source must keep its accepted mixed identity");
    };
    model
        .apply_ingress_onset_result(first, &first_result)
        .unwrap();

    assert_eq!(
        model.next_merged_stamped(),
        Some((ModelSource::First, MergedHeadKind::Release))
    );
    assert_eq!(model.next_merged_onset(), None);
    assert_eq!(
        model
            .service_next_merged_release()
            .map(|(source, route)| (source, route.id)),
        Some((ModelSource::First, first))
    );
    let first_occurrence = model.entry_mut(first).ingress_occurrence.unwrap();
    let (release_command, release_request) =
        model.submit_ingress_release(&mut control, first).unwrap();
    assert!(matches!(
        release_request,
        MixedIngressRequest::Release { occurrence, at, .. }
            if occurrence == first_occurrence && at == SampleTime::new(145)
    ));
    assert_eq!(model.next_merged_stamped(), None);
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(149)));
    assert_eq!(model.next_merged_stamped(), None);
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(150)));
    assert_eq!(model.next_merged_stamped(), None);
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(151)));
    assert_eq!(
        model.next_merged_stamped(),
        Some((ModelSource::Second, MergedHeadKind::Onset))
    );
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::Second, second))
    );
    let (second_command, second_request) =
        model.submit_ingress_onset(&mut control, second).unwrap();

    mixed.service_test_ingress_queue();
    let release_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (release_result.id, release_result.request),
        (release_command, release_request)
    );
    assert_eq!(
        release_result.outcome,
        MixedIngressOutcome::Release(Ok(MixedRetired {
            occurrence: first_occurrence,
            cause: MixedRetireCause::Released(first_identity),
        }))
    );
    model
        .apply_ingress_release_result(first, &release_result)
        .unwrap();
    model.settle_ingress_release(first).unwrap();
    let second_result = control.collect_ingress_result().unwrap();
    assert_eq!(
        (second_result.id, second_result.request),
        (second_command, second_request)
    );
    assert!(matches!(
        second_result.outcome,
        MixedIngressOutcome::Onset(Ok(_))
    ));
    model
        .apply_ingress_onset_result(second, &second_result)
        .unwrap();
}

#[test]
fn merged_release_waits_for_earlier_peer_and_ties_use_source_order() {
    let mut model = Model::new(limits(2), 4);
    let first = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    let second = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(
        model.offer_release_at(
            ModelSource::First,
            input(0x80, 60, 0),
            Some(SampleTime::new(160)),
        ),
        Ok(ReleaseOffer::Queued(first))
    );
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::First, first))
    );
    assert_eq!(
        model.next_merged_stamped(),
        Some((ModelSource::Second, MergedHeadKind::Onset))
    );
    assert!(model.service_next_merged_release().is_none());
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::Second, second))
    );
    assert_eq!(model.next_merged_stamped(), None);
    assert!(model.advance_merge_frontier(ModelSource::Second, SampleTime::new(160)));
    assert_eq!(model.next_merged_stamped(), None);
    assert!(model.advance_merge_frontier(ModelSource::Second, SampleTime::new(161)));
    assert_eq!(
        model
            .service_next_merged_release()
            .map(|(source, route)| (source, route.id)),
        Some((ModelSource::First, first))
    );

    let mut tied = Model::new(limits(2), 4);
    let first = tied
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    tied.submit_at(
        ModelSource::Second,
        input(0x90, 62, 100),
        Some(SampleTime::new(150)),
    )
    .unwrap();
    assert_eq!(
        tied.offer_release_at(
            ModelSource::First,
            input(0x80, 60, 0),
            Some(SampleTime::new(150)),
        ),
        Ok(ReleaseOffer::Queued(first))
    );
    assert_eq!(
        tied.service_next_merged_onset(false, true),
        Some((ModelSource::First, first))
    );
    assert_eq!(
        tied.next_merged_stamped(),
        Some((ModelSource::First, MergedHeadKind::Release))
    );
    assert_eq!(
        tied.service_next_merged_release()
            .map(|(source, route)| (source, route.id)),
        Some((ModelSource::First, first))
    );

    let mut reversed = Model::new(limits(2), 4);
    let second = reversed
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    let first = reversed
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(
        reversed.offer_release_at(
            ModelSource::Second,
            input(0x80, 62, 0),
            Some(SampleTime::new(150)),
        ),
        Ok(ReleaseOffer::Queued(second))
    );
    assert_eq!(
        reversed.service_next_merged_onset(false, true),
        Some((ModelSource::Second, second))
    );
    assert_eq!(
        reversed.next_merged_stamped(),
        Some((ModelSource::First, MergedHeadKind::Onset))
    );
    assert!(reversed.service_next_merged_release().is_none());
    assert_eq!(
        reversed.service_next_merged_onset(false, true),
        Some((ModelSource::First, first))
    );
    assert_eq!(reversed.next_merged_stamped(), None);
    assert!(reversed.advance_merge_frontier(ModelSource::First, SampleTime::new(151)));
    assert_eq!(
        reversed
            .service_next_merged_release()
            .map(|(source, route)| (source, route.id)),
        Some((ModelSource::Second, second))
    );
}

#[test]
fn a_frontier_does_not_exclude_an_equal_time_peer_message() {
    let mut model = Model::new(limits(2), 4);
    let waiting = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(150)));
    assert_eq!(model.next_merged_onset(), None);
    let equal = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::First, equal))
    );
    assert_eq!(model.next_merged_onset(), None);
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(151)));
    assert_eq!(
        model.service_next_merged_onset(false, true),
        Some((ModelSource::Second, waiting))
    );

    let mut releases = Model::new(limits(2), 4);
    let held = releases
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(releases.service(ModelSource::First, false, true), held);
    assert!(releases.advance_merge_frontier(ModelSource::First, SampleTime::new(150)));
    releases
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(releases.next_merged_onset(), None);
    assert_eq!(
        releases.offer_release_at(
            ModelSource::First,
            input(0x80, 60, 0),
            Some(SampleTime::new(150)),
        ),
        Ok(ReleaseOffer::Queued(held))
    );
    assert_eq!(
        releases
            .service_next_merged_release()
            .map(|(source, route)| (source, route.id)),
        Some((ModelSource::First, held))
    );
}

#[test]
fn merged_source_heads_require_frontiers_and_reject_late_packets() {
    let mut model = Model::new(limits(3), 4);
    let second = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    let first = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(150)),
        )
        .unwrap();
    assert_eq!(model.next_merged_onset(), Some(ModelSource::First));
    assert!(!model.advance_merge_frontier(ModelSource::First, SampleTime::new(151)));
    assert_eq!(model.service(ModelSource::First, false, true), first);
    assert_eq!(model.next_merged_onset(), None);
    assert!(!model.advance_merge_frontier(ModelSource::First, SampleTime::new(150)));
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(151)));
    assert_eq!(model.next_merged_onset(), Some(ModelSource::Second));
    assert_eq!(model.service(ModelSource::Second, false, true), second);
    assert!(!model.advance_merge_frontier(ModelSource::Second, SampleTime::new(150)));
    assert!(model.advance_merge_frontier(ModelSource::Second, SampleTime::new(151)));
    assert!(!model.advance_merge_frontier(ModelSource::Second, SampleTime::new(151)));
    let original = input(0x90, 64, 100);
    assert!(matches!(
        model.submit_at(ModelSource::Second, original, Some(SampleTime::new(150))),
        Err(SubmitError::Order(found)) if found == original
    ));
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::Second,
            TerminalFault {
                original,
                reason: TerminalReason::Order,
            }
        ))
    );
    let after_halt = input(0x90, 65, 100);
    assert!(matches!(
        model.submit_at(ModelSource::First, after_halt, Some(SampleTime::new(149))),
        Err(SubmitError::Halted(found)) if found == after_halt
    ));
}

#[test]
fn merged_frontier_rejects_stale_release_and_halted_selector() {
    let mut model = Model::new(limits(2), 4);
    let held = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(160)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), held);
    assert!(model.advance_merge_frontier(ModelSource::First, SampleTime::new(181)));
    let waiting = model
        .submit_at(
            ModelSource::Second,
            input(0x90, 62, 100),
            Some(SampleTime::new(180)),
        )
        .unwrap();
    assert_eq!(model.next_merged_onset(), Some(ModelSource::Second));
    let original = input(0x80, 60, 0);
    assert_eq!(
        model.offer_release_at(ModelSource::First, original, Some(SampleTime::new(180))),
        Err(ReleaseOfferError::Order(original))
    );
    assert_eq!(model.next_merged_onset(), None);
    assert!(matches!(
        model.rings[ModelSource::Second.index()].front(),
        Some(RingPacket::Onset(attempt)) if attempt.id == waiting
    ));

    let mut model = Model::new(limits(1), 4);
    let held = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(160)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), held);
    assert_eq!(
        model.offer_release_at(ModelSource::First, original, Some(SampleTime::new(155))),
        Err(ReleaseOfferError::Order(original))
    );
}

#[test]
fn source_stamp_regression_faults_without_a_frontier() {
    let mut onsets = Model::new(limits(3), 5);
    onsets
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(100)),
        )
        .unwrap();
    onsets
        .submit_at(
            ModelSource::First,
            input(0x90, 62, 100),
            Some(SampleTime::new(160)),
        )
        .unwrap();
    let stale_onset = input(0x90, 64, 100);
    assert_eq!(onsets.merge_frontiers[ModelSource::First.index()], None);
    assert!(matches!(
        onsets.submit_at(ModelSource::First, stale_onset, Some(SampleTime::new(150))),
        Err(SubmitError::Order(original)) if original == stale_onset
    ));
    assert_eq!(onsets.rings[ModelSource::First.index()].len(), 2);

    let mut release = Model::new(limits(2), 5);
    let older = release
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(100)),
        )
        .unwrap();
    release
        .submit_at(
            ModelSource::First,
            input(0x90, 62, 100),
            Some(SampleTime::new(160)),
        )
        .unwrap();
    let stale_release = input(0x80, 60, 0);
    assert_eq!(release.merge_frontiers[ModelSource::First.index()], None);
    assert_eq!(
        release.offer_release_at(
            ModelSource::First,
            stale_release,
            Some(SampleTime::new(150))
        ),
        Err(ReleaseOfferError::Order(stale_release))
    );
    assert!(
        release
            .source_holds
            .iter()
            .any(|hold| hold.id == older && !hold.release_queued)
    );
}

#[test]
fn stamped_onset_refuses_unstamped_release_before_source_queue_custody() {
    let mut model = Model::new(limits(1), 2);
    let id = model
        .submit_at(
            ModelSource::First,
            input(0x90, 60, 100),
            Some(SampleTime::new(140)),
        )
        .unwrap();
    assert_eq!(model.service(ModelSource::First, false, true), id);
    let original = input(0x80, 60, 0);
    assert_eq!(
        model.offer_release(ModelSource::First, original),
        Err(ReleaseOfferError::MissingStamp(original))
    );
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original,
                reason: TerminalReason::MissingReleaseStamp,
            },
        ))
    );
    assert!(model.rings[ModelSource::First.index()].is_empty());
    assert!(!model.source_holds[0].release_queued);
    assert_eq!(model.used.ingress, 1);
    assert_eq!(
        model.offer_release_at(ModelSource::First, original, Some(SampleTime::new(150))),
        Err(ReleaseOfferError::Halted(original))
    );
}

#[test]
fn retired_stamped_onset_refuses_unstamped_release_without_spending_tombstone() {
    let mut model = Model::new(limits(2), 3);
    model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .unwrap();
    let retry = match model.submit_at(
        ModelSource::First,
        input(0x90, 61, 100),
        Some(SampleTime::new(150)),
    ) {
        Err(SubmitError::Retry(token)) => token,
        other => panic!("stamped onset must wait behind first ring packet: {other:?}"),
    };
    let retired = model.retire(retry).unwrap();
    let original = input(0x80, 61, 0);
    assert_eq!(
        model.offer_release(ModelSource::First, original),
        Err(ReleaseOfferError::MissingStamp(original))
    );
    assert!(model.source_holds.iter().any(|hold| hold.id == retired.id));
    assert_eq!(model.used.ledger, 2);
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original,
                reason: TerminalReason::MissingReleaseStamp,
            },
        ))
    );
}

#[test]
fn blocked_unstamped_release_faults_after_stamped_onset_retirement() {
    let mut model = Model::new(limits(2), 3);
    model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .unwrap();
    let retry = match model.submit_at(
        ModelSource::First,
        input(0x90, 61, 100),
        Some(SampleTime::new(150)),
    ) {
        Err(SubmitError::Retry(token)) => token,
        other => panic!("stamped onset must wait behind first ring packet: {other:?}"),
    };
    let original = input(0x80, 61, 0);
    let release_token = match model.offer_release(ModelSource::First, original) {
        Err(ReleaseOfferError::Blocked(token)) => token,
        other => panic!("release must wait behind stamped onset retry: {other:?}"),
    };
    let retired = model.retire(retry).unwrap();
    let expected_token = ReleaseRetryToken {
        id: release_token.id,
        source: release_token.source,
    };
    assert_eq!(
        model.retry_release(release_token),
        Err(ReleaseRetryError::MissingStamp(expected_token))
    );
    assert!(model.source_holds.iter().any(|hold| hold.id == retired.id));
    assert!(model.release_pending[ModelSource::First.index()].is_none());
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original,
                reason: TerminalReason::MissingReleaseStamp,
            },
        ))
    );
}

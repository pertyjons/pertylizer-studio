//! Release retries, pending custody and shared credit.
use super::*;

#[test]
fn stale_release_fault_precedes_unmatched_or_retired_route() {
    let original = input(0x80, 60, 0);
    let mut unmatched = Model::new(limits(1), 3);
    assert!(unmatched.advance_merge_frontier(ModelSource::First, SampleTime::new(120)));
    assert_eq!(
        unmatched.offer_release_at(ModelSource::First, original, Some(SampleTime::new(119))),
        Err(ReleaseOfferError::Order(original))
    );
    assert_eq!(
        unmatched.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original,
                reason: TerminalReason::Order,
            }
        ))
    );

    let mut retired = Model::new(limits(2), 3);
    retired
        .submit_at(
            ModelSource::First,
            input(0x90, 65, 100),
            Some(SampleTime::new(100)),
        )
        .unwrap();
    let retry = match retired.submit_at(
        ModelSource::First,
        input(0x90, 60, 100),
        Some(SampleTime::new(110)),
    ) {
        Err(SubmitError::Retry(token)) => token,
        other => panic!("second onset must retain a retry, got {other:?}"),
    };
    retired.service(ModelSource::First, false, false);
    let tombstone = retired.retire(retry).unwrap();
    assert!(retired.advance_merge_frontier(ModelSource::First, SampleTime::new(120)));
    let ledger_before = retired.used.ledger;
    assert_eq!(
        retired.offer_release_at(ModelSource::First, original, Some(SampleTime::new(119))),
        Err(ReleaseOfferError::Order(original))
    );
    assert!(
        retired
            .source_holds
            .iter()
            .any(|hold| hold.id == tombstone.id && hold.retired)
    );
    assert_eq!(retired.used.ledger, ledger_before);
}

#[test]
fn same_key_fifo_retains_accepted_then_refused_occurrences() {
    let mut model = Model::new(limits(3), 4);
    let first = model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("first queue custody");
    let second = model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("second queue custody");
    assert_eq!(model.service(ModelSource::First, true, true), first);
    assert_eq!(model.service(ModelSource::First, false, false), second);
    let first_route = model
        .release(ModelSource::First, input(0x90, 60, 0))
        .expect("velocity-zero release");
    assert_eq!(
        first_route,
        ReleaseRoute {
            id: first,
            raw: true,
            ingress: true
        }
    );
    let second_route = model
        .release(ModelSource::First, input(0x80, 60, 0))
        .expect("refused tombstone release");
    assert_eq!(
        second_route,
        ReleaseRoute {
            id: second,
            raw: false,
            ingress: false
        }
    );
    assert_eq!(model.release(ModelSource::First, input(0x80, 60, 0)), None);
}

#[test]
fn stray_release_from_other_source_cannot_spend_same_key_credit() {
    let mut model = Model::new(limits(1), 2);
    let held = model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("queue custody");
    model.service(ModelSource::First, true, true);
    let foreign = input(0x80, 60, 0);
    assert_eq!(
        model.offer_release(ModelSource::Second, foreign),
        Err(ReleaseOfferError::Unmatched(foreign))
    );
    assert_eq!(model.release(ModelSource::Second, input(0x80, 60, 0)), None);
    assert_eq!(model.used, limits(1));
    assert_eq!(
        model.release(ModelSource::First, input(0x80, 60, 0)),
        Some(ReleaseRoute {
            id: held,
            raw: true,
            ingress: true,
        })
    );
}

#[test]
fn partial_consumer_admission_keeps_each_release_path() {
    let mut model = Model::new(limits(2), 4);
    let raw_only = model
        .submit(ModelSource::First, input(0x90, 61, 100))
        .expect("first queue custody");
    let ingress_only = model
        .submit(ModelSource::First, input(0x90, 61, 100))
        .expect("second queue custody");
    model.service(ModelSource::First, true, false);
    model.service(ModelSource::First, false, true);
    assert_eq!(
        model.release(ModelSource::First, input(0x80, 61, 0)),
        Some(ReleaseRoute {
            id: raw_only,
            raw: true,
            ingress: false
        })
    );
    assert_eq!(
        model.release(ModelSource::First, input(0x80, 61, 0)),
        Some(ReleaseRoute {
            id: ingress_only,
            raw: false,
            ingress: true
        })
    );
    model.settle_fake_raw_release(raw_only).unwrap();
    model.settle_fake_ingress_release(ingress_only);
    assert_eq!(model.used.tracker, 0);
    assert_eq!(model.used.ingress, 0);
}

#[test]
fn reserved_release_traverses_full_source_fifo_after_ordinary_prefix() {
    let mut model = Model::new(limits(1), 4);
    let held = model
        .submit(ModelSource::First, input(0x90, 62, 100))
        .expect("onset and release reservation");
    model.service(ModelSource::First, true, true);
    for _ in 0..3 {
        assert!(model.can_offer_ordinary(ModelSource::First));
        model.offer_ordinary(ModelSource::First);
    }
    assert!(!model.can_offer_ordinary(ModelSource::First));
    assert_eq!(model.release_reservations, [1, 0]);
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 62, 0)),
        Ok(ReleaseOffer::Queued(held))
    );
    assert_eq!(model.release_reservations, [0, 0]);
    assert_eq!(model.rings[ModelSource::First.index()].len(), 4);
    for _ in 0..3 {
        model.service_ordinary(ModelSource::First);
    }
    assert_eq!(
        model.service_release(ModelSource::First),
        ReleaseRoute {
            id: held,
            raw: true,
            ingress: true,
        }
    );
    assert!(model.rings[ModelSource::First.index()].is_empty());
}

#[test]
fn two_same_key_release_reservations_redeem_in_source_order() {
    let mut model = Model::new(limits(2), 4);
    let first = model
        .submit(ModelSource::First, input(0x90, 62, 100))
        .expect("first reserved onset");
    let second = model
        .submit(ModelSource::First, input(0x90, 62, 100))
        .expect("second reserved onset");
    assert_eq!(model.release_reservations, [2, 0]);
    assert!(!model.can_offer_ordinary(ModelSource::First));
    model.service(ModelSource::First, true, true);
    model.service(ModelSource::First, false, false);
    assert!(model.can_offer_ordinary(ModelSource::First));
    model.offer_ordinary(ModelSource::First);
    assert!(model.can_offer_ordinary(ModelSource::First));
    model.offer_ordinary(ModelSource::First);
    assert!(!model.can_offer_ordinary(ModelSource::First));
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 62, 0)),
        Ok(ReleaseOffer::Queued(first))
    );
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x90, 62, 0)),
        Ok(ReleaseOffer::Queued(second))
    );
    assert_eq!(model.release_reservations, [0, 0]);
    assert_eq!(model.rings[ModelSource::First.index()].len(), 4);
    model.service_ordinary(ModelSource::First);
    model.service_ordinary(ModelSource::First);
    assert_eq!(model.service_release(ModelSource::First).id, first);
    assert_eq!(model.service_release(ModelSource::First).id, second);
    assert!(model.rings[ModelSource::First.index()].is_empty());
}

#[test]
fn nondrainable_reservation_shortage_is_not_a_retry() {
    let mut model = Model::new(limits(3), 3);
    let first = model
        .submit(ModelSource::First, input(0x90, 70, 100))
        .expect("first onset");
    model.service(ModelSource::First, true, true);
    let second = model
        .submit(ModelSource::First, input(0x90, 71, 100))
        .expect("second onset");
    model.service(ModelSource::First, true, true);
    assert!(model.rings[ModelSource::First.index()].is_empty());
    assert_eq!(model.release_reservations, [2, 0]);
    let refused = input(0x90, 72, 100);
    assert!(matches!(
        model.submit(ModelSource::First, refused),
        Err(SubmitError::NoCredit(original, NoCreditReason::SourceReserve))
            if original == refused
    ));
    assert_eq!(model.used, limits(2));
    assert!(model.retry_pending[ModelSource::First.index()].is_none());
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original: refused,
                reason: TerminalReason::NoCredit(NoCreditReason::SourceReserve),
            }
        ))
    );
    assert_eq!(model.entries[0].id, first);
    assert_eq!(model.entries[1].id, second);
    assert_eq!(model.release_reservations, [2, 0]);
    assert!(model.host_halted);
    assert_eq!(
        TerminalReason::NoCredit(NoCreditReason::SourceReserve).origin(),
        CauseOrigin::SourceLocal
    );
}

#[test]
fn retry_retains_shared_charge_until_exact_retry_or_retirement() {
    let mut model = Model::new(limits(4), 3);
    let first = model
        .submit(ModelSource::First, input(0x90, 62, 100))
        .expect("first queue custody");
    let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
        Err(SubmitError::Retry(retry)) => retry,
        _ => panic!("full ring must return owned retry"),
    };
    assert_eq!(model.used, limits(2));
    let blocked_release = input(0x80, 62, 0);
    let blocked_token = match model.offer_release(ModelSource::First, blocked_release) {
        Err(ReleaseOfferError::Blocked(token)) => token,
        _ => panic!("release behind retry must retain an owned token"),
    };
    assert_eq!(
        model.release_pending[ModelSource::First.index()]
            .as_ref()
            .map(|pending| pending.input),
        Some(blocked_release)
    );
    let pending_release = input(0x80, 63, 0);
    assert!(!model.can_offer_ordinary(ModelSource::First));
    assert_eq!(model.release_reservations, [1, 0]);
    let retry = match model.retry(retry) {
        Err(RetryError::Blocked(token)) => token,
        _ => panic!("full ring retains blocked token"),
    };
    assert_eq!(model.service(ModelSource::First, true, true), first);
    let stale = RetryToken {
        id: first,
        source: ModelSource::First,
    };
    assert!(matches!(model.retry(stale), Err(RetryError::Stale(_))));
    let wrong_source = RetryToken {
        id: retry.id,
        source: ModelSource::Second,
    };
    assert!(matches!(
        model.retry(wrong_source),
        Err(RetryError::Stale(_))
    ));
    assert_eq!(
        model.retry_pending[ModelSource::First.index()]
            .as_ref()
            .map(|pending| pending.attempt.id),
        Some(retry.id)
    );
    let retried = model.retry(retry).expect("space available");
    assert_eq!(
        model.rings[ModelSource::First.index()]
            .front()
            .and_then(|packet| match packet {
                RingPacket::Onset(attempt) => Some(attempt.input),
                _ => None,
            }),
        Some(input(0x90, 63, 100))
    );
    let wrong_release_token = ReleaseRetryToken {
        id: ReleaseAttemptId(blocked_token.id.0 + 1),
        source: ModelSource::First,
    };
    assert!(matches!(
        model.retry_release(wrong_release_token),
        Err(ReleaseRetryError::Stale(_))
    ));
    let wrong_source_token = ReleaseRetryToken {
        id: blocked_token.id,
        source: ModelSource::Second,
    };
    assert!(matches!(
        model.retry_release(wrong_source_token),
        Err(ReleaseRetryError::Stale(_))
    ));
    assert_eq!(
        model.release_pending[ModelSource::First.index()]
            .as_ref()
            .map(|pending| pending.input),
        Some(blocked_release)
    );
    assert_eq!(
        model.retry_release(blocked_token),
        Ok(ReleaseOffer::Queued(first))
    );
    assert_eq!(model.service(ModelSource::First, false, false), retried);
    assert_eq!(model.service_release(ModelSource::First).id, first);
    assert_eq!(
        model.used,
        Counts {
            tracker: 1,
            ingress: 1,
            results: 2,
            ledger: 2,
        }
    );
    assert_eq!(
        model
            .release(ModelSource::First, pending_release)
            .map(|route| route.id),
        Some(retried)
    );

    let queued = model
        .submit(ModelSource::First, input(0x90, 65, 100))
        .expect("next queue custody");
    let (retired, older_token) = match model.submit(ModelSource::First, input(0x90, 66, 100)) {
        Err(SubmitError::Retry(retry)) => {
            let older_release = input(0x80, 65, 0);
            let older_token = match model.offer_release(ModelSource::First, older_release) {
                Err(ReleaseOfferError::Blocked(token)) => token,
                _ => panic!("older release must wait behind the retry"),
            };
            let stale = RetryToken {
                id: queued,
                source: ModelSource::First,
            };
            assert!(model.retire(stale).is_err());
            (model.retire(retry).expect("exact retirement"), older_token)
        }
        _ => panic!("full ring must return owned retry"),
    };
    assert_eq!(retired.id, OccurrenceId(queued.0 + 1));
    assert_eq!(retired.key.source, ModelSource::First);
    assert_eq!(retired.key.note, MidiNote::new(66).expect("test key"));
    assert_eq!(retired.input, input(0x90, 66, 100));
    assert_eq!(
        retired.returned,
        Counts {
            tracker: 1,
            ingress: 1,
            results: 1,
            ledger: 0,
        }
    );
    assert_eq!(
        model.used,
        Counts {
            tracker: 2,
            ingress: 2,
            results: 3,
            ledger: 4,
        }
    );
    assert_eq!(
        model.retry_release(older_token),
        Ok(ReleaseOffer::Queued(queued))
    );
    assert_eq!(model.service(ModelSource::First, false, false), queued);
    assert_eq!(model.service_release(ModelSource::First).id, queued);
    let retired_release = input(0x80, 66, 0);
    assert_eq!(
        model.offer_release(ModelSource::First, retired_release),
        Ok(ReleaseOffer::Retired(retired.id))
    );
    assert!(
        model
            .submit(ModelSource::First, input(0x90, 67, 100))
            .is_ok()
    );
}

#[test]
fn new_offer_behind_pending_custody_is_terminal_order_fault() {
    for later_is_onset in [false, true] {
        let mut model = Model::new(limits(3), 3);
        model
            .submit(ModelSource::First, input(0x90, 60, 100))
            .expect("earlier onset");
        let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
            Err(SubmitError::Retry(token)) => token,
            _ => panic!("pending onset must wait for ring headroom"),
        };
        let fault_original = if later_is_onset {
            let original = input(0x90, 64, 100);
            assert!(matches!(
                model.submit(ModelSource::First, original),
                Err(SubmitError::Order(returned)) if returned == original
            ));
            original
        } else {
            let first_release = input(0x80, 60, 0);
            let pending_token = match model.offer_release(ModelSource::First, first_release) {
                Err(ReleaseOfferError::Blocked(token)) => token,
                _ => panic!("first release must wait behind onset retry"),
            };
            let later_release = input(0x80, 63, 0);
            assert_eq!(
                model.offer_release(ModelSource::First, later_release),
                Err(ReleaseOfferError::Order(later_release))
            );
            assert!(matches!(
                model.retry_release(pending_token),
                Err(ReleaseRetryError::Halted(_))
            ));
            later_release
        };
        assert!(model.host_halted);
        let retained_fault = Some((
            ModelSource::First,
            TerminalFault {
                original: fault_original,
                reason: TerminalReason::Order,
            },
        ));
        assert_eq!(model.terminal_fault, retained_fault);
        assert_eq!(TerminalReason::Order.origin(), CauseOrigin::SourceLocal);
        let retry = match model.retry(retry) {
            Err(RetryError::Halted(token)) => token,
            _ => panic!("matching retry must report terminal halt"),
        };
        let charged = model.used;
        assert!(matches!(model.retire(retry), Err(RetryError::Halted(_))));
        assert_eq!(model.used, charged);
        assert!(model.retry_pending[ModelSource::First.index()].is_some());
        let after_halt = input(0x90, 65, 100);
        assert!(matches!(
            model.submit(ModelSource::First, after_halt),
            Err(SubmitError::Halted(returned)) if returned == after_halt
        ));
        let later_release = input(0x80, 65, 0);
        assert_eq!(
            model.offer_release(ModelSource::First, later_release),
            Err(ReleaseOfferError::Halted(later_release))
        );
        let peer = input(0x91, 65, 100);
        assert!(matches!(
            model.submit(ModelSource::Second, peer),
            Err(SubmitError::Halted(original)) if original == peer
        ));
        assert_eq!(model.terminal_fault, retained_fault);
    }
}

#[test]
fn onset_behind_pending_release_cannot_overtake_it() {
    let mut model = Model::new(limits(3), 3);
    model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("earlier onset");
    let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
        Err(SubmitError::Retry(token)) => token,
        _ => panic!("later onset must wait for ring headroom"),
    };
    let release_token = match model.offer_release(ModelSource::First, input(0x80, 60, 0)) {
        Err(ReleaseOfferError::Blocked(token)) => token,
        _ => panic!("release must wait behind the onset retry"),
    };
    model.service(ModelSource::First, true, true);
    let retried = model.retry(retry).expect("onset retry can now enter ring");
    assert_eq!(
        model.retry_pending[ModelSource::First.index()]
            .as_ref()
            .map(|pending| pending.attempt.id),
        None
    );
    assert!(model.release_pending[ModelSource::First.index()].is_some());
    let later = input(0x90, 65, 100);
    assert!(matches!(
        model.submit(ModelSource::First, later),
        Err(SubmitError::Order(original)) if original == later
    ));
    assert!(matches!(
        model.retry(RetryToken {
            id: retried,
            source: ModelSource::First,
        }),
        Err(RetryError::Stale(_))
    ));
    assert!(matches!(
        model.retry_release(release_token),
        Err(ReleaseRetryError::Halted(_))
    ));
    assert!(model.release_pending[ModelSource::First.index()].is_some());
}

#[test]
fn release_for_pending_onset_keeps_source_order_on_retry_and_retirement() {
    for retire in [false, true] {
        let mut model = Model::new(limits(2), 3);
        let earlier = model
            .submit(ModelSource::First, input(0x90, 60, 100))
            .expect("earlier queue custody");
        let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
            Err(SubmitError::Retry(token)) => token,
            _ => panic!("pending onset must wait for ring headroom"),
        };
        let pending_input = input(0x90, 63, 0);
        let release_token = match model.offer_release(ModelSource::First, pending_input) {
            Err(ReleaseOfferError::Blocked(token)) => token,
            _ => panic!("pending-key release must be owned"),
        };
        assert_eq!(
            model.release_pending[ModelSource::First.index()]
                .as_ref()
                .map(|pending| pending.input),
            Some(pending_input)
        );
        let release_token = match model.retry_release(release_token) {
            Err(ReleaseRetryError::Blocked(token)) => token,
            _ => panic!("release must wait for earlier onset disposition"),
        };
        if retire {
            let retired = model.retire(retry).expect("retire pending onset");
            let ledger_before = model.used.ledger;
            assert_eq!(
                model.retry_release(release_token),
                Ok(ReleaseOffer::Retired(retired.id))
            );
            assert_eq!(model.used.ledger, ledger_before - 1);
            assert_eq!(model.release_reservations, [1, 0]);
            assert_eq!(model.service(ModelSource::First, true, true), earlier);
        } else {
            assert_eq!(model.service(ModelSource::First, true, true), earlier);
            let retried = model.retry(retry).expect("drained ring headroom");
            assert_eq!(
                model.retry_release(release_token),
                Ok(ReleaseOffer::Queued(retried))
            );
            assert_eq!(model.service(ModelSource::First, true, true), retried);
            assert_eq!(model.service_release(ModelSource::First).id, retried);
        }
        assert!(model.release_pending[ModelSource::First.index()].is_none());
    }
}

#[test]
fn stray_release_waiting_behind_retry_gets_final_unmatched_result() {
    let mut model = Model::new(limits(2), 3);
    model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("earlier onset");
    let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
        Err(SubmitError::Retry(token)) => token,
        _ => panic!("pending onset must wait for ring headroom"),
    };
    let stray = input(0x80, 70, 0);
    let token = match model.offer_release(ModelSource::First, stray) {
        Err(ReleaseOfferError::Blocked(token)) => token,
        _ => panic!("stray release retains source order behind retry"),
    };
    model.service(ModelSource::First, true, true);
    model.retry(retry).expect("drained ring headroom");
    assert_eq!(
        model.retry_release(token),
        Ok(ReleaseOffer::Unmatched(stray))
    );
    assert!(model.release_pending[ModelSource::First.index()].is_none());
    model.service(ModelSource::First, true, true);
    assert!(model.can_offer_ordinary(ModelSource::First));
    model.offer_ordinary(ModelSource::First);
}

#[test]
fn exhausted_release_attempt_id_returns_original_without_queue_custody() {
    let mut model = Model::new(limits(2), 3);
    model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("earlier onset");
    let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
        Err(SubmitError::Retry(token)) => token,
        _ => panic!("pending onset must wait for ring headroom"),
    };
    model.next_release = u64::MAX;
    let original = input(0x80, 63, 0);
    let before = model.used;
    assert_eq!(
        model.offer_release(ModelSource::First, original),
        Err(ReleaseOfferError::IdentityExhausted(original))
    );
    assert_eq!(model.used, before);
    assert!(model.release_pending[ModelSource::First.index()].is_none());
    assert!(model.host_halted);
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original,
                reason: TerminalReason::ReleaseIdentity,
            }
        ))
    );
    assert_eq!(
        TerminalReason::ReleaseIdentity.origin(),
        CauseOrigin::SharedState
    );
    assert_eq!(
        model.retry_pending[ModelSource::First.index()]
            .as_ref()
            .map(|pending| pending.attempt.id),
        Some(retry.id)
    );
    assert!(matches!(model.retry(retry), Err(RetryError::Halted(_))));
}

#[test]
fn exhausted_occurrence_id_takes_no_shared_credit() {
    let mut model = Model::new(limits(2), 3);
    model.next = u64::MAX;
    let refused = input(0x90, 60, 100);
    assert!(matches!(
        model.submit(ModelSource::First, refused),
        Err(SubmitError::NoCredit(original, NoCreditReason::OccurrenceIdentity))
            if original == refused
    ));
    assert_eq!(model.used, limits(0));
    assert!(model.rings[ModelSource::First.index()].is_empty());
    assert!(model.retry_pending[ModelSource::First.index()].is_none());
    assert!(model.host_halted);
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::First,
            TerminalFault {
                original: refused,
                reason: TerminalReason::NoCredit(NoCreditReason::OccurrenceIdentity),
            }
        ))
    );
    assert_eq!(
        TerminalReason::NoCredit(NoCreditReason::OccurrenceIdentity).origin(),
        CauseOrigin::SharedState
    );
}

#[test]
fn shared_credit_refusal_halts_host_and_preserves_other_source_prefix() {
    let mut model = Model::new(limits(1), 2);
    let held = model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("first source owns shared credit");
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::NoCredit(NoCreditReason::Tracker)
    );
    let refused = input(0x91, 60, 100);
    assert!(matches!(
        model.submit(ModelSource::Second, refused),
        Err(SubmitError::NoCredit(original, NoCreditReason::Tracker))
            if original == refused
    ));
    assert_eq!(model.used, limits(1));
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::Second,
            TerminalFault {
                original: refused,
                reason: TerminalReason::NoCredit(NoCreditReason::Tracker),
            }
        ))
    );
    assert_eq!(
        TerminalReason::NoCredit(NoCreditReason::Tracker).origin(),
        CauseOrigin::SharedState
    );
    assert!(matches!(
        model.rings[ModelSource::First.index()].front(),
        Some(RingPacket::Onset(attempt)) if attempt.id == held
    ));
    let later = input(0x90, 60, 100);
    assert!(matches!(
        model.submit(ModelSource::First, later),
        Err(SubmitError::Halted(original)) if original == later
    ));
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 60, 0)),
        Err(ReleaseOfferError::Halted(input(0x80, 60, 0)))
    );
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::Second,
            TerminalFault {
                original: refused,
                reason: TerminalReason::NoCredit(NoCreditReason::Tracker),
            }
        ))
    );
    assert_eq!(model.used, limits(1));
}

#[test]
fn peer_terminal_fault_keeps_both_pending_tokens_and_shared_charge() {
    let mut model = Model::new(limits(2), 3);
    model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("earlier first-source onset");
    let retry = match model.submit(ModelSource::First, input(0x90, 63, 100)) {
        Err(SubmitError::Retry(token)) => token,
        _ => panic!("later first-source onset must retain retry"),
    };
    let release = input(0x80, 60, 0);
    let release_token = match model.offer_release(ModelSource::First, release) {
        Err(ReleaseOfferError::Blocked(token)) => token,
        _ => panic!("release must remain behind onset retry"),
    };
    let refused = input(0x91, 70, 100);
    assert!(matches!(
        model.submit(ModelSource::Second, refused),
        Err(SubmitError::NoCredit(original, NoCreditReason::Tracker))
            if original == refused
    ));
    let charged = model.used;
    let retry = match model.retry(retry) {
        Err(RetryError::Halted(token)) => token,
        _ => panic!("peer halt must stop matching onset retry"),
    };
    assert!(matches!(model.retire(retry), Err(RetryError::Halted(_))));
    assert!(matches!(
        model.retry_release(release_token),
        Err(ReleaseRetryError::Halted(_))
    ));
    assert_eq!(model.used, charged);
    assert!(model.retry_pending[ModelSource::First.index()].is_some());
    assert_eq!(
        model.release_pending[ModelSource::First.index()]
            .as_ref()
            .map(|pending| pending.input),
        Some(release)
    );
    assert!(!model.can_offer_ordinary(ModelSource::First));
    assert!(!model.can_offer_ordinary(ModelSource::Second));
    assert_eq!(
        model.terminal_fault,
        Some((
            ModelSource::Second,
            TerminalFault {
                original: refused,
                reason: TerminalReason::NoCredit(NoCreditReason::Tracker),
            }
        ))
    );
}

#[test]
fn blocked_same_key_release_routes_earlier_ring_onset_before_retired_retry() {
    let mut model = Model::new(limits(2), 3);
    let earlier = model
        .submit(ModelSource::First, input(0x90, 60, 100))
        .expect("earlier same-key onset");
    let retry = match model.submit(ModelSource::First, input(0x90, 60, 100)) {
        Err(SubmitError::Retry(token)) => token,
        _ => panic!("second same-key onset must wait"),
    };
    let release_token = match model.offer_release(ModelSource::First, input(0x80, 60, 0)) {
        Err(ReleaseOfferError::Blocked(token)) => token,
        _ => panic!("same-key release must wait behind retry"),
    };
    let retired = model
        .retire(retry)
        .expect("retired retry retains tombstone");
    assert_eq!(
        model.retry_release(release_token),
        Ok(ReleaseOffer::Queued(earlier))
    );
    assert_eq!(model.service(ModelSource::First, false, false), earlier);
    model.collect_result(earlier).unwrap();
    assert_eq!(model.service_release(ModelSource::First).id, earlier);
    assert_eq!(model.used.ledger, 1);
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 60, 0)),
        Ok(ReleaseOffer::Retired(retired.id))
    );
    assert_eq!(model.used, limits(0));
}

#[test]
fn retired_retry_tombstone_does_not_release_later_same_key_onset() {
    let mut model = Model::new(limits(3), 3);
    let earlier = model
        .submit(ModelSource::First, input(0x90, 65, 100))
        .expect("earlier onset");
    let retry = match model.submit(ModelSource::First, input(0x90, 66, 100)) {
        Err(SubmitError::Retry(token)) => token,
        _ => panic!("second onset must wait for ring headroom"),
    };
    model.service(ModelSource::First, true, true);
    let retired = model.retire(retry).expect("retire pending onset");
    assert_eq!(model.used.ledger, 2);
    assert_eq!(
        model
            .release(ModelSource::First, input(0x80, 65, 0))
            .map(|route| route.id),
        Some(earlier)
    );
    let later = model
        .submit(ModelSource::First, input(0x90, 66, 100))
        .expect("later same-key onset");
    model.service(ModelSource::First, true, true);
    assert_eq!(model.used.ledger, 3);
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 66, 0)),
        Ok(ReleaseOffer::Retired(retired.id))
    );
    assert_eq!(model.used.ledger, 2);
    assert_eq!(model.release_reservations, [1, 0]);
    assert_eq!(
        model.offer_release(ModelSource::First, input(0x80, 66, 0)),
        Ok(ReleaseOffer::Queued(later))
    );
    assert_eq!(model.service_release(ModelSource::First).id, later);
}

#[test]
fn cross_source_credit_waits_for_consumer_settlement_after_result_collection() {
    let mut model = Model::new(limits(1), 2);
    let held = model
        .submit(ModelSource::First, input(0x90, 67, 100))
        .expect("first queue custody");
    model.service(ModelSource::First, true, true);
    model.collect_result(held).unwrap();
    assert_eq!(
        model.used,
        Counts {
            tracker: 1,
            ingress: 1,
            results: 0,
            ledger: 1,
        }
    );
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::NoCredit(NoCreditReason::Tracker)
    );
    let route = model
        .release(ModelSource::First, input(0x80, 67, 0))
        .expect("held release");
    assert_eq!(route.id, held);
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::NoCredit(NoCreditReason::Tracker)
    );
    model.settle_fake_raw_release(held).unwrap();
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::NoCredit(NoCreditReason::Ingress)
    );
    model.settle_fake_ingress_release(held);
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::Ready
    );
    assert!(
        model
            .submit(ModelSource::Second, input(0x91, 67, 100))
            .is_ok()
    );
}

#[test]
fn refused_onset_keeps_ledger_cell_after_result_collection() {
    let mut model = Model::new(limits(1), 2);
    let refused = model
        .submit(ModelSource::First, input(0x90, 68, 100))
        .expect("queue custody");
    model.service(ModelSource::First, false, false);
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::NoCredit(NoCreditReason::Results)
    );
    model.collect_result(refused).unwrap();
    assert_eq!(
        model.used,
        Counts {
            tracker: 0,
            ingress: 0,
            results: 0,
            ledger: 1,
        }
    );
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::NoCredit(NoCreditReason::Ledger)
    );
    assert_eq!(
        model.release(ModelSource::First, input(0x80, 68, 0)),
        Some(ReleaseRoute {
            id: refused,
            raw: false,
            ingress: false,
        })
    );
    assert_eq!(model.used, limits(0));
    assert_eq!(
        model.onset_preflight(ModelSource::Second),
        OnsetPreflight::Ready
    );
    assert!(
        model
            .submit(ModelSource::Second, input(0x91, 69, 100))
            .is_ok()
    );
}

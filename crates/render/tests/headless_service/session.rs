//! One client, its handles and disconnects.
use super::*;

#[test]
fn mcp_inv_001_single_client_refuses_second_attachment_allows_local_edits_and_rejects_foreign_handles()
 {
    assert!(matches!(
        RequestId::try_new(0),
        Err(ServiceError::InvalidRequest(_))
    ));
    let (service, pattern_id, _) = open_reference_service();
    let mut host = LocalServiceHost::try_new(service, HostDeliveryLimits::default()).unwrap();

    let session = host.attach(ServiceGrants::READ_ONLY_INSPECTION).unwrap();
    // Second attachment refused during normal operation without disturbing incumbent.
    assert_eq!(
        host.attach(ServiceGrants::READ_ONLY_INSPECTION),
        Err(ServiceError::ClientAlreadyAttached)
    );
    assert!(host.is_attached());

    // Local/GUI operator can edit the shared document owner during normal attachment.
    let local_rev0 = host.owner().read().snapshot().revision().expected();
    assert_eq!(
        host.owner_mut()
            .execute(local_rev0, AtomicEdit::single(note_op(pattern_id, 0, 60)))
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );

    // Stall the incumbent writer: second attachment STILL refused, while local/GUI operator
    // can STILL edit freely (`ADR-0109`).
    host.set_output_stalled(true, MonotonicInstant::from_millis(1_000))
        .unwrap();
    assert_eq!(
        host.attach(ServiceGrants::READ_ONLY_INSPECTION),
        Err(ServiceError::ClientAlreadyAttached)
    );
    let local_rev1 = host.owner().read().snapshot().revision().expected();
    assert_eq!(
        host.owner_mut()
            .execute(local_rev1, AtomicEdit::single(note_op(pattern_id, 120, 62)))
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );

    // Foreign handle from a separate host instance is rejected.
    let (other_service, _, _) = open_reference_service();
    let mut other_host =
        LocalServiceHost::try_new(other_service, HostDeliveryLimits::default()).unwrap();
    let foreign_session = other_host
        .attach(ServiceGrants::READ_ONLY_INSPECTION)
        .unwrap();
    assert_eq!(
        host.submit(foreign_session, ServiceRequest::ProjectOverview),
        Err(ServiceError::SessionInvalid)
    );

    // Disconnect permanently ends this host's single session lifetime; no reattachment allowed.
    host.disconnect(session).unwrap();
    assert!(!host.is_attached());
    assert_eq!(
        host.attach(ServiceGrants::READ_ONLY_INSPECTION),
        Err(ServiceError::SessionLifetimeEnded)
    );
    assert_eq!(
        host.submit(session, ServiceRequest::ProjectOverview),
        Err(ServiceError::SessionInvalid)
    );
}

#[test]
fn mcp_inv_004_short_write_disconnect_after_peek_preserves_commit_and_reconciliation_state() {
    let (service, pattern_id, _) = open_reference_service();
    let mut host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let session = host.attach(full_test_grants()).unwrap();
    let rev0 = host.owner().read().snapshot().revision().expected();
    let notes_before = host.owner().read().snapshot().document().data().patterns[0]
        .notes
        .len();

    let SubmitOutcome::Admitted { request_id: r1 } = host
        .submit(
            session,
            ServiceRequest::ExecuteEdit {
                expected: rev0,
                operation: note_op(pattern_id, 0, 67),
            },
        )
        .unwrap()
    else {
        panic!("expected admitted");
    };
    let _ = host
        .submit(
            session,
            ServiceRequest::ExecuteEdit {
                expected: rev0,
                operation: note_op(pattern_id, 120, 69),
            },
        )
        .unwrap();

    // Commit edit #1; simultaneous cancel AFTER commit returns AlreadyCompletedOrUnknown.
    host.dispatch_next().unwrap();
    assert_eq!(
        host.cancel(session, r1).unwrap(),
        CancelOutcome::AlreadyCompletedOrUnknown
    );
    // Writer peeks reply #1 and encounters a pipe failure BEFORE ack_reply_delivered!
    assert_eq!(
        host.peek_next_reply(session).unwrap().unwrap().request_id,
        r1
    );
    host.observe_peer_hangup();

    // Owner's live document retains committed edit #1, and teardown STILL counts the
    // unacknowledged peeked reply as undelivered + uncertain!
    let notes_after = host.owner().read().snapshot().document().data().patterns[0]
        .notes
        .len();
    assert_eq!(notes_after, notes_before + 1);
    let recon = host.reconcile_live_state();
    assert_eq!(recon.counters.committed, 1);
    assert_eq!(recon.counters.undelivered_outcomes, 1);
    assert_eq!(recon.counters.cancelled, 1);
    assert_eq!(recon.uncertain_commits, 1);
}

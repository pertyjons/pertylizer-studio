//! Hard ceilings, custody and stalls.
use super::*;

#[test]
fn mcp_inv_003_hard_ceilings_heap_budget_two_phase_reply_custody_staging_denial_and_stall_expiry() {
    // Hard normative ceilings AND minimum representable reply floor are enforced!
    assert!(RequestByteBudget::new(MAX_REQUEST_BYTES + 1).is_err());
    assert!(ReplyByteBudget::new(MAX_REPLY_BYTES + 1).is_err());
    assert!(ReplyByteBudget::new(MIN_REPLY_BYTES - 1).is_err());
    assert!(StallTimeout::from_millis(MAX_STALL_EXPIRY_MS + 1).is_err());

    let (service, pattern_id, _) = open_reference_service();
    let mut host = LocalServiceHost::try_new(service, HostDeliveryLimits::default()).unwrap();
    let session = host.attach(ServiceGrants::READ_ONLY_INSPECTION).unwrap();

    // Owned heap payload exceeding 64 KiB is rejected BEFORE staging or admission!
    let huge_order: Vec<NoteId> = (1u64..=10_000)
        .map(|i| NoteId::try_from(i).unwrap())
        .collect();
    let rev = host.owner().read().snapshot().revision().expected();
    assert!(matches!(
        host.submit(
            session,
            ServiceRequest::ExecuteEdit {
                expected: rev,
                operation: ProjectOperation::Musical(MusicalEdit::SetNoteOrder {
                    pattern: PatternTarget::Existing(pattern_id),
                    order: huge_order,
                }),
            },
        ),
        Err(ServiceError::RequestTooLarge { .. })
    ));

    // Pipeline 32 requests -> all 32 admitted, 33rd rests in single staging buffer,
    // 34th returns AdmissionPaused without disconnecting.
    let mut ids = Vec::new();
    for _ in 0..MAX_FIFO_SLOTS {
        match host
            .submit(session, ServiceRequest::ProjectOverview)
            .unwrap()
        {
            SubmitOutcome::Admitted { request_id } => ids.push(request_id),
            SubmitOutcome::Staged { .. } => panic!("first 32 must be admitted"),
        }
    }
    assert_eq!(host.occupied_slots(), MAX_FIFO_SLOTS);
    let staged_id = match host
        .submit(session, ServiceRequest::ProjectOverview)
        .unwrap()
    {
        SubmitOutcome::Staged { request_id } => request_id,
        SubmitOutcome::Admitted { .. } => panic!("33rd must stage"),
    };
    assert!(host.has_staged_request());
    assert_eq!(
        host.submit(session, ServiceRequest::ProjectOverview),
        Err(ServiceError::AdmissionPaused)
    );

    // Cancel request #2 while queue is full -> confirmed only when owner reaches it!
    assert_eq!(
        host.cancel(session, ids[1]).unwrap(),
        CancelOutcome::CancelRequested
    );
    assert_eq!(host.counters().cancelled, 0);

    // Dispatch request #1 and PEEK only: slot stays occupied and 33rd stays staged until ACK!
    assert_eq!(host.dispatch_next().unwrap(), Some(ids[0]));
    let peeked = host.peek_next_reply(session).unwrap().unwrap();
    assert_eq!(peeked.request_id, ids[0]);
    assert!(host.has_staged_request());
    assert_eq!(host.occupied_slots(), MAX_FIFO_SLOTS);

    // Now ACK reply #1 -> releases slot and promotes staged 33rd request!
    let r1 = host
        .ack_reply_delivered(session, ids[0], MonotonicInstant::from_millis(10))
        .unwrap();
    assert_eq!(r1.request_id, ids[0]);
    assert!(r1.outcome.is_ok());
    assert!(!host.has_staged_request());
    assert_eq!(host.occupied_slots(), MAX_FIFO_SLOTS);

    // Dispatch request #2 -> owner confirms Cancelled in exact FIFO order before #3!
    assert_eq!(host.dispatch_next().unwrap(), Some(ids[1]));
    let r2 = deliver_next(&mut host, session, 20);
    assert_eq!(r2.request_id, ids[1]);
    assert_eq!(r2.outcome, Err(ServiceError::Cancelled));
    assert_eq!(host.counters().cancelled, 1);

    // Drain remaining 30 + promoted 33rd request and verify strict FIFO ordering!
    let mut delivered = Vec::new();
    while host.dispatch_next().unwrap().is_some() {
        while host.peek_next_reply(session).unwrap().is_some() {
            delivered.push(deliver_next(&mut host, session, 30).request_id);
        }
    }
    assert_eq!(delivered.len(), 31);
    assert_eq!(*delivered.last().unwrap(), staged_id);

    // Denial after staged resumption: stall output, stage a request, revoke grants while
    // staged, clear stall -> staged request promotes and receives Denied!
    host.set_output_stalled(true, MonotonicInstant::from_millis(100))
        .unwrap();
    let SubmitOutcome::Staged {
        request_id: denied_staged,
    } = host
        .submit(session, ServiceRequest::ProjectOverview)
        .unwrap()
    else {
        panic!("expected staged while output stalled");
    };
    host.revoke_grants(ServiceGrants::NONE).unwrap();
    host.set_output_stalled(false, MonotonicInstant::from_millis(200))
        .unwrap();
    assert!(!host.has_staged_request());
    assert_eq!(host.dispatch_next().unwrap(), Some(denied_staged));
    assert!(matches!(
        deliver_next(&mut host, session, 210).outcome,
        Err(ServiceError::Denied(_))
    ));

    // Fixed stall expiry: trickle progress does NOT reset deadline, AND a late recovery
    // `set_output_stalled(false, 6000)` AFTER expiry STILL disconnects!
    host.set_output_stalled(true, MonotonicInstant::from_millis(1_000))
        .unwrap();
    host.set_output_stalled(true, MonotonicInstant::from_millis(3_500))
        .unwrap();
    host.check_stall_expiry(MonotonicInstant::from_millis(5_999))
        .unwrap();
    assert!(host.is_attached());
    assert_eq!(
        host.set_output_stalled(false, MonotonicInstant::from_millis(6_000)),
        Err(ServiceError::StallTimeoutDisconnected)
    );
    assert!(!host.is_attached());

    // Independent peer hangup under saturation abandons staging and cancels queued work.
    let (service, _, _) = open_reference_service();
    let mut hangup_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            slots: SlotCapacity::new(2).unwrap(),
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let h_session = hangup_host
        .attach(ServiceGrants::READ_ONLY_INSPECTION)
        .unwrap();
    let _ = hangup_host
        .submit(h_session, ServiceRequest::ProjectOverview)
        .unwrap();
    let _ = hangup_host
        .submit(h_session, ServiceRequest::ProjectOverview)
        .unwrap();
    let _ = hangup_host
        .submit(h_session, ServiceRequest::ProjectOverview)
        .unwrap(); // staged!
    assert!(hangup_host.has_staged_request());
    hangup_host.observe_peer_hangup();
    assert!(!hangup_host.is_attached());
    let counters = hangup_host.counters();
    assert_eq!(counters.abandoned_staging, 1);
    assert_eq!(counters.cancelled, 2);

    // Stale pagination cursor refuses without pinning an old snapshot (`MCP-INV-003`).
    let (service, _, _) = open_reference_service();
    let mut page_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    for idx in 1..=3 {
        let rev = page_host.owner().read().snapshot().revision().expected();
        let _ = page_host
            .owner_mut()
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::CreatePattern(PatternDraft {
                    name: format!("Pat {idx}"),
                    description: String::new(),
                    length: ClipLength::try_from(480).unwrap(),
                    notes: Vec::new(),
                    note_graph: None,
                })),
            )
            .unwrap();
    }
    let p_session = page_host
        .attach(ServiceGrants::READ_ONLY_INSPECTION)
        .unwrap();
    let rev_a = page_host.owner().read().snapshot().revision().expected();
    let _ = page_host
        .submit(
            p_session,
            ServiceRequest::ListPatterns {
                expected: rev_a,
                cursor: None,
                page_size: PageSize::new(2).unwrap(),
            },
        )
        .unwrap();
    page_host.dispatch_next().unwrap();
    let ServiceResponse::Patterns(page1) =
        deliver_next(&mut page_host, p_session, 0).outcome.unwrap()
    else {
        panic!("expected Patterns page");
    };
    assert_eq!(page1.total.get(), 4);
    assert_eq!(page1.items.len(), 2);
    let cursor = page1.next.expect("must have next cursor");

    // Local edit advances revision -> using old cursor MUST fail StaleRevision!
    let _ = page_host
        .owner_mut()
        .execute(rev_a, AtomicEdit::single(note_op(pattern_id, 0, 60)))
        .unwrap();
    let rev_b = page_host.owner().read().snapshot().revision().expected();
    let _ = page_host
        .submit(
            p_session,
            ServiceRequest::ListPatterns {
                expected: rev_b,
                cursor: Some(cursor),
                page_size: PageSize::new(2).unwrap(),
            },
        )
        .unwrap();
    page_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut page_host, p_session, 0).outcome,
        Err(ServiceError::StaleRevision { .. })
    ));
}

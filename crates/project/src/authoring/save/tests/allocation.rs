//! Recovery line allocation and abandonment.
use super::*;

#[test]
fn failed_line_allocation_requires_explicit_retry_and_never_blocks_manual_save() {
    let mut host = host();
    let application = application();
    let id = host.register_new(&application).unwrap();
    let seed = host
        .state(host.session_index(&id).unwrap())
        .unwrap()
        .recovery_seed
        .unwrap();
    assert!(host.backend.allocated_seeds.is_empty());
    host.backend.fail_probe = true;
    let _request = request(&mut host, &id, &application, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&id).unwrap_err().cause,
        SaveError::Backend(TestError::Injected)
    ));
    let calls = host.backend.recovery_calls;
    assert!(
        host.observe(&id, &application)
            .unwrap()
            .recovery_allocation_failed
    );
    let _request = request(&mut host, &id, &application, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&id).unwrap_err().cause,
        SaveError::RecoveryUnavailable
    ));
    assert_eq!(host.backend.recovery_calls, calls);
    initial_save(&mut host, &id, &application, "save-with-failed-allocation");
    assert_eq!(host.backend.recovery_calls, calls);
    host.backend.fail_probe = false;
    host.retry_recovery_allocation(&id).unwrap();
    let _request = request(&mut host, &id, &application, SaveIntent::Autosave);
    let _publication = publish(&mut host, &id);
    assert_eq!(host.backend.allocated_seeds, vec![seed, seed]);
    assert!(
        !host
            .observe(&id, &application)
            .unwrap()
            .recovery_allocation_failed
    );
}

#[test]
fn abandoning_inspection_frees_capacity_without_touching_files_or_another_offer() {
    let mut configured = limits();
    configured.recovery_inspections = RecoverySlotCount::new(2);
    let mut host = SaveHost::new(MemoryBackend::default(), configured).unwrap();
    let application = application();
    let first = path("recovery/abandoned-inspection");
    host.backend.seed(&first, &application);
    host.backend.offered = Some(first.as_path().into());
    host.backend.offered_kind = Some(RecoveryOfferKind::Inspection);
    assert!(matches!(
        host.offer_recovery().unwrap(),
        RecoveryDiscovery::Inspection(_)
    ));
    let inspection = host.recovery_inspections().next().unwrap();
    let second = path("recovery/unanswered");
    host.backend.seed(&second, &application);
    host.backend.offered = Some(second.as_path().into());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    let calls = host.backend.recovery_calls;
    let receipt = host.abandon_recovery(&inspection).unwrap();
    assert_eq!(receipt.recovery, inspection);
    assert!(receipt.session.is_none());
    assert_eq!(host.backend.recovery_calls, calls);
    assert!(host.backend.files.contains_key(first.as_path()));
    assert_eq!(host.offer, Some(offer.incarnation));
    assert!(matches!(
        host.retry_cleanup(&inspection),
        Err(SaveError::ExpiredRecovery)
    ));
    let _abandoned = host.abandon_recovery(&offer).unwrap();
    host.backend.offered = Some(second.as_path().into());
    assert!(matches!(
        host.offer_recovery().unwrap(),
        RecoveryDiscovery::Offer(_)
    ));
}

#[test]
fn abandoning_closed_cleanup_releases_the_slot_and_preserves_its_capture() {
    let mut configured = limits();
    configured.recovery_slots = RecoverySlotCount::new(1);
    let mut host = SaveHost::new(MemoryBackend::default(), configured).unwrap();
    let application = application();
    let session = host.register_new(&application).unwrap();
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    host.backend.fail_cleanup = true;
    let closed = host
        .close(&session, &application, CloseDisposition::Discard)
        .unwrap();
    assert!(matches!(closed.cleanup[0], RecoveryCleanup::Failed { .. }));
    let cleanup = host.pending_cleanup().next().unwrap();
    let retained = host.backend.files.len();
    let receipt = host.abandon_recovery(&cleanup).unwrap();
    assert!(receipt.session.is_none());
    assert_eq!(host.backend.files.len(), retained);
    assert!(host.pending_cleanup().next().is_none());
    let next = host.register_new(&application).unwrap();
    let _request = request(&mut host, &next, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &next);
    assert_eq!(host.backend.files.len(), retained + 1);
}

#[test]
fn abandoning_a_live_line_requires_explicit_retry_and_preserves_manual_saves() {
    let mut host = host();
    let application = application();
    let session = host.register_new(&application).unwrap();
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    let old = host.session_recovery(&session).unwrap().unwrap();
    let receipt = host.abandon_recovery(&old).unwrap();
    assert_eq!(receipt.session.as_ref(), Some(&session));
    let calls = host.backend.recovery_calls;
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::RecoveryUnavailable
    ));
    initial_save(&mut host, &session, &application, "save-after-abandonment");
    assert_eq!(host.backend.recovery_calls, calls);
    assert!(host.session_recovery(&session).unwrap().is_none());
    let retained = host.backend.files.len();
    host.retry_recovery_allocation(&session).unwrap();
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    assert_ne!(host.session_recovery(&session).unwrap().unwrap(), old);
    assert_eq!(host.backend.files.len(), retained + 1);
    assert_eq!(host.backend.allocated_seeds.len(), 2);
    assert_ne!(
        host.backend.allocated_seeds[0],
        host.backend.allocated_seeds[1]
    );
    assert!(matches!(
        host.abandon_recovery(&old),
        Err(SaveError::ExpiredRecovery)
    ));
}

#[test]
fn failed_partial_allocation_can_be_explicitly_abandoned_without_cache_io() {
    let mut host = host();
    let application = application();
    let session = host.register_new(&application).unwrap();
    assert!(matches!(
        host.abandon_recovery_allocation(&session),
        Err(SaveError::NoFailedRecoveryAllocation)
    ));
    host.backend.fail_probe = true;
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    assert!(host.publish_next(&session).is_err());
    let calls = host.backend.recovery_calls;
    host.retry_recovery_allocation(&session).unwrap();
    let receipt = host.abandon_recovery_allocation(&session).unwrap();
    assert_eq!(receipt.session, session);
    assert_eq!(receipt.seed, host.backend.allocated_seeds[0]);
    assert_eq!(host.backend.recovery_calls, calls);
    assert!(
        host.observe(&session, &application)
            .unwrap()
            .recovery_allocation_failed
    );
    assert!(matches!(
        host.abandon_recovery_allocation(&session),
        Err(SaveError::NoFailedRecoveryAllocation)
    ));
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::RecoveryUnavailable
    ));
    assert_eq!(host.backend.recovery_calls, calls);
    host.backend.fail_probe = false;
    host.retry_recovery_allocation(&session).unwrap();
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    assert_ne!(host.backend.allocated_seeds[1], receipt.seed);
    assert!(matches!(
        host.abandon_recovery_allocation(&session),
        Err(SaveError::NoFailedRecoveryAllocation)
    ));
}

#[test]
fn closing_or_replacing_reports_a_failed_allocation_even_after_retry_is_requested() {
    for replace in [false, true] {
        let mut host = host();
        let application = application();
        let session = host.register_new(&application).unwrap();
        host.backend.fail_probe = true;
        let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
        assert!(host.publish_next(&session).is_err());
        let seed = host.backend.allocated_seeds[0];
        host.retry_recovery_allocation(&session).unwrap();
        let calls = host.backend.recovery_calls;
        let closed = if replace {
            host.replace_new::<_, ()>(&session, &application, CloseDisposition::Discard, || {
                Ok(crate::authoring::operations::tests::core())
            })
            .unwrap()
            .closed
        } else {
            host.close(&session, &application, CloseDisposition::Discard)
                .unwrap()
        };
        let abandoned = closed.abandoned_allocation.unwrap();
        assert_eq!(abandoned.seed, seed);
        assert_eq!(abandoned.session, session);
        assert_eq!(host.backend.recovery_calls, calls);
    }
}

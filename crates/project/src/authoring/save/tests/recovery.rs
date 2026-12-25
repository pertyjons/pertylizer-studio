//! Recovery offers, inspection and policy.
use super::*;

#[test]
fn independent_untitled_sessions_never_share_a_recovery_line() {
    let mut host = host();
    let first = application();
    let second = application();
    let a = host.register_new(&first).unwrap();
    let b = host.register_new(&second).unwrap();
    for (id, application) in [(&a, &first), (&b, &second)] {
        let _request = request(&mut host, id, application, SaveIntent::Autosave);
        let _published = publish(&mut host, id);
    }
    let a_line = session_line(&host, &a);
    let b_line = session_line(&host, &b);
    assert_ne!(a_line, b_line);
    let _closed = host.close(&a, &first, CloseDisposition::Discard).unwrap();
    assert!(!host.backend.files.contains_key(a_line.as_path()));
    assert!(host.backend.files.contains_key(b_line.as_path()));
}

#[test]
fn unavailable_cache_does_not_enter_manual_save_or_unrelated_close() {
    let mut host = host();
    let application = application();
    let id = host.register_new(&application).unwrap();
    host.backend.fail_probe = true;
    let before = host.backend.recovery_calls;
    initial_save(&mut host, &id, &application, "cache-unavailable");
    let closed = host
        .close(&id, &application, CloseDisposition::Clean)
        .unwrap();
    assert!(closed.warning.is_none());
    assert!(closed.cleanup.is_empty());
    assert_eq!(host.backend.recovery_calls, before);
}

#[test]
fn unrelated_recovery_files_do_not_consume_manual_path_storage() {
    let mut host = host();
    let application = application();
    let id = host.register_new(&application).unwrap();
    let old = host.backend.historical_line(None).unwrap();
    host.backend.seed(
        &SavePath::try_from(old.as_path().to_path_buf()).unwrap(),
        &application,
    );
    let before = host.retained_storage_bytes().unwrap();
    let destination = path("independent-manual");
    // Manual publication reserves one destination witness before the write,
    // even when a durable result will let the host discard that reservation.
    let exact = before
        .add(destination.storage().unwrap())
        .unwrap()
        .add(bytes::<(SavePath, Option<crate::format::PublicationId>)>(1).unwrap())
        .unwrap();
    let _request = request(
        &mut host,
        &id,
        &application,
        SaveIntent::SaveAs(destination),
    );
    host.limits.storage = exact;
    let published = publish(&mut host, &id);
    assert!(published.cleanup.is_empty());
    assert!(host.backend.files.contains_key(old.as_path()));
    assert!(host.retained_storage_bytes().unwrap() <= exact);
}

#[test]
fn backend_head_capability_refuses_a_newer_head_without_deleting_it() {
    let mut host = host();
    let application = application();
    let id = host.register_new(&application).unwrap();
    let _auto = request(&mut host, &id, &application, SaveIntent::Autosave);
    let _written = publish(&mut host, &id);
    let row = host.recovery.iter_mut().flatten().next().unwrap();
    row.retiring = true;
    let incarnation = row.incarnation;
    let location = row.line.as_path().to_path_buf();
    let bytes = host.backend.files[&location].clone();
    host.backend.heads.insert(location.clone(), TestHead(999));
    let token = host.recovery_id(incarnation);
    let calls = host.backend.retired.len();
    assert!(matches!(
        host.retry_cleanup(&token).unwrap(),
        RecoveryCleanup::Failed {
            error: TestError::Payload,
            ..
        }
    ));
    assert_eq!(host.backend.retired.len(), calls);
    assert_eq!(host.backend.files[&location], bytes);
    assert_eq!(host.backend.heads[&location], TestHead(999));
}

#[test]
fn recovered_counter_exhaustion_preserves_offer_and_refuses_before_instance_mint() {
    let mut host = host();
    let data = application();
    let slot = host.backend.historical_line(None).unwrap();
    let bytes = serde_json::to_vec(data.read().snapshot().document()).unwrap();
    host.backend
        .files
        .insert(slot.as_path().to_path_buf(), bytes.clone());
    host.backend.offered = Some(slot.as_path().to_path_buf());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    host.last_recovery = RecoveryIncarnation(u64::MAX);
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    for _ in 0..8 {
        assert!(matches!(
            host.open_recovered::<()>(&offer, &mut instances, application_limits()),
            Err(SaveError::CounterExhausted)
        ));
    }
    assert_eq!(instances.registered_count().get(), 0);
    assert!(host.sessions.iter().all(|slot| slot.state.is_none()));
    assert_eq!(host.offer, Some(offer.incarnation));
    assert_eq!(host.backend.files[slot.as_path()], bytes);
}

#[test]
fn disabled_recovery_preserves_manual_files_and_never_calls_recovery_backend() {
    let mut grants = limits();
    grants.recovery_slots = RecoverySlotCount::new(0);
    let backend = MemoryBackend {
        recovery_policy: RecoveryPolicy::Disabled,
        ..MemoryBackend::default()
    };
    let mut host = SaveHost::new(backend, grants).unwrap();
    let application = application();
    let session = host.register_new(&application).unwrap();
    assert!(matches!(
        host.offer_recovery().unwrap(),
        RecoveryDiscovery::Exhausted
    ));
    assert!(matches!(
        host.request(
            &session,
            &application,
            application.read().snapshot().revision().expected(),
            SaveIntent::Autosave
        ),
        Err(SaveError::RecoveryUnavailable)
    ));
    assert!(host.publish_next(&session).unwrap().is_none());
    for intent in [
        SaveIntent::SaveAs(path("native.ptz.zip")),
        SaveIntent::Save,
        SaveIntent::ExportCopy(path("copy.ptz.zip")),
    ] {
        let request = host
            .request(
                &session,
                &application,
                application.read().snapshot().revision().expected(),
                intent,
            )
            .unwrap();
        let publication = host.publish_next(&session).unwrap().unwrap();
        assert_eq!(publication.request, request);
        assert!(publication.cleanup.is_empty());
        assert_eq!(
            host.observe(&session, &application).unwrap().dirty,
            DirtyState::Clean
        );
    }
    let closed = host
        .close(&session, &application, CloseDisposition::Discard)
        .unwrap();
    assert_eq!(host.backend.recovery_calls, 0);
    assert_eq!(host.backend.writes.len(), 3);
    assert!(closed.cleanup.is_empty());
    assert!(closed.warning.is_none());
}

#[test]
fn disabled_recovery_policy_is_fixed_at_construction_and_allows_distinct_untitled_documents() {
    let backend = MemoryBackend {
        recovery_policy: RecoveryPolicy::Disabled,
        ..MemoryBackend::default()
    };
    let mut host = SaveHost::new(backend, limits()).unwrap();
    let first = application();
    let second = application();
    let first_session = host.register_new(&first).unwrap();
    let second_session = host.register_new(&second).unwrap();
    host.backend.recovery_policy = RecoveryPolicy::Enabled;
    assert!(matches!(
        host.offer_recovery().unwrap(),
        RecoveryDiscovery::Exhausted
    ));
    for (session, application) in [(&first_session, &first), (&second_session, &second)] {
        assert!(matches!(
            host.request(
                session,
                application,
                application.read().snapshot().revision().expected(),
                SaveIntent::Autosave
            ),
            Err(SaveError::RecoveryUnavailable)
        ));
        let closed = host
            .close(session, application, CloseDisposition::Discard)
            .unwrap();
        assert!(closed.cleanup.is_empty());
        assert!(closed.warning.is_none());
    }
    assert_eq!(host.backend.recovery_calls, 0);
}

#[test]
fn recovered_capture_publication_never_becomes_manual_saved_authority() {
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(32));
    let mut host = host();
    let seed = application();
    let slot = host.backend.historical_line(None).unwrap();
    host.backend.seed(
        &SavePath::try_from(slot.as_path().to_path_buf()).unwrap(),
        &seed,
    );
    let capture = crate::format::PublicationId::from([9; 32]);
    host.backend
        .publications
        .insert(slot.as_path().into(), capture);
    assert_eq!(
        host.backend.decode(slot.as_path()).unwrap().publication(),
        Some(capture)
    );
    host.backend.offered = Some(slot.as_path().into());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    let recovered = host
        .open_recovered::<()>(&offer, &mut instances, application_limits())
        .unwrap();
    let observed = host
        .observe(&recovered.session, &recovered.application)
        .unwrap();
    assert_eq!(observed.saved_publication, None);
    assert_eq!(observed.recovery_base_publication, None);
    assert_eq!(
        observed.saved_marker_validity,
        SavedMarkerValidity::NoMarker
    );
    assert_eq!(observed.dirty, DirtyState::Unsaved);
}

#[test]
fn uncertain_autosave_retains_the_returned_capability_for_the_next_mutation() {
    let mut host = host();
    let application = application();
    let session = host.register_new(&application).unwrap();
    host.backend.uncertain_write = true;
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::RecoveryUncertain {
            source: TestError::Injected,
            ..
        }
    ));
    let uncertain = host.session_recovery(&session).unwrap().unwrap();
    let row = host
        .recovery
        .iter()
        .flatten()
        .find(|row| row.incarnation == uncertain.incarnation)
        .unwrap();
    assert_eq!(
        row.head.as_ref(),
        host.backend.heads.get(row.line.as_path())
    );
    assert!(row.present);
    host.backend.uncertain_write = false;
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    assert_ne!(host.session_recovery(&session).unwrap().unwrap(), uncertain);
}

pub(super) fn ordinary_offer(discovery: RecoveryDiscovery) -> RecoveryId {
    let RecoveryDiscovery::Offer(id) = discovery else {
        panic!("ordinary offer expected: {discovery:?}");
    };
    id
}

#[test]
fn discovery_distinguishes_inspection_from_exhaustion_before_a_later_offer() {
    let mut host = host();
    let application = application();
    let first = path("recovery/discovery-inspection");
    host.backend.seed(&first, &application);
    host.backend.offered = Some(first.as_path().into());
    host.backend.offered_kind = Some(RecoveryOfferKind::Inspection);
    let RecoveryDiscovery::Inspection(inspection) = host.offer_recovery().unwrap() else {
        panic!("inspection must not look exhausted");
    };
    let second = path("recovery/discovery-offer");
    host.backend.seed(&second, &application);
    host.backend.offered = Some(second.as_path().into());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    let _discarded = host.discard_offer(&offer).unwrap();
    assert!(matches!(
        host.offer_recovery().unwrap(),
        RecoveryDiscovery::Exhausted
    ));
    assert_eq!(
        host.recovery_inspections().collect::<Vec<_>>(),
        vec![inspection]
    );
}

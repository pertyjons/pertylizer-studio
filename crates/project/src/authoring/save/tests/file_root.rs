//! Root authority and request provenance controls; no frontend retirement witness.
use super::*;
fn root(instances: usize) -> ProjectFileRoot<MemoryBackend> {
    let mut backend = MemoryBackend::default();
    let data = application();
    backend.seed(&path("native-a"), &data);
    backend.seed(&path("native-b"), &data);
    backend.seed(&path("native-c"), &data);
    ProjectFileRoot::new(backend, limits(), OpenInstanceCount::new(instances)).unwrap()
}
#[test]
fn root_keeps_one_mint_across_initial_native_and_recovered_lifetimes() {
    let mut backend = MemoryBackend::default();
    let data = application();
    backend.seed(&path("native"), &data);
    let recovery = backend.historical_line(None).unwrap();
    backend.files.insert(
        recovery.as_path().to_path_buf(),
        serde_json::to_vec(data.read().snapshot().document()).unwrap(),
    );
    backend.offered = Some(recovery.as_path().to_path_buf());
    let mut root = ProjectFileRoot::new(backend, limits(), OpenInstanceCount::new(3)).unwrap();
    let offer = ordinary_offer(root.offer_recovery().unwrap());
    let (initial_id, initial) = root.create_initial::<()>(application_limits()).unwrap();
    let initial_revision = initial.read().snapshot().revision();
    assert_eq!(
        root.files().observe(&initial_id, &initial).unwrap().dirty,
        DirtyState::Unsaved
    );
    let _closed = root
        .close(&initial_id, &initial, CloseDisposition::Discard)
        .unwrap();
    let (native_id, native) = root
        .open_native::<()>(path("native"), application_limits())
        .unwrap();
    assert_ne!(initial_revision, native.read().snapshot().revision());
    assert_eq!(
        root.files().observe(&native_id, &native).unwrap().dirty,
        DirtyState::Clean
    );
    let _closed = root
        .close(&native_id, &native, CloseDisposition::Clean)
        .unwrap();
    let recovered = root
        .open_recovered::<()>(&offer, application_limits())
        .unwrap();
    assert_ne!(
        native.read().snapshot().revision(),
        recovered.application.read().snapshot().revision()
    );
    assert_eq!(root.registered_instance_count().get(), 3);
    let _closed = root
        .close(
            &recovered.session,
            &recovered.application,
            CloseDisposition::Discard,
        )
        .unwrap();
    assert!(matches!(
        root.open_native::<()>(path("native"), application_limits()),
        Err(FileOpenError::File(SaveError::Open(
            crate::authoring::revision::RevisionError::Mint(
                crate::authoring::revision::InstanceMintError::Capacity
            )
        )))
    ));
    assert_eq!(root.registered_instance_count().get(), 3);
}
#[test]
fn native_copies_may_share_a_namespace() {
    let mut root = root(4);
    let (_first, a) = root
        .open_native::<()>(path("native-a"), application_limits())
        .unwrap();
    let (_second, b) = root
        .open_native::<()>(path("native-b"), application_limits())
        .unwrap();
    let namespace = a.read().snapshot().document().data().allocation.namespace();
    assert_eq!(
        namespace,
        b.read().snapshot().document().data().allocation.namespace()
    );
    assert_ne!(
        a.read().snapshot().revision(),
        b.read().snapshot().revision()
    );
}
#[test]
fn ordinary_initial_registration_refusals_preserve_instance_capacity_and_live_session_errors() {
    let mut root = root(8);
    let (session, incumbent) = root.create_initial::<()>(application_limits()).unwrap();
    for _ in 0..3 {
        let _additional = root.create_initial::<()>(application_limits()).unwrap();
    }
    for _ in 0..8 {
        assert!(matches!(
            root.create_initial::<()>(application_limits()),
            Err(FileOpenError::File(SaveError::Capacity))
        ));
    }
    assert_eq!(root.registered_instance_count().get(), 4);
    assert_eq!(
        root.files().observe(&session, &incumbent).unwrap().dirty,
        DirtyState::Unsaved
    );
    let mut foreign = self::root(4);
    assert!(matches!(
        foreign.close(&session, &incumbent, CloseDisposition::Discard),
        Err(FileOpenError::File(SaveError::ForeignHost))
    ));
    let _closed = root
        .close(&session, &incumbent, CloseDisposition::Discard)
        .unwrap();
    assert!(matches!(
        root.close(&session, &incumbent, CloseDisposition::Discard),
        Err(FileOpenError::File(SaveError::ExpiredSession))
    ));
    let _new = root.create_initial::<()>(application_limits()).unwrap();
    assert_eq!(root.registered_instance_count().get(), 5);
}

#[test]
fn root_reports_session_capacity_and_keeps_destination_ownership_visible_when_full() {
    let mut root = root(8);
    let _first = root
        .open_native::<()>(path("native-a"), application_limits())
        .unwrap();
    let _second = root
        .open_native::<()>(path("native-b"), application_limits())
        .unwrap();
    let _third = root.create_initial::<()>(application_limits()).unwrap();
    let _fourth = root
        .open_native::<()>(path("native-c"), application_limits())
        .unwrap();
    assert!(matches!(
        root.open_native::<()>(path("missing"), application_limits()),
        Err(FileOpenError::File(SaveError::Capacity))
    ));
    assert!(matches!(
        root.open_native::<()>(path("native-a"), application_limits()),
        Err(FileOpenError::File(SaveError::DestinationOwned))
    ));
    assert_eq!(root.registered_instance_count().get(), 4);
}

#[test]
fn root_initial_storage_refusal_happens_before_instance_minting() {
    let minimum = host().retained_storage_bytes().unwrap();
    let mut small = limits();
    small.storage = minimum;
    let mut root =
        ProjectFileRoot::new(MemoryBackend::default(), small, OpenInstanceCount::new(1)).unwrap();
    assert!(matches!(
        root.create_initial::<()>(application_limits()),
        Err(FileOpenError::File(SaveError::Capacity))
    ));
    assert_eq!(root.registered_instance_count().get(), 0);
}

#[test]
fn recovered_and_new_untitled_documents_have_independent_lifetimes() {
    let mut backend = MemoryBackend::default();
    let data = application();
    let slot = backend.historical_line(None).unwrap();
    backend.files.insert(
        slot.as_path().to_path_buf(),
        serde_json::to_vec(data.read().snapshot().document()).unwrap(),
    );
    backend.offered = Some(slot.as_path().to_path_buf());
    let mut root = ProjectFileRoot::new(backend, limits(), OpenInstanceCount::new(2)).unwrap();
    let offer = ordinary_offer(root.offer_recovery().unwrap());
    let (session, incumbent) = root.create_initial::<()>(application_limits()).unwrap();
    let recovered = root
        .open_recovered::<()>(&offer, application_limits())
        .unwrap();
    assert_eq!(root.registered_instance_count().get(), 2);
    assert_eq!(
        root.files()
            .observe(&recovered.session, &recovered.application)
            .unwrap()
            .dirty,
        DirtyState::Unsaved
    );
    assert!(root.files().observe(&session, &incumbent).is_ok());
    assert!(
        !root
            .files()
            .observe(&session, &incumbent)
            .unwrap()
            .recovery_blocked_by_offer
    );
}

#[test]
fn explicit_unsaved_recovery_through_root_never_claims_the_associated_manual_path() {
    let mut backend = MemoryBackend::default();
    let data = application();
    let manual = path("manual-for-inspection");
    let slot = path("recovery/explicit-unsaved");
    backend.seed(&manual, &data);
    backend.seed(&slot, &data);
    backend.publications.insert(
        manual.as_path().into(),
        crate::format::PublicationId::from([9; 32]),
    );
    backend
        .recovery_originals
        .insert(slot.as_path().into(), Some(manual.as_path().into()));
    backend.offered = Some(slot.as_path().into());
    let mut root = ProjectFileRoot::new(backend, limits(), OpenInstanceCount::new(2)).unwrap();
    let (manual_id, manual_app) = root
        .open_native::<()>(manual, application_limits())
        .unwrap();
    let offer = ordinary_offer(root.offer_recovery().unwrap());
    let recovered = root
        .open_recovery_unsaved::<()>(&offer, application_limits())
        .unwrap();
    assert!(
        root.files()
            .active_path(&recovered.session)
            .unwrap()
            .is_none()
    );
    let state = root
        .files()
        .observe(&recovered.session, &recovered.application)
        .unwrap();
    assert_eq!(state.dirty, DirtyState::Unsaved);
    assert!(state.recovery_base_publication.is_none());
    assert!(state.saved_publication.is_none());
    assert!(root.files().active_path(&manual_id).unwrap().is_some());
    assert_eq!(
        root.files().observe(&manual_id, &manual_app).unwrap().dirty,
        DirtyState::Clean
    );
    let claim = root
        .files()
        .session_recovery(&recovered.session)
        .unwrap()
        .unwrap();
    let abandoned = root.abandon_recovery(&claim).unwrap();
    assert_eq!(abandoned.session.as_ref(), Some(&recovered.session));
    root.retry_recovery_allocation(&recovered.session).unwrap();
    assert!(
        !root
            .files()
            .observe(&recovered.session, &recovered.application)
            .unwrap()
            .recovery_allocation_failed
    );
}

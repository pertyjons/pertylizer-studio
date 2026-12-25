//! Document replacement, closing and commit preflight.
use super::*;

fn activate(application: &mut ApplicationService<()>) {
    let ticket = application.begin_compilation().unwrap().unwrap();
    let _finished = application.finish_compilation(ticket, Ok(())).unwrap();
    let (_, token) = application.take_activation().unwrap().unwrap().into_parts();
    application.confirm_activation(token).unwrap();
}

#[test]
fn replacement_preflight_precedes_retirement_and_dropped_or_active_commits_keep_the_incumbent() {
    let mut host = host();
    let mut a = application();
    activate(&mut a);
    let id = host.register_new(&a).unwrap();
    let _auto = request(&mut host, &id, &a, SaveIntent::Autosave);
    let _written = publish(&mut host, &id);
    let slots = host.backend.files.len();
    let created = std::cell::Cell::new(false);
    assert!(matches!(
        host.replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || {
            created.set(true);
            Ok(crate::authoring::operations::tests::core())
        }),
        Err(SaveError::RuntimeStillActive)
    ));
    assert!(!created.get());
    let reservation = host
        .prepare_replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || {
            Ok(crate::authoring::operations::tests::core())
        })
        .unwrap();
    drop(reservation);
    assert_eq!(host.backend.files.len(), slots);
    assert!(host.observe(&id, &a).is_ok());
    let reservation = host
        .prepare_replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || {
            Ok(crate::authoring::operations::tests::core())
        })
        .unwrap();
    assert!(matches!(
        reservation.commit(&a),
        Err(SaveError::RuntimeStillActive)
    ));
    assert!(a.read().runtime().audible().is_some());
    assert_eq!(host.backend.files.len(), slots);
    let reservation = host
        .prepare_replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || {
            Ok(crate::authoring::operations::tests::core())
        })
        .unwrap();
    // Simulated backend retirement; the real-engine witness runs in pertylizer.
    a.observe_session_ended().unwrap();
    let replacement = reservation.commit(&a).unwrap();
    assert!(matches!(
        host.observe(&id, &a),
        Err(SaveError::ExpiredSession)
    ));
    assert_eq!(host.backend.files.len(), 0);
    assert_eq!(
        host.observe(&replacement.session, &replacement.application)
            .unwrap()
            .dirty,
        DirtyState::Unsaved
    );
}

#[test]
fn replacement_factory_and_queue_refusals_are_known_before_retirement() {
    let mut host = host();
    let mut a = application();
    activate(&mut a);
    let id = host.register_new(&a).unwrap();
    let _queued = request(&mut host, &id, &a, SaveIntent::Autosave);
    let called = std::cell::Cell::new(false);
    assert!(matches!(
        host.prepare_replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || {
            called.set(true);
            Ok(crate::authoring::operations::tests::core())
        }),
        Err(SaveError::PendingWrites)
    ));
    assert!(!called.get());
    let _written = publish(&mut host, &id);
    assert!(matches!(
        host.prepare_replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || Err(
            TestError::Injected
        )),
        Err(SaveError::Backend(TestError::Injected))
    ));
    assert!(a.read().runtime().audible().is_some());
    assert!(host.observe(&id, &a).is_ok());
}

#[test]
fn close_preflight_refuses_active_commit_and_preserves_recovery_until_retirement() {
    let mut host = host();
    let mut a = application();
    activate(&mut a);
    let id = host.register_new(&a).unwrap();
    let _auto = request(&mut host, &id, &a, SaveIntent::Autosave);
    let _written = publish(&mut host, &id);
    assert!(matches!(
        host.close(&id, &a, CloseDisposition::Discard),
        Err(SaveError::RuntimeStillActive)
    ));
    let reservation = host
        .prepare_close(&id, &a, CloseDisposition::Discard)
        .unwrap();
    assert!(matches!(
        reservation.commit(&a),
        Err(SaveError::RuntimeStillActive)
    ));
    assert!(host.observe(&id, &a).is_ok());
    assert_eq!(host.backend.files.len(), 1);
    let reservation = host
        .prepare_close(&id, &a, CloseDisposition::Discard)
        .unwrap();
    a.observe_session_ended().unwrap();
    let _closed = reservation.commit(&a).unwrap();
    assert!(host.backend.files.is_empty());
    assert!(matches!(
        host.observe(&id, &a),
        Err(SaveError::ExpiredSession)
    ));
}

#[test]
fn canonical_edit_during_lifecycle_preflight_invalidates_commit_without_closing_the_file() {
    let mut host = host();
    let mut a = application();
    let id = host.register_new(&a).unwrap();
    let reservation = host
        .prepare_replace_new::<_, ()>(&id, &a, CloseDisposition::Discard, || {
            Ok(crate::authoring::operations::tests::core())
        })
        .unwrap();
    pitch(&mut a, 65);
    assert!(matches!(
        reservation.commit(&a),
        Err(SaveError::ReplacementChanged)
    ));
    assert!(host.observe(&id, &a).is_ok());
}

#[test]
fn native_and_recovery_loads_share_retained_instance_capacity_without_reusing_closed_tokens() {
    use crate::authoring::revision::{InstanceMintError, RevisionError};
    let mut host = host();
    let source = application();
    host.backend.seed(&path("shared-mint"), &source);
    let slot = host.backend.historical_line(None).unwrap();
    host.backend.files.insert(
        slot.as_path().to_path_buf(),
        serde_json::to_vec(source.read().snapshot().document()).unwrap(),
    );
    host.backend.offered = Some(slot.as_path().to_path_buf());
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let (first, native) = host
        .open_saved::<()>(path("shared-mint"), &mut instances, application_limits())
        .unwrap();
    let first_revision = native.read().snapshot().revision();
    assert_eq!(instances.registered_count().get(), 1);
    let _closed = host
        .close(&first, &native, CloseDisposition::Clean)
        .unwrap();
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    let recovered = host
        .open_recovered::<()>(&offer, &mut instances, application_limits())
        .unwrap();
    assert_ne!(
        first_revision,
        recovered.application.read().snapshot().revision()
    );
    assert_eq!(
        native.read().snapshot().document(),
        recovered.application.read().snapshot().document()
    );
    assert_eq!(
        recovered
            .application
            .read()
            .snapshot()
            .revision()
            .ordinal()
            .as_u64(),
        0
    );
    assert!(recovered.application.history().is_empty());
    assert_eq!(instances.registered_count().get(), 2);
    let _closed = host
        .close(
            &recovered.session,
            &recovered.application,
            CloseDisposition::Discard,
        )
        .unwrap();
    assert!(matches!(
        host.open_saved::<()>(path("shared-mint"), &mut instances, application_limits()),
        Err(SaveError::Open(RevisionError::Mint(
            InstanceMintError::Capacity
        )))
    ));
    assert_eq!(instances.registered_count().get(), 2);
    assert!(host.sessions.iter().all(|slot| slot.state.is_none()));
}

#[test]
fn failed_decode_consumes_no_instance_and_failed_application_admission_retains_minted_token() {
    use crate::authoring::operations::{DocumentByteCount, OperationAdmissionError};
    let mut host = host();
    let source = application();
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    assert!(matches!(
        host.open_saved::<()>(path("invalid"), &mut instances, application_limits()),
        Err(SaveError::Backend(TestError::Payload))
    ));
    assert_eq!(instances.registered_count().get(), 0);
    let mut invalid: ProjectCandidate =
        serde_json::from_slice(&serde_json::to_vec(source.read().snapshot().document()).unwrap())
            .unwrap();
    invalid.default_tuning = crate::identity::TuningId::try_from(999_999).unwrap();
    assert!(LoadedProject::new(invalid.clone(), CanonicalAssets::default()).is_err());
    for payload in [b"{".to_vec(), serde_json::to_vec(&invalid).unwrap()] {
        host.backend
            .files
            .insert(path("invalid").as_path().to_path_buf(), payload);
        assert!(matches!(
            host.open_saved::<()>(path("invalid"), &mut instances, application_limits()),
            Err(SaveError::Backend(TestError::Payload))
        ));
        assert_eq!(instances.registered_count().get(), 0);
        assert!(host.sessions.iter().all(|slot| slot.state.is_none()));
    }
    host.backend.seed(&path("valid"), &source);
    let mut small = application_limits();
    small.document_bytes = DocumentByteCount::new(0);
    assert!(matches!(
        host.open_saved::<()>(path("valid"), &mut instances, small),
        Err(SaveError::Application(
            OperationAdmissionError::InitialDocumentLimit
        ))
    ));
    assert_eq!(instances.registered_count().get(), 1);
    assert!(host.sessions.iter().all(|slot| slot.state.is_none()));
    let (session, opened) = host
        .open_saved::<()>(path("valid"), &mut instances, application_limits())
        .unwrap();
    assert_eq!(instances.registered_count().get(), 2);
    assert_eq!(
        host.observe(&session, &opened).unwrap().dirty,
        DirtyState::Clean
    );
}

#[test]
fn uncertain_manual_replacement_retains_only_the_recovery_base_witness() {
    use crate::format::PublicationId;
    for intent in [
        SaveIntent::Save,
        SaveIntent::SaveAs(path("other")),
        SaveIntent::ExportCopy(path("copy")),
    ] {
        let mut host = host();
        host.recovery_policy = RecoveryPolicy::Disabled;
        let seed = application();
        let source = path("native");
        let original = PublicationId::from([13; 32]);
        host.backend.seed(&source, &seed);
        host.backend
            .publications
            .insert(source.as_path().into(), original);
        let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(4));
        let (session, application) = host
            .open_saved::<()>(source, &mut instances, application_limits())
            .unwrap();
        let loaded = host.observe(&session, &application).unwrap();
        assert_eq!(loaded.saved_publication, Some(original));
        assert_eq!(loaded.recovery_base_publication, Some(original));
        let replaces_active = matches!(intent, SaveIntent::Save);
        host.backend.fail_durability = true;
        let _request = request(&mut host, &session, &application, intent);
        assert!(matches!(
            host.publish_next(&session).unwrap_err().cause,
            SaveError::ReplacedWithoutDurability { .. }
        ));
        let uncertain = host.observe(&session, &application).unwrap();
        assert_eq!(uncertain.recovery_base_publication, Some(original));
        assert_eq!(
            uncertain.saved_publication,
            if replaces_active {
                None
            } else {
                Some(original)
            }
        );
        assert_eq!(
            uncertain.saved_marker_validity,
            if replaces_active {
                SavedMarkerValidity::Invalidated
            } else {
                SavedMarkerValidity::Current
            }
        );
        // An unrelated export never substitutes its publication for the base.
        host.backend.fail_durability = false;
        let _request = request(
            &mut host,
            &session,
            &application,
            SaveIntent::ExportCopy(path("export")),
        );
        let _receipt = publish(&mut host, &session);
        assert_eq!(
            host.observe(&session, &application)
                .unwrap()
                .recovery_base_publication,
            Some(original)
        );
        // A successful write from this unversioned development backend explicitly
        // replaces the old witness with its actual absence, never a fabricated ID.
        let _request = request(&mut host, &session, &application, SaveIntent::Save);
        let _receipt = publish(&mut host, &session);
        let saved = host.observe(&session, &application).unwrap();
        assert_eq!(saved.recovery_base_publication, None);
        assert_eq!(saved.saved_marker_validity, SavedMarkerValidity::Current);
    }
}

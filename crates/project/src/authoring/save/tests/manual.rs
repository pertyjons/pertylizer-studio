//! Manual saves, paths and saved markers.
use super::*;

#[test]
fn saved_marker_tracks_captured_identity_through_edits_undo_redo_branch_and_trim() {
    let mut host = host();
    let mut application = application();
    let session = host.register_new(&application).unwrap();
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Unsaved
    );
    let original = application.read().snapshot().clone();
    let id = request(
        &mut host,
        &session,
        &application,
        SaveIntent::SaveAs(path("first")),
    );
    pitch(&mut application, 62);
    assert_eq!(
        host.queued_capture(&id).unwrap().snapshot().document(),
        original.document()
    );
    let result = publish(&mut host, &session);
    assert_eq!(result.revision, original.revision());
    assert_eq!(
        host.backend.files[&path("first").as_path().to_path_buf()],
        serde_json::to_vec(original.document()).unwrap()
    );
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Dirty
    );
    travel(&mut application, HistoryDirection::Undo);
    assert_ne!(
        application.read().snapshot().revision(),
        original.revision()
    );
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Clean
    );
    travel(&mut application, HistoryDirection::Redo);
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Dirty
    );
    let _id = request(&mut host, &session, &application, SaveIntent::Save);
    let _publication = publish(&mut host, &session);
    let saved = host.observe(&session, &application).unwrap().saved_state;
    travel(&mut application, HistoryDirection::Undo);
    pitch(&mut application, 64);
    assert_ne!(Some(application.history_state().unwrap()), saved);
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Dirty
    );
    let _trim = application.trim_history(HistoryUnitCount::new(1)).unwrap();
    assert_eq!(
        host.observe(&session, &application).unwrap().saved_state,
        saved
    );
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Dirty
    );
}

#[test]
fn save_as_then_save_resolves_the_new_path_and_failed_saves_keep_path_marker_and_file() {
    let mut host = host();
    let mut application = application();
    let session = host.register_new(&application).unwrap();
    initial_save(&mut host, &session, &application, "old");
    let old_bytes = host.backend.files[&path("old").as_path().to_path_buf()].clone();
    let first = request(
        &mut host,
        &session,
        &application,
        SaveIntent::SaveAs(path("new")),
    );
    pitch(&mut application, 62);
    let second = request(&mut host, &session, &application, SaveIntent::Save);
    assert_eq!(publish(&mut host, &session).request, first);
    assert_eq!(
        host.observe(&session, &application).unwrap().dirty,
        DirtyState::Dirty
    );
    assert_eq!(publish(&mut host, &session).request, second);
    assert_eq!(
        host.active_path(&session).unwrap().unwrap().as_path(),
        path("new").as_path()
    );
    assert_eq!(
        host.backend.files[&path("old").as_path().to_path_buf()],
        old_bytes
    );
    let saved = host.observe(&session, &application).unwrap().saved_state;
    let new_bytes = host.backend.files[&path("new").as_path().to_path_buf()].clone();
    pitch(&mut application, 63);
    host.backend.fail_write = true;
    let failed = request(
        &mut host,
        &session,
        &application,
        SaveIntent::SaveAs(path("failed")),
    );
    let failure = host.publish_next(&session).unwrap_err();
    assert_eq!(failure.request, Some(failed));
    assert!(matches!(
        failure.cause,
        SaveError::Backend(TestError::Injected)
    ));
    assert_eq!(
        host.observe(&session, &application).unwrap().saved_state,
        saved
    );
    assert_eq!(
        host.active_path(&session).unwrap().unwrap().as_path(),
        path("new").as_path()
    );
    assert_eq!(
        host.backend.files[&path("new").as_path().to_path_buf()],
        new_bytes
    );
    assert!(!host.backend.files.contains_key(path("failed").as_path()));
    assert!(host.publish_next(&session).unwrap().is_none());
}

#[test]
fn replaced_active_file_cannot_become_clean_by_undo_or_clean_close() {
    for destination in [None, Some("old"), Some("alias")] {
        let mut host = host();
        let mut application = application();
        let session = host.register_new(&application).unwrap();
        initial_save(&mut host, &session, &application, "old");
        let saved = host.observe(&session, &application).unwrap();
        host.backend.aliases.insert(
            path("alias").as_path().to_path_buf(),
            path("old").as_path().to_path_buf(),
        );
        pitch(&mut application, 62);
        let intent = destination.map_or(SaveIntent::Save, |name| SaveIntent::SaveAs(path(name)));
        host.backend.fail_durability = true;
        let _id = request(&mut host, &session, &application, intent);
        let failure = host.publish_next(&session).unwrap_err();
        assert!(matches!(
            failure.cause,
            SaveError::ReplacedWithoutDurability { .. }
        ));
        travel(&mut application, HistoryDirection::Undo);
        let observation = host.observe(&session, &application).unwrap();
        assert_eq!(observation.observed_state, saved.saved_state.unwrap());
        assert_eq!(observation.saved_state, saved.saved_state);
        assert_eq!(
            observation.saved_marker_validity,
            SavedMarkerValidity::Invalidated
        );
        assert_eq!(observation.dirty, DirtyState::Dirty);
        assert!(matches!(
            host.close(&session, &application, CloseDisposition::Clean),
            Err(SaveError::UnsavedChanges)
        ));
        host.backend.fail_durability = false;
        let _id = request(
            &mut host,
            &session,
            &application,
            SaveIntent::ExportCopy(path("copy")),
        );
        let _publication = publish(&mut host, &session);
        assert_eq!(
            host.observe(&session, &application)
                .unwrap()
                .saved_marker_validity,
            SavedMarkerValidity::Invalidated
        );
        assert_eq!(
            host.observe(&session, &application).unwrap().dirty,
            DirtyState::Dirty
        );
        let _id = request(&mut host, &session, &application, SaveIntent::Save);
        let _publication = publish(&mut host, &session);
        let observation = host.observe(&session, &application).unwrap();
        assert_eq!(
            observation.saved_marker_validity,
            SavedMarkerValidity::Current
        );
        assert_eq!(observation.dirty, DirtyState::Clean);
        let _closed = host
            .close(&session, &application, CloseDisposition::Clean)
            .unwrap();
    }
}

#[test]
fn export_copy_refuses_every_live_active_alias_and_changes_no_marker() {
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(32));
    let mut host = host();
    let a = application();
    let session = host.register_new(&a).unwrap();
    initial_save(&mut host, &session, &a, "a");
    host.backend.aliases.insert(
        path("alias").as_path().to_path_buf(),
        path("a").as_path().to_path_buf(),
    );
    let _id = request(
        &mut host,
        &session,
        &a,
        SaveIntent::ExportCopy(path("alias")),
    );
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::ActiveExportDestination
    ));
    let seed = application();
    host.backend.seed(&path("b"), &seed);
    let (second, b) = host
        .open_saved::<()>(path("b"), &mut instances, application_limits())
        .unwrap();
    let _id = request(&mut host, &session, &a, SaveIntent::ExportCopy(path("b")));
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::ActiveExportDestination
    ));
    let _id = request(&mut host, &session, &a, SaveIntent::SaveAs(path("b")));
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::DestinationOwned
    ));
    let before = host.observe(&session, &a).unwrap().saved_state;
    let _id = request(
        &mut host,
        &session,
        &a,
        SaveIntent::ExportCopy(path("copy")),
    );
    assert_eq!(
        publish(&mut host, &session).kind,
        SavePublicationKind::ExportCopy
    );
    assert_eq!(host.observe(&session, &a).unwrap().saved_state, before);
    assert_eq!(host.observe(&second, &b).unwrap().dirty, DirtyState::Clean);
}

#[test]
fn queued_work_and_private_lifetimes_fence_close_reopen_cancel_and_foreign_handles() {
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(32));
    let mut host = host();
    let application = application();
    let id = host.register_new(&application).unwrap();
    initial_save(&mut host, &id, &application, "doc");
    let queued = request(&mut host, &id, &application, SaveIntent::Save);
    assert!(matches!(
        host.close(&id, &application, CloseDisposition::Clean),
        Err(SaveError::PendingWrites)
    ));
    assert!(matches!(
        host.open_saved::<()>(path("doc"), &mut instances, application_limits()),
        Err(SaveError::DestinationOwned)
    ));
    assert_eq!(host.cancel(&queued).unwrap(), queued);
    let _closed = host
        .close(&id, &application, CloseDisposition::Clean)
        .unwrap();
    let (reopened, fresh) = host
        .open_saved::<()>(path("doc"), &mut instances, application_limits())
        .unwrap();
    assert!(matches!(
        host.observe(&id, &application),
        Err(SaveError::ExpiredSession)
    ));
    assert!(matches!(
        host.observe(&reopened, &application),
        Err(SaveError::ForeignApplication)
    ));
    assert_eq!(
        host.observe(&reopened, &fresh).unwrap().dirty,
        DirtyState::Clean
    );
    let other_host = self::host();
    assert!(matches!(
        other_host.observe(&reopened, &fresh),
        Err(SaveError::ForeignHost)
    ));
}

#[test]
fn storage_queue_and_counter_admission_refuse_without_displacing_existing_requests() {
    let mut host = host();
    let a = application();
    let id = host.register_new(&a).unwrap();
    let queue_limit = host.limits.queued_per_session.get();
    let mut requests = Vec::new();
    for _ in 0..queue_limit {
        requests.push(request(
            &mut host,
            &id,
            &a,
            SaveIntent::ExportCopy(path("copy")),
        ));
    }
    assert!(matches!(
        host.request(
            &id,
            &a,
            a.read().snapshot().revision().expected(),
            SaveIntent::Save
        ),
        Err(SaveError::Capacity)
    ));
    for expected in requests {
        assert_eq!(publish(&mut host, &id).request, expected);
    }
    let used = host.retained_storage_bytes().unwrap();
    let capture = a
        .capture(
            a.read().snapshot().revision().expected(),
            SnapshotStorageBytes::new(u64::MAX),
        )
        .unwrap();
    let exact = used
        .add(capture.storage_bytes())
        .unwrap()
        .add(arc_body::<()>().unwrap())
        .unwrap();
    host.limits.storage = SnapshotStorageBytes::new(exact.as_u64() - 1);
    assert!(matches!(
        host.request(
            &id,
            &a,
            a.read().snapshot().revision().expected(),
            SaveIntent::Save
        ),
        Err(SaveError::Capacity)
    ));
    host.limits.storage = exact;
    let admitted = request(&mut host, &id, &a, SaveIntent::Save);
    assert_eq!(host.retained_storage_bytes().unwrap(), exact);
    assert_eq!(host.cancel(&admitted).unwrap(), admitted);
    host.state_mut(host.session_index(&id).unwrap())
        .unwrap()
        .last_sequence = SaveSequence(u64::MAX);
    assert!(matches!(
        host.request(
            &id,
            &a,
            a.read().snapshot().revision().expected(),
            SaveIntent::Save
        ),
        Err(SaveError::CounterExhausted)
    ));
}

#[test]
fn clean_close_after_undo_keeps_unsaved_floor_metadata_out_of_the_persisted_file() {
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(32));
    use crate::{
        authoring::operations::CreateTrack,
        document::{TrackMetadata, TrackPerformanceMix},
        sampling::UnitValue,
        values::{Pan, ProjectColor},
    };
    let mut host = host();
    let mut a = application();
    let session = host.register_new(&a).unwrap();
    initial_save(&mut host, &session, &a, "floor");
    let persisted = host.backend.files[path("floor").as_path()].clone();
    let old_mark = a
        .read()
        .snapshot()
        .document()
        .data()
        .allocation
        .high_water();
    let created = a
        .execute(
            a.read().snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Instrument {
                metadata: TrackMetadata {
                    name: "Unsaved allocation".into(),
                    description: String::new(),
                    color: ProjectColor::new([0; 4]),
                },
                instrument: None,
                mix: TrackPerformanceMix {
                    volume: UnitValue::try_from(1.0).unwrap(),
                    pan: Pan::try_from(0.0).unwrap(),
                    mute: false,
                },
                sends: vec![],
            })),
        )
        .unwrap();
    assert_eq!(created.operation().effect(), OperationEffect::Complete);
    travel(&mut a, HistoryDirection::Undo);
    assert!(
        a.read()
            .snapshot()
            .document()
            .data()
            .allocation
            .high_water()
            > old_mark
    );
    assert_eq!(host.observe(&session, &a).unwrap().dirty, DirtyState::Clean);
    let writes = host.backend.writes.len();
    let _closed = host.close(&session, &a, CloseDisposition::Clean).unwrap();
    assert_eq!(
        host.backend.writes.len(),
        writes,
        "no hidden close checkpoint"
    );
    assert_eq!(host.backend.files[path("floor").as_path()], persisted);
    let (new_id, reloaded) = host
        .open_saved::<()>(path("floor"), &mut instances, application_limits())
        .unwrap();
    assert_eq!(
        reloaded
            .read()
            .snapshot()
            .document()
            .data()
            .allocation
            .high_water(),
        old_mark
    );
    assert_eq!(
        host.observe(&new_id, &reloaded).unwrap().dirty,
        DirtyState::Clean
    );
    assert!(matches!(
        host.observe(&new_id, &a),
        Err(SaveError::ForeignApplication)
    ));
}

#[test]
fn constructor_and_receipt_storage_grants_are_checked_before_file_publication() {
    let initial = host();
    let exact = initial.retained_storage_bytes().unwrap();
    let mut configured = limits();
    configured.storage = exact;
    let _exact = SaveHost::new(MemoryBackend::default(), configured).unwrap();
    configured.storage = SnapshotStorageBytes::new(exact.as_u64() - 1);
    assert!(matches!(
        SaveHost::new(MemoryBackend::default(), configured)
            .err()
            .unwrap()
            .cause,
        SaveError::Capacity
    ));
    configured = limits();
    configured.sessions = SaveSessionCount::new(usize::MAX);
    assert!(matches!(
        SaveHost::new(MemoryBackend::default(), configured)
            .err()
            .unwrap()
            .cause,
        SaveError::Storage(_)
    ));
    let mut host = host();
    let a = application();
    let id = host.register_new(&a).unwrap();
    host.limits.receipt_storage = SnapshotStorageBytes::NONE;
    let _request = request(&mut host, &id, &a, SaveIntent::SaveAs(path("no-receipt")));
    assert!(matches!(
        host.publish_next(&id).unwrap_err().cause,
        SaveError::Capacity
    ));
    assert!(host.backend.writes.is_empty());
    assert!(host.active_path(&id).unwrap().is_none());
    assert_eq!(host.observe(&id, &a).unwrap().dirty, DirtyState::Unsaved);
}

#[test]
fn stale_capture_request_preserves_the_accepted_queue_marker_and_sequence() {
    let mut host = host();
    let mut a = application();
    let id = host.register_new(&a).unwrap();
    let stale = a.read().snapshot().revision().expected();
    let first = request(&mut host, &id, &a, SaveIntent::SaveAs(path("before-edit")));
    pitch(&mut a, 64);
    let before = host.observe(&id, &a).unwrap();
    assert!(matches!(
        host.request(&id, &a, stale, SaveIntent::Autosave),
        Err(SaveError::Capture(_))
    ));
    assert_eq!(
        host.observe(&id, &a).unwrap().saved_state,
        before.saved_state
    );
    assert_eq!(
        host.queued_capture(&first)
            .unwrap()
            .snapshot()
            .revision()
            .expected(),
        stale
    );
    let published = publish(&mut host, &id);
    assert_eq!(published.request, first);
    assert_eq!(host.observe(&id, &a).unwrap().dirty, DirtyState::Dirty);
    let second = request(&mut host, &id, &a, SaveIntent::Autosave);
    assert_eq!(
        second.sequence().as_u64(),
        2,
        "refusal cannot spend a sequence"
    );
}

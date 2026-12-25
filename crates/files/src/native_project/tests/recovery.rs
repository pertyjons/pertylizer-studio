//! Recovery through the mounted file service.
use super::*;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn native_recovery_reopens_after_session_loss_and_preserves_manual_publication_authority() {
    let dir = tempfile::tempdir().unwrap();
    let mut grants = limits();
    grants.saves.recovery_slots = RecoverySlotCount::new(4);
    grants.saves.recovery_inspections = RecoverySlotCount::new(4);
    let source = dir.path().join("song.ptz.zip");
    seed(&source);
    let mut service = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let id = service.open(path(&source)).unwrap();
    let publication = service.observe(&id).unwrap().saved_publication.unwrap();
    let _before = edit_pitch(&mut service, &id);
    let snapshot = service.snapshot(&id).unwrap();
    let autosave = service
        .save(&id, snapshot.revision().expected(), SaveIntent::Autosave)
        .unwrap();
    assert_eq!(autosave.kind, SavePublicationKind::Autosave);
    drop(service);
    let mut reopened = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let RecoveryDiscovery::Offer(offer) = reopened.discover_recovery().unwrap() else {
        panic!("matching base must be offered")
    };
    let (recovered, cleanup) = reopened
        .open_recovery(&offer, RecoveryOpenMode::Reconnect)
        .unwrap();
    assert!(cleanup.is_none());
    assert_eq!(
        reopened.snapshot(&recovered).unwrap().document(),
        snapshot.document()
    );
    assert_eq!(
        reopened.active_path(&recovered).unwrap().unwrap().as_path(),
        source
    );
    let observation = reopened.observe(&recovered).unwrap();
    assert_eq!(observation.recovery_base_publication, Some(publication));
    assert_ne!(observation.dirty, DirtyState::Clean);
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn broken_cache_preserves_manual_save_and_failed_allocation_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("native-recovery");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("coordination.lock"), b"broken cache").unwrap();
    let mut grants = limits();
    grants.saves.recovery_slots = RecoverySlotCount::new(1);
    grants.saves.recovery_inspections = RecoverySlotCount::new(1);
    let mut service = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let id = service.create().unwrap();
    let revision = service.snapshot(&id).unwrap().revision().expected();
    assert!(service.save(&id, revision, SaveIntent::Autosave).is_err());
    assert!(service.observe(&id).unwrap().recovery_allocation_failed);
    let output = dir.path().join("manual.ptz.zip");
    let manual = service
        .save(&id, revision, SaveIntent::SaveAs(path(&output)))
        .unwrap();
    assert_eq!(manual.kind, SavePublicationKind::Manual);
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Clean);
    let closed = service.close(&id, CloseDisposition::Clean).unwrap();
    assert!(closed.abandoned_allocation.is_some());
    assert!(output.is_file());
    assert_eq!(
        fs::read(cache.join("coordination.lock")).unwrap(),
        b"broken cache"
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn discovery_quarantines_an_invalid_head_until_explicit_abandonment() {
    let dir = tempfile::tempdir().unwrap();
    let mut grants = limits();
    grants.saves.recovery_slots = RecoverySlotCount::new(1);
    grants.saves.recovery_inspections = RecoverySlotCount::new(2);
    let mut writer = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let id = writer.create().unwrap();
    let revision = writer.snapshot(&id).unwrap().revision().expected();
    let _written = writer.save(&id, revision, SaveIntent::Autosave).unwrap();
    drop(writer);
    let cache = dir.path().join("native-recovery");
    let line = fs::read_dir(cache)
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.file_type().unwrap().is_dir())
        .unwrap()
        .path();
    let head = line.join("head.json");
    fs::write(&head, b"invalid head").unwrap();
    let mut first = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let mut second = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let RecoveryDiscovery::Inspection(inspection) = first.discover_recovery().unwrap() else {
        panic!("invalid head must be quarantined")
    };
    assert!(matches!(
        second.discover_recovery().unwrap(),
        RecoveryDiscovery::Exhausted
    ));
    assert!(
        first
            .open_recovery(&inspection, RecoveryOpenMode::Unsaved)
            .is_err()
    );
    assert!(matches!(
        first.discard_recovery(&inspection).unwrap(),
        RecoveryCleanup::Failed { .. }
    ));
    let receipt = first.abandon_recovery(&inspection).unwrap();
    assert_eq!(receipt.recovery, inspection);
    assert_eq!(fs::read(head).unwrap(), b"invalid head");
    assert!(matches!(
        second.discover_recovery().unwrap(),
        RecoveryDiscovery::Inspection(_)
    ));
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn matching_authored_bytes_with_a_later_manual_witness_require_detached_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("manual.ptz.zip");
    seed(&source);
    let mut grants = limits();
    grants.saves.recovery_slots = RecoverySlotCount::new(1);
    grants.saves.recovery_inspections = RecoverySlotCount::new(1);
    let mut files = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let id = files.open(path(&source)).unwrap();
    let base = files.snapshot(&id).unwrap();
    let _before = edit_pitch(&mut files, &id);
    let edited = files.snapshot(&id).unwrap();
    let _saved = files
        .save(&id, edited.revision().expected(), SaveIntent::Autosave)
        .unwrap();
    drop(files);

    // Independent manual publication restores exactly the original authored
    // content. Its distinct witness must still invalidate the old association.
    let mut manual = NativeProjectFiles::new(grants, recovery_root(&dir)).unwrap();
    let other = manual.open(path(&source)).unwrap();
    assert_eq!(manual.snapshot(&other).unwrap().document(), base.document());
    let revision = manual.snapshot(&other).unwrap().revision().expected();
    let _new_manual = manual.save(&other, revision, SaveIntent::Save).unwrap();
    drop(manual);

    let mut files = NativeProjectFiles::with_recovery(grants, recovery_root(&dir)).unwrap();
    let RecoveryDiscovery::Inspection(inspection) = files.discover_recovery().unwrap() else {
        panic!("different manual witness must be detached")
    };
    let (recovered, _cleanup) = files
        .open_recovery(&inspection, RecoveryOpenMode::Unsaved)
        .unwrap();
    assert!(files.active_path(&recovered).unwrap().is_none());
    assert_eq!(
        files.observe(&recovered).unwrap().dirty,
        DirtyState::Unsaved
    );
    assert_eq!(
        files.snapshot(&recovered).unwrap().document(),
        edited.document()
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn obstructed_recovery_cache_preserves_manual_save_authority() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("recovery");
    fs::write(&cache, b"existing file").unwrap();
    let mut grants = limits();
    grants.saves.recovery_slots = RecoverySlotCount::new(4);
    grants.saves.recovery_inspections = RecoverySlotCount::new(4);
    let mut files = NativeProjectFiles::guarded_with_recovery(
        grants,
        NativeRecoveryRoot::new(cache.clone()).unwrap(),
    )
    .unwrap();
    let source = dir.path().join("manual.ptz.zip");
    seed(&source);
    let id = files.open(path(&source)).unwrap();
    let _prior = edit_pitch(&mut files, &id);
    let revision = files.snapshot(&id).unwrap().revision().expected();
    assert!(files.save(&id, revision, SaveIntent::Autosave).is_err());
    let saved = files.save(&id, revision, SaveIntent::Save).unwrap();
    assert!(saved.publication.is_some());
    assert_eq!(files.observe(&id).unwrap().dirty, DirtyState::Clean);
    assert_eq!(fs::read(cache).unwrap(), b"existing file");
}

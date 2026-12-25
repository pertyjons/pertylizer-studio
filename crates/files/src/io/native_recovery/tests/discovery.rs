//! Incremental discovery and inspection of lines.
use super::*;

#[test]
fn discovery_releases_coordination_between_entries_and_reports_invalid_names() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let line = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap()
        .id();
    fs::write(dir.path().join("unexpected"), b"retained").unwrap();
    let mut lines = store.lines().unwrap();
    let mut found = false;
    let mut diagnosed = false;
    for entry in &mut lines {
        match entry {
            Ok(id) => {
                assert_eq!(id, line);
                let (_claim, head) = store.claim(id).unwrap();
                assert!(!head.is_live());
                found = true;
            }
            Err(RecoveryError::NonRegular(path)) => {
                assert_eq!(path, dir.path().join("unexpected"));
                diagnosed = true;
            }
            Err(error) => panic!("unexpected discovery error: {error}"),
        }
    }
    assert!(found && diagnosed);
    assert!(lines.next().is_none());
    assert_eq!(
        fs::read(dir.path().join("unexpected")).unwrap(),
        b"retained"
    );
}

#[test]
fn discovery_revalidates_cache_and_never_waits_between_entries() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let mut lines = store.lines().unwrap();
    let operation = store.operation().unwrap();
    assert!(matches!(lines.next(), Some(Err(RecoveryError::Busy))));
    drop(operation);
    assert!(lines.next().is_none());

    let mut lines = store.lines().unwrap();
    fs::rename(
        dir.path().join("coordination.lock"),
        dir.path().join("old.lock"),
    )
    .unwrap();
    let replacement = RecoveryStore::open(dir.path().into(), ArchiveLimits::DEFAULT).unwrap();
    assert!(matches!(
        lines.next(),
        Some(Err(RecoveryError::StaleCapability))
    ));
    assert!(lines.next().is_none());
    drop(replacement);
}

#[test]
fn discovery_owns_its_anchor_after_the_original_store_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let original = store(&dir);
    let claim = original
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let id = claim.id();
    let mut lines = original.lines().unwrap();
    drop(original);
    drop(claim);
    let reopened = store(&dir);
    assert_eq!(lines.next().unwrap().unwrap(), id);
    let (_claim, head) = reopened.claim(id).unwrap();
    assert!(!head.is_live());
    assert!(lines.next().is_none());
}

#[test]
fn owned_discovery_rejects_a_replaced_cache_after_its_creator_is_dropped() {
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("cache");
    fs::create_dir(&path).unwrap();
    let original = RecoveryStore::open(path.clone(), ArchiveLimits::DEFAULT).unwrap();
    let mut lines = original.lines().unwrap();
    drop(original);
    fs::rename(&path, parent.path().join("old-cache")).unwrap();
    fs::create_dir(&path).unwrap();
    fs::copy(
        parent.path().join("old-cache/coordination.lock"),
        path.join("coordination.lock"),
    )
    .unwrap();
    let _replacement = RecoveryStore::open(path, ArchiveLimits::DEFAULT).unwrap();
    assert!(matches!(
        lines.next(),
        Some(Err(RecoveryError::StaleCapability))
    ));
    assert!(lines.next().is_none());
}

#[test]
fn dropping_owned_discovery_does_not_release_another_operation_lock() {
    let dir = tempfile::tempdir().unwrap();
    let first = store(&dir);
    let second = store(&dir);
    let cursor = first.lines().unwrap();
    let operation = first.operation().unwrap();
    drop(cursor);
    assert!(matches!(second.operation(), Err(RecoveryError::Busy)));
    drop(operation);
    assert!(second.operation().is_ok());
}

#[test]
fn failed_inspection_retains_the_line_claim_without_repairing_corrupt_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let first = store(&dir);
    let second = store(&dir);
    let claim = first
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let id = claim.id();
    let path = first.line_path(id).join("head.json");
    drop(claim);
    let corrupt = br#"{"format":"pertylizer-recovery-head","version":99}"#;
    fs::write(&path, corrupt).unwrap();
    let (inspection, head) = first.claim_for_inspection(id).unwrap();
    assert!(matches!(head, Err(RecoveryError::UnsupportedHead)));
    assert!(matches!(
        second.claim_for_inspection(id),
        Err(RecoveryError::Busy)
    ));
    assert_eq!(fs::read(&path).unwrap(), corrupt);
    drop(inspection);
    let (inspection, head) = second.claim_for_inspection(id).unwrap();
    assert!(matches!(head, Err(RecoveryError::UnsupportedHead)));
    drop(inspection);
    assert_eq!(fs::read(&path).unwrap(), corrupt);
}

#[test]
fn failed_archive_inspection_retains_claim_and_never_manufactures_a_valid_head() {
    let dir = tempfile::tempdir().unwrap();
    let first = store(&dir);
    let second = store(&dir);
    let claim = first
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let observed = first.observe(&claim).unwrap();
    let live = publish(&first, &claim, &observed);
    let HeadState::Live { location, .. } = live.0.body else {
        panic!("expected live head")
    };
    let id = claim.id();
    let archive = RecoveryStore::archive_path(&first.line_path(id), location);
    drop(claim);
    fs::write(&archive, b"corrupt archive").unwrap();
    let (inspection, head) = first.claim_for_inspection(id).unwrap();
    assert!(head.is_err());
    assert!(matches!(second.claim(id), Err(RecoveryError::Busy)));
    assert_eq!(fs::read(&archive).unwrap(), b"corrupt archive");
    drop(inspection);
    assert!(second.claim(id).is_err());
}

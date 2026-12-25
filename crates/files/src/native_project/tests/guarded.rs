//! Guarded destinations and uncertain replacements.
use super::*;

#[cfg(unix)]
fn fail_first_directory_sync(directory: &fs::File) -> std::io::Result<()> {
    thread_local! { static FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if FAILED.with(|failed| failed.replace(true)) {
        directory.sync_all()
    } else {
        Err(std::io::Error::other(
            "injected post-replacement sync failure",
        ))
    }
}
#[cfg(unix)]
#[test]
fn guarded_retry_after_unconfirmed_replacement_requires_the_written_witness() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("manual.ptz.zip");
    seed(&source);
    let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
    backend.require_witness = true;
    backend.sync_directory = fail_first_directory_sync;
    let mut service = NativeProjectFiles::from_backend(limits(), backend).unwrap();
    let id = service.open(path(&source)).unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    assert!(
        matches!(service.save(&id, expected, SaveIntent::Save), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::ReplacedWithoutDurability { .. }))
    );
    assert_eq!(
        service.observe(&id).unwrap().saved_marker_validity,
        SavedMarkerValidity::Invalidated
    );
    let alias = dir.path().join("alias.ptz.zip");
    fs::hard_link(&source, &alias).unwrap();
    for target in [&source, &alias] {
        assert!(matches!(
            service.stage_cold_open(&id, ColdOpenIntent::Native(path(target))),
            Err(NativeServiceError::Authority(FileOpenError::File(
                SaveError::UnconfirmedDestination
            )))
        ));
    }
    assert!(
        service
            .save(&id, expected, SaveIntent::Save)
            .unwrap()
            .publication
            .is_some()
    );
    seed(&source);
    let changed = fs::read(&source).unwrap();
    assert!(
        matches!(service.save(&id, expected, SaveIntent::Save), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::Backend(NativeFileError::ChangedPublication)))
    );
    assert_eq!(fs::read(&source).unwrap(), changed);
}

#[cfg(unix)]
#[test]
fn guarded_save_as_retries_only_the_visible_uncertain_publication() {
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("first.ptz.zip");
    let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
    backend.require_witness = true;
    backend.sync_directory = fail_first_directory_sync;
    let mut files = NativeProjectFiles::from_backend(limits(), backend).unwrap();
    let id = files.create().unwrap();
    let expected = files.snapshot(&id).unwrap().revision().expected();
    assert!(
        matches!(files.save(&id, expected, SaveIntent::SaveAs(path(&destination))), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::ReplacedWithoutDurability { .. }))
    );
    assert!(files.active_path(&id).unwrap().is_none());
    assert_eq!(files.observe(&id).unwrap().dirty, DirtyState::Unsaved);
    assert!(
        files
            .stage_cold_open(&id, ColdOpenIntent::Native(path(&destination)))
            .is_err()
    );
    let other = dir.path().join("second.ptz.zip");
    let _durable = files
        .save(&id, expected, SaveIntent::SaveAs(path(&other)))
        .unwrap();
    let _updated = files.save(&id, expected, SaveIntent::Save).unwrap();
    let publication = files
        .save(&id, expected, SaveIntent::SaveAs(path(&destination)))
        .unwrap();
    assert_eq!(publication.destination.unwrap().as_path(), destination);
    assert_eq!(files.observe(&id).unwrap().dirty, DirtyState::Clean);
    fs::remove_file(&destination).unwrap();
    let recreated = files.save(&id, expected, SaveIntent::Save).unwrap();
    assert_ne!(recreated.publication, publication.publication);
    assert!(destination.is_file());
}

#[cfg(unix)]
#[test]
fn leased_missing_wav_allows_a_distinct_save_but_refuses_the_reserved_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = NativeProjectFiles::guarded(limits(), recovery_root(&dir)).unwrap();
    let id = files.create().unwrap();
    let revision = files.snapshot(&id).unwrap().revision().expected();
    let reserved = path(&dir.path().join("output.ptz.zip"));
    let lease = files
        .reserve_job_export(&id, path(reserved.as_path()))
        .unwrap();
    assert!(matches!(
        files.save(&id, revision, SaveIntent::SaveAs(path(reserved.as_path()))),
        Err(NativeServiceError::JobOutputOwned)
    ));
    let separate = path(&dir.path().join("session.ptz.zip"));
    let _saved = files
        .save(&id, revision, SaveIntent::SaveAs(separate))
        .unwrap();
    drop(lease);
    let _released = files
        .save(&id, revision, SaveIntent::SaveAs(reserved))
        .unwrap();
}

#[cfg(unix)]
#[test]
fn successive_uncertain_files_remain_fenced_until_each_retry_confirms_its_name() {
    fn fail_twice(dir: &fs::File) -> std::io::Result<()> {
        thread_local! { static REMAINING: std::cell::Cell<u8> = const {std::cell::Cell::new(2)}; }
        if REMAINING.with(|count| {
            let n = count.get();
            count.set(n.saturating_sub(1));
            n > 0
        }) {
            Err(std::io::Error::other("injected directory sync failure"))
        } else {
            dir.sync_all()
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.ptz.zip");
    let second = dir.path().join("second.ptz.zip");
    let third = dir.path().join("third.ptz.zip");
    seed(&first);
    let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
    backend.require_witness = true;
    backend.sync_directory = fail_twice;
    let mut files = NativeProjectFiles::from_backend(limits(), backend).unwrap();
    let id = files.open(path(&first)).unwrap();
    let revision = files.snapshot(&id).unwrap().revision().expected();
    for intent in [SaveIntent::Save, SaveIntent::SaveAs(path(&second))] {
        assert!(
            matches!(files.save(&id, revision, intent), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::ReplacedWithoutDurability {..}))
        );
    }
    let _saved = files
        .save(&id, revision, SaveIntent::SaveAs(path(&third)))
        .unwrap();
    for name in [&first, &second] {
        assert!(matches!(
            files.open(path(name)),
            Err(NativeServiceError::Authority(FileOpenError::File(
                SaveError::UnconfirmedDestination
            )))
        ));
        let _confirmed = files
            .save(&id, revision, SaveIntent::SaveAs(path(name)))
            .unwrap();
    }
}

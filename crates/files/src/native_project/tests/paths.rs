//! Path ownership, aliases and the reserved recovery root.
use super::*;

#[test]
#[cfg(any(unix, windows))]
fn distinct_existing_documents_open_but_hardlink_aliases_are_owned() {
    let dir = tempfile::tempdir().unwrap();
    let first_path = dir.path().join("first.ptz.zip");
    let second_path = dir.path().join("second.ptz.zip");
    let alias = dir.path().join("alias.ptz.zip");
    seed(&first_path);
    seed(&second_path);
    fs::hard_link(&first_path, &alias).unwrap();
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let first = service.open(path(&first_path)).unwrap();
    let second = service.open(path(&second_path)).unwrap();
    assert_ne!(first, second);
    assert!(matches!(
        service.open(path(&alias)),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::DestinationOwned
        )))
    ));
    let expected = service.snapshot(&second).unwrap().revision().expected();
    assert!(matches!(
        service.save(&second, expected, SaveIntent::SaveAs(path(&alias))),
        Err(NativeServiceError::Publication(failure)) if matches!(failure.cause, SaveError::DestinationOwned)
    ));
    assert!(matches!(
        service.save(&second, expected, SaveIntent::ExportCopy(path(&alias))),
        Err(NativeServiceError::Publication(failure)) if matches!(failure.cause, SaveError::ActiveExportDestination)
    ));
    assert_eq!(service.observe(&first).unwrap().dirty, DirtyState::Clean);
    assert_eq!(service.observe(&second).unwrap().dirty, DirtyState::Clean);
}

#[test]
#[cfg(any(unix, windows))]
fn destination_resolution_errors_refuse_publication() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    seed(&source);
    let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
    let missing_parent = dir.path().join("absent").join("target.ptz.zip");
    assert!(matches!(
        backend.same_destination(&path(&source), &path(&missing_parent)),
        Err(NativeFileError::Io(_))
    ));
}

#[test]
#[cfg(any(unix, windows))]
fn externally_deleted_active_file_keeps_ambiguous_new_destinations_reserved() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Source.ptz.zip");
    let alias = dir.path().join("SOURCE.ptz.zip");
    seed(&source);
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let first = service.open(path(&source)).unwrap();
    let second = service.create().unwrap();
    let before = service.snapshot(&first).unwrap();
    fs::remove_file(&source).unwrap();
    let expected = service.snapshot(&second).unwrap().revision().expected();
    assert!(
        matches!(service.save(&second, expected, SaveIntent::SaveAs(path(&alias))), Err(NativeServiceError::Publication(failure)) if matches!(failure.cause, SaveError::Backend(NativeFileError::AliasIdentityUnavailable)))
    );
    assert!(!alias.exists());
    assert_eq!(
        service.snapshot(&first).unwrap().revision(),
        before.revision()
    );
    assert_eq!(
        service.active_path(&first).unwrap().unwrap().as_path(),
        source
    );
    assert_eq!(service.observe(&second).unwrap().dirty, DirtyState::Unsaved);
    let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
    // An exact-path retry remains identifiable, even when absent.
    assert!(
        backend
            .same_destination(&path(&source), &path(&source))
            .unwrap()
    );
}

#[test]
fn reserved_recovery_root_refuses_native_open_save_and_export_even_when_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("native-recovery");
    fs::create_dir(&cache).unwrap();
    let capture = cache.join("capture.ptz.zip");
    seed(&capture);
    let before = fs::read(&capture).unwrap();
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    assert!(matches!(
        service.open(path(&capture)),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::RecoveryRoot(RecoveryRootError::Reserved(
                _
            )))
        )))
    ));
    let id = service.create().unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    for intent in [
        SaveIntent::SaveAs(path(&capture)),
        SaveIntent::ExportCopy(path(&capture)),
        SaveIntent::SaveAs(path(&cache.join("new.ptz.zip"))),
    ] {
        assert!(
            matches!(service.save(&id, expected, intent), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::Backend(NativeFileError::RecoveryRoot(RecoveryRootError::Reserved(_)))))
        );
    }
    assert_eq!(fs::read(&capture).unwrap(), before);
    assert!(!cache.join("new.ptz.zip").exists());
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Unsaved);
}

#[test]
#[cfg(unix)]
fn reserved_root_policy_resolves_parent_aliases_and_does_not_create_a_cache() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("native-recovery");
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    assert!(!cache.exists());
    let id = service.create().unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    let normal = dir.path().join("normal.ptz.zip");
    let _saved = service
        .save(&id, expected, SaveIntent::SaveAs(path(&normal)))
        .unwrap();
    assert!(!cache.exists());
    fs::create_dir(&cache).unwrap();
    let alias = dir.path().join("cache-alias");
    std::os::unix::fs::symlink(&cache, &alias).unwrap();
    let capture = cache.join("capture.ptz.zip");
    seed(&capture);
    assert!(matches!(
        service.open(path(&alias.join("capture.ptz.zip"))),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::RecoveryRoot(RecoveryRootError::Reserved(
                _
            )))
        )))
    ));
    assert!(
        matches!(service.save(&id, expected, SaveIntent::ExportCopy(path(&alias.join("export.ptz.zip")))), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::Backend(NativeFileError::RecoveryRoot(RecoveryRootError::Reserved(_)))))
    );
    assert!(!cache.join("export.ptz.zip").exists());
    assert_eq!(service.active_path(&id).unwrap().unwrap().as_path(), normal);
}

#[test]
#[cfg(unix)]
fn save_cannot_obstruct_an_uncreated_recovery_root_with_a_file_at_its_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let ancestor = dir.path().join("ancestor.ptz.zip");
    let cache = ancestor.join("native-recovery");
    let root = NativeRecoveryRoot::new(cache).unwrap();
    let mut service = NativeProjectFiles::new(limits(), root).unwrap();
    let id = service.create().unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    assert!(
        matches!(service.save(&id, expected, SaveIntent::SaveAs(path(&ancestor))), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::Backend(NativeFileError::RecoveryRoot(RecoveryRootError::Reserved(_)))))
    );
    assert!(!ancestor.exists());
    let variant = dir.path().join("ANCESTOR.ptz.zip");
    assert!(
        matches!(service.save(&id, expected, SaveIntent::SaveAs(path(&variant))), Err(NativeServiceError::Publication(error)) if matches!(error.cause, SaveError::Backend(NativeFileError::RecoveryRoot(RecoveryRootError::Reserved(_)))))
    );
    assert!(!variant.exists());
    let ordinary = dir.path().join("ordinary.ptz.zip");
    let _saved = service
        .save(&id, expected, SaveIntent::SaveAs(path(&ordinary)))
        .unwrap();
    assert!(ordinary.exists());
    assert!(!ancestor.exists());
}

#[test]
#[cfg(unix)]
fn new_unicode_filenames_do_not_alias_existing_cache_or_music_directories() {
    let dir = tempfile::tempdir().unwrap();
    let cache_parent = dir.path().join(".cache");
    let music = dir.path().join("Låtar");
    fs::create_dir(&cache_parent).unwrap();
    fs::create_dir(&music).unwrap();
    let root = NativeRecoveryRoot::new(cache_parent.join("native-recovery")).unwrap();
    let mut service = NativeProjectFiles::new(limits(), root).unwrap();
    let id = service.create().unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    for file in [dir.path().join("Låt.ptz.zip"), music.join("Ny låt.ptz.zip")] {
        let _saved = service
            .save(&id, expected, SaveIntent::SaveAs(path(&file)))
            .unwrap();
        assert!(file.is_file());
    }
    assert!(!cache_parent.join("native-recovery").exists());
}

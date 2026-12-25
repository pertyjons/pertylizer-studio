//! Manual saves, exports and saved markers.
use super::*;

#[test]
#[cfg(unix)]
fn native_save_round_trips_real_pcm_and_retains_the_exact_opened_path() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("unusual.native");
    seed(&source);
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = service.open(path(&source)).unwrap();
    let old = edit_pitch(&mut service, &id);
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Dirty);
    assert!(service.save(&id, old, SaveIntent::Save).is_err());
    let snapshot = service.snapshot(&id).unwrap();
    let receipt = service
        .save(&id, snapshot.revision().expected(), SaveIntent::Save)
        .unwrap();
    assert!(receipt.cleanup.is_empty());
    assert_eq!(receipt.destination.unwrap().as_path(), source);
    assert_eq!(service.active_path(&id).unwrap().unwrap().as_path(), source);
    assert!(!dir.path().join("unusual.native.ptz.zip").exists());
    let archive::DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(
        &mut fs::File::open(&source).unwrap(),
        ArchiveLimits::DEFAULT,
    )
    .unwrap()
    else {
        panic!("native archive expected")
    };
    assert_eq!(*document, *snapshot.document());
    for asset in snapshot.assets().iter() {
        assert_eq!(
            assets.get(asset.id(), asset.encoding()).unwrap().bytes(),
            asset.bytes()
        );
    }
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Clean);
    let closed = service.close(&id, CloseDisposition::Clean).unwrap();
    assert!(closed.cleanup.is_empty() && closed.warning.is_none());
    assert!(service.snapshot(&id).is_err());
}

#[test]
#[cfg(any(unix, windows))]
fn failed_open_foreign_handle_and_refused_close_preserve_the_dirty_incumbent() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    seed(&source);
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = service.open(path(&source)).unwrap();
    let previous = edit_pitch(&mut service, &id);
    let before = service.snapshot(&id).unwrap();
    assert_ne!(before.revision().expected(), previous);
    let bad = dir.path().join("corrupt.ptz.zip");
    fs::write(&bad, b"PKbroken").unwrap();
    assert!(matches!(
        service.open(path(&bad)),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::Archive(archive::ArchiveError::Structure(
                _
            )))
        )))
    ));
    assert!(matches!(
        service.open(path(dir.path())),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::NonRegular(_))
        )))
    ));

    assert!(service.close(&id, CloseDisposition::Clean).is_err());
    let mut foreign = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    assert!(foreign.close(&id, CloseDisposition::Discard).is_err());
    assert_eq!(service.snapshot(&id).unwrap().revision(), before.revision());
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Dirty);
    assert_eq!(service.active_path(&id).unwrap().unwrap().as_path(), source);
    let closed = service.close(&id, CloseDisposition::Discard).unwrap();
    assert!(closed.warning.is_none() && closed.cleanup.is_empty());
}

#[test]
#[cfg(unix)]
fn failed_encoding_preserves_existing_bytes_and_unsaved_marker() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("target.ptz.zip");
    fs::write(&output, b"last good contents").unwrap();
    let mut grants = limits();
    grants.archive = ArchiveLimits::new(
        FormatReadLimits::DEFAULT,
        ByteLength::new(1_000_000),
        ByteLength::new(1),
    );
    let mut service = NativeProjectFiles::new(grants, recovery_root(&dir)).unwrap();
    let id = service.create().unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    assert!(
        service
            .save(&id, expected, SaveIntent::SaveAs(path(&output)))
            .is_err()
    );
    assert_eq!(fs::read(&output).unwrap(), b"last good contents");
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Unsaved);
    assert!(service.active_path(&id).unwrap().is_none());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
#[cfg(unix)]
fn export_and_save_as_normalize_explicit_names_and_refuse_live_hardlink_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    seed(&source);
    let alias = dir.path().join("alias.ptz.zip");
    fs::hard_link(&source, &alias).unwrap();
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = service.open(path(&source)).unwrap();
    assert!(service.open(path(&alias)).is_err());
    let expected = service.snapshot(&id).unwrap().revision().expected();
    assert!(
        service
            .save(&id, expected, SaveIntent::ExportCopy(path(&alias)))
            .is_err()
    );
    let copy = dir.path().join("copy");
    let exported = service
        .save(
            &id,
            expected,
            SaveIntent::ExportCopy(native_destination(path(&copy)).unwrap()),
        )
        .unwrap();
    assert_eq!(
        exported.destination.unwrap().as_path(),
        dir.path().join("copy.ptz.zip")
    );
    assert_eq!(service.active_path(&id).unwrap().unwrap().as_path(), source);
    let saved = service
        .save(
            &id,
            expected,
            SaveIntent::SaveAs(native_destination(path(&dir.path().join("renamed"))).unwrap()),
        )
        .unwrap();
    assert_eq!(
        saved.destination.unwrap().as_path(),
        dir.path().join("renamed.ptz.zip")
    );
    assert_eq!(
        service.active_path(&id).unwrap().unwrap().as_path(),
        dir.path().join("renamed.ptz.zip")
    );
}

#[test]
fn explicit_naming_preserves_case_and_save_never_retargets_unconfirmed_paths() {
    let dir = tempfile::tempdir().unwrap();
    let uppercase = dir.path().join("Song.PTZ.ZIP");
    assert_eq!(
        native_destination(path(&uppercase)).unwrap().as_path(),
        uppercase
    );
    let raw = dir.path().join("song");
    let appended = dir.path().join("song.ptz.zip");
    fs::write(&appended, b"unconfirmed existing file").unwrap();
    assert_eq!(native_destination(path(&raw)).unwrap().as_path(), appended);
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = service.create().unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    for intent in [
        SaveIntent::SaveAs(path(&raw)),
        SaveIntent::ExportCopy(path(&raw)),
    ] {
        assert!(matches!(
            service.save(&id, expected, intent),
            Err(NativeServiceError::NativeExtensionRequired)
        ));
    }
    assert_eq!(fs::read(appended).unwrap(), b"unconfirmed existing file");
    assert!(!raw.exists());
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Unsaved);
    #[cfg(unix)]
    {
        let receipt = service
            .save(&id, expected, SaveIntent::SaveAs(path(&uppercase)))
            .unwrap();
        assert_eq!(receipt.destination.unwrap().as_path(), uppercase);
        assert!(uppercase.is_file());
        assert!(!dir.path().join("Song.PTZ.ZIP.ptz.zip").exists());
    }
}

#[test]
#[cfg(unix)]
fn replaced_but_unsynced_file_invalidates_saved_marker_and_retains_dirty_document() {
    for edited in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.ptz.zip");
        seed(&source);
        let original = fs::read(&source).unwrap();
        let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
        backend.sync_directory = |_| Err(std::io::Error::other("injected directory sync failure"));
        let mut service = NativeProjectFiles::from_backend(limits(), backend).unwrap();
        let id = service.open(path(&source)).unwrap();
        let before = service.observe(&id).unwrap();
        if edited {
            let previous = edit_pitch(&mut service, &id);
            assert_ne!(
                previous,
                service.snapshot(&id).unwrap().revision().expected()
            );
        }
        let snapshot = service.snapshot(&id).unwrap();
        let Err(NativeServiceError::Publication(failure)) =
            service.save(&id, snapshot.revision().expected(), SaveIntent::Save)
        else {
            panic!("post-replacement publication failure expected");
        };
        assert!(matches!(
            failure.cause,
            SaveError::ReplacedWithoutDurability { .. }
        ));
        if edited {
            assert_ne!(fs::read(&source).unwrap(), original);
        } else {
            assert_eq!(before.dirty, DirtyState::Clean);
        }
        let archive::DecodedArchive::Native { document, .. } = archive::decode(
            &mut fs::File::open(&source).unwrap(),
            ArchiveLimits::DEFAULT,
        )
        .unwrap() else {
            panic!("replacement must contain a complete native archive");
        };
        assert_eq!(*document, *snapshot.document());
        let after = service.observe(&id).unwrap();
        assert!(before.saved_publication.is_some());
        assert_eq!(after.saved_publication, None);
        assert_eq!(after.recovery_base_publication, before.saved_publication);
        assert_eq!(after.saved_revision, before.saved_revision);
        assert_eq!(after.saved_state, before.saved_state);
        assert_eq!(
            after.saved_marker_validity,
            SavedMarkerValidity::Invalidated
        );
        assert_eq!(after.dirty, DirtyState::Dirty);
        assert!(service.close(&id, CloseDisposition::Clean).is_err());
        assert_eq!(
            service.snapshot(&id).unwrap().revision(),
            snapshot.revision()
        );
        assert_eq!(service.active_path(&id).unwrap().unwrap().as_path(), source);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

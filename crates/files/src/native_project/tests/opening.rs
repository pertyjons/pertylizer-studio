//! Admission of documents, legacy input and successors.
use super::*;

#[test]
fn legacy_input_is_never_admitted_as_a_saved_native_document() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("legacy.ptz.zip");
    let original = br#"{"file_type":"project","version":"1.0","song":{}}"#;
    fs::write(&input, original).unwrap();
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    assert!(matches!(
        service.open(path(&input)),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::ImportRequired)
        )))
    ));
    assert_eq!(fs::read(input).unwrap(), original);
    let first = service.create().unwrap();
    let second = service.create().unwrap();
    assert_ne!(first, second);
    assert_eq!(service.observe(&first).unwrap().dirty, DirtyState::Unsaved);
    let expected = service.snapshot(&first).unwrap().revision().expected();
    assert!(matches!(
        service.save(&first, expected, SaveIntent::Autosave),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::RecoveryUnavailable
        )))
    ));
}

#[test]
fn resource_limited_open_retains_existing_document_and_source_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    seed(&source);
    let original = fs::read(&source).unwrap();
    let mut grants = limits();
    grants.archive = ArchiveLimits::new(
        FormatReadLimits::DEFAULT,
        ByteLength::new(1_000_000),
        ByteLength::new(1),
    );
    let mut service = NativeProjectFiles::new(grants, recovery_root(&dir)).unwrap();
    let incumbent = service.create().unwrap();
    let before = service.snapshot(&incumbent).unwrap();
    assert!(matches!(
        service.open(path(&source)),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::Archive(archive::ArchiveError::InputLimit))
        )))
    ));
    assert_eq!(
        service.snapshot(&incumbent).unwrap().revision(),
        before.revision()
    );
    assert_eq!(
        service.observe(&incumbent).unwrap().dirty,
        DirtyState::Unsaved
    );
    assert_eq!(fs::read(source).unwrap(), original);
}

#[test]
#[cfg(unix)]
fn symlink_input_is_refused_before_a_saved_marker_can_be_created() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    let alias = dir.path().join("link.ptz.zip");
    seed(&source);
    std::os::unix::fs::symlink(&source, &alias).unwrap();
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    assert!(matches!(
        service.open(path(&alias)),
        Err(NativeServiceError::Authority(FileOpenError::File(
            SaveError::Backend(NativeFileError::NonRegular(_))
        )))
    ));
    assert!(service.open(path(&source)).is_ok());
}

#[test]
fn native_v2_archive_is_explicitly_refused_without_changing_an_open_document() {
    use perty_project::format::{PublicationId, encode_envelope};
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("old.ptz.zip");
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = service.create().unwrap();
    let snapshot = service.snapshot(&id).unwrap();
    let encoded = encode_envelope(
        snapshot.document(),
        snapshot.assets(),
        PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    let mut old: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    old["version"] = serde_json::json!(2);
    old.as_object_mut().unwrap().remove("publication");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "project.json",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(old.to_string().as_bytes()).unwrap();
    fs::write(&input, zip.finish().unwrap().into_inner()).unwrap();
    assert!(
        matches!(service.open(path(&input)), Err(NativeServiceError::Authority(FileOpenError::File(SaveError::Backend(NativeFileError::Archive(archive::ArchiveError::Format(perty_project::format::FormatError::Unsupported { version, .. })))))) if version == "2")
    );
    assert_eq!(
        service.snapshot(&id).unwrap().revision(),
        snapshot.revision()
    );
    assert_eq!(service.observe(&id).unwrap().dirty, DirtyState::Unsaved);
    assert_eq!(service.observe(&id).unwrap().saved_publication, None);
}

#[test]
fn untitled_builder_rejects_foreign_namespace_before_admitting_an_instance() {
    let dir = tempfile::tempdir().unwrap();
    let mut grants = limits();
    grants.saves.sessions = SaveSessionCount::new(1);
    grants.opens.instances = OpenInstanceCount::new(1);
    let mut files = NativeProjectFiles::new(grants, recovery_root(&dir)).unwrap();
    let count = files.root.registered_instance_count();
    let result = files
        .root
        .create_unsaved_with::<Infallible, (), NativeServiceError>(
            grants.application,
            |namespace| {
                let (candidate, assets) = sample_fixture::fixture();
                assert_ne!(candidate.allocation.namespace(), namespace);
                Ok((LoadedProject::new(candidate, assets)?, ()))
            },
        );
    assert!(matches!(
        result,
        Err(NativeServiceError::Authority(
            FileOpenError::NamespaceMismatch
        ))
    ));
    assert_eq!(files.root.registered_instance_count(), count);
    assert!(files.create().is_ok());
}

#[test]
fn detached_native_example_retains_authored_ids_without_manual_file_authority() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let (candidate, assets) = sample_fixture::fixture();
    let namespace = candidate.allocation.namespace();
    let document = LoadedProject::new(candidate, assets)
        .unwrap()
        .with_publication(perty_project::format::PublicationId::generate().unwrap());
    let id = files.open_detached(document).unwrap();
    let snapshot = files.snapshot(&id).unwrap();
    assert_eq!(snapshot.document().data().allocation.namespace(), namespace);
    assert!(files.active_path(&id).unwrap().is_none());
    let observation = files.observe(&id).unwrap();
    assert!(observation.saved_publication.is_none());
    assert!(observation.saved_state.is_none());
    assert!(
        files
            .save(&id, snapshot.revision().expected(), SaveIntent::Save)
            .is_err()
    );
}

#[test]
fn same_path_successor_can_be_aborted_or_adopted_after_the_incumbent_closes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Source.ptz.zip");
    seed(&source);
    let mut files = NativeProjectFiles::guarded(limits(), recovery_root(&dir)).unwrap();
    let incumbent = files.open(path(&source)).unwrap();
    let _previous = edit_pitch(&mut files, &incumbent);
    let (aborted, _) = files
        .stage_cold_open(&incumbent, ColdOpenIntent::Native(path(&source)))
        .unwrap();
    let expected = files.snapshot(&aborted).unwrap().revision().expected();
    assert!(files.save(&aborted, expected, SaveIntent::Save).is_err());
    let _closed = files.close(&aborted, CloseDisposition::Clean).unwrap();
    assert_eq!(files.observe(&incumbent).unwrap().dirty, DirtyState::Dirty);
    let (adopted, _) = files
        .stage_cold_open(&incumbent, ColdOpenIntent::Native(path(&source)))
        .unwrap();
    let _closed = files.close(&incumbent, CloseDisposition::Discard).unwrap();
    let _previous = edit_pitch(&mut files, &adopted);
    let expected = files.snapshot(&adopted).unwrap().revision().expected();
    let saved = files.save(&adopted, expected, SaveIntent::Save).unwrap();
    assert!(saved.publication.is_some());
}

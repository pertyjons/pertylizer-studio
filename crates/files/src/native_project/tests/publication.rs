//! Publication witnesses and portable copies.
use super::*;

#[cfg(unix)]
fn file_publication(path: &Path) -> perty_project::format::PublicationId {
    let archive::DecodedArchive::Native { publication, .. } =
        archive::decode(&mut fs::File::open(path).unwrap(), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("native publication expected")
    };
    publication
}

#[test]
#[cfg(unix)]
fn portable_copy_writes_selected_provenance_and_leaves_the_original_session_untouched() {
    use perty_project::sampling::{
        ProvenanceRedaction, SampleAsset, SampleOrigin, SampleSource, SamplingData,
        SourceProvenancePolicy,
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original.ptz.zip");
    let (mut candidate, assets) = sample_fixture::fixture();
    let original = &candidate.sampling.samples()[0];
    let id = original.id();
    let sample = SampleAsset::new(
        id,
        original.name().into(),
        original.description().into(),
        original.pcm(),
        original.defaults(),
        SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some("/private/recording.wav".into()),
            },
            None,
        ),
    );
    candidate.sampling =
        SamplingData::new(vec![sample], candidate.sampling.maps().to_vec()).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let mut output = Cursor::new(Vec::new());
    archive::encode(
        &mut output,
        &document,
        &assets,
        perty_project::format::PublicationId::from([9; 32]),
        ArchiveLimits::DEFAULT,
    )
    .unwrap();
    fs::write(&source, output.get_ref()).unwrap();
    let mut files = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let session = files.open(path(&source)).unwrap();
    let expected = files.snapshot(&session).unwrap().revision().expected();
    for policy in [
        SourceProvenancePolicy::Preserve,
        SourceProvenancePolicy::Redact,
    ] {
        let copy = dir.path().join("export.ptz.zip");
        let receipt = files
            .save(
                &session,
                expected,
                SaveIntent::ExportPortable(path(&copy), policy),
            )
            .unwrap();
        assert_eq!(receipt.kind, SavePublicationKind::Portable(policy));
        let copy = files.open(path(&copy)).unwrap();
        let exported = files.snapshot(&copy).unwrap();
        match policy {
            SourceProvenancePolicy::Preserve => {
                assert!(receipt.redactions.is_empty());
                assert_eq!(exported.document(), &document);
            }
            SourceProvenancePolicy::Redact => {
                assert_eq!(
                    receipt.redactions,
                    [ProvenanceRedaction::ImportedPathHint { sample: id }]
                );
                assert_eq!(
                    exported.document().data().sampling.samples()[0]
                        .source()
                        .origin(),
                    &SampleOrigin::Imported { path_hint: None }
                );
            }
        }
        let _closure = files.close(&copy, CloseDisposition::Clean).unwrap();
    }
    assert_eq!(fs::read(source).unwrap(), output.into_inner());
    assert_eq!(files.snapshot(&session).unwrap().document(), &document);
    assert_eq!(files.observe(&session).unwrap().dirty, DirtyState::Clean);
}

#[test]
#[cfg(unix)]
fn repeated_manual_writes_mint_witnesses_without_changing_authored_content() {
    use perty_project::format::SemanticProjectDigest;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    seed(&source);
    let original = file_publication(&source);
    let mut service = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = service.open(path(&source)).unwrap();
    assert_eq!(
        service.observe(&id).unwrap().saved_publication,
        Some(original)
    );
    assert_eq!(
        service.observe(&id).unwrap().recovery_base_publication,
        Some(original)
    );
    let snapshot = service.snapshot(&id).unwrap();
    let expected = snapshot.revision().expected();
    let digest = SemanticProjectDigest::of(snapshot.document()).unwrap();
    let first = service
        .save(&id, expected, SaveIntent::Save)
        .unwrap()
        .publication
        .unwrap();
    let first_bytes = fs::read(&source).unwrap();
    let second = service
        .save(&id, expected, SaveIntent::Save)
        .unwrap()
        .publication
        .unwrap();
    assert_ne!(first, original);
    assert_ne!(first, second);
    assert_ne!(first_bytes, fs::read(&source).unwrap());
    assert_eq!(file_publication(&source), second);
    assert_eq!(
        service.observe(&id).unwrap().saved_publication,
        Some(second)
    );
    assert_eq!(
        service.observe(&id).unwrap().recovery_base_publication,
        Some(second)
    );
    assert_eq!(
        SemanticProjectDigest::of(service.snapshot(&id).unwrap().document()).unwrap(),
        digest
    );
    let copy = dir.path().join("copy.ptz.zip");
    let exported = service
        .save(&id, expected, SaveIntent::ExportCopy(path(&copy)))
        .unwrap()
        .publication
        .unwrap();
    assert_ne!(exported, second);
    assert_eq!(file_publication(&copy), exported);
    assert_eq!(
        service.observe(&id).unwrap().saved_publication,
        Some(second)
    );
    assert_eq!(
        service.observe(&id).unwrap().recovery_base_publication,
        Some(second)
    );
    let renamed = dir.path().join("renamed.ptz.zip");
    let saved_as = service
        .save(&id, expected, SaveIntent::SaveAs(path(&renamed)))
        .unwrap()
        .publication
        .unwrap();
    assert_ne!(saved_as, exported);
    assert_eq!(file_publication(&source), second);
    assert_eq!(file_publication(&renamed), saved_as);
    assert_eq!(
        service.observe(&id).unwrap().saved_publication,
        Some(saved_as)
    );
    assert_eq!(
        service.observe(&id).unwrap().recovery_base_publication,
        Some(saved_as)
    );
    let mut reopened = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let reopened_id = reopened.open(path(&renamed)).unwrap();
    assert_eq!(
        reopened.observe(&reopened_id).unwrap().saved_publication,
        Some(saved_as)
    );
}

#[test]
#[cfg(unix)]
fn entropy_refusal_preserves_every_destination_and_existing_witness() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.ptz.zip");
    let target = dir.path().join("target.ptz.zip");
    seed(&source);
    fs::write(&target, b"previous target").unwrap();
    let original = fs::read(&source).unwrap();
    let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
    backend.generate_publication = || {
        Err(perty_project::format::PublicationError::Entropy(
            getrandom::Error::UNSUPPORTED,
        ))
    };
    let mut service = NativeProjectFiles::from_backend(limits(), backend).unwrap();
    let id = service.open(path(&source)).unwrap();
    let before = service.observe(&id).unwrap();
    let expected = service.snapshot(&id).unwrap().revision().expected();
    for intent in [
        SaveIntent::Save,
        SaveIntent::SaveAs(path(&target)),
        SaveIntent::ExportCopy(path(&target)),
    ] {
        let Err(NativeServiceError::Publication(failure)) = service.save(&id, expected, intent)
        else {
            panic!("entropy must refuse before replacement")
        };
        assert!(matches!(
            failure.cause,
            SaveError::Backend(NativeFileError::Publication(
                perty_project::format::PublicationError::Entropy(_)
            ))
        ));
        assert_eq!(
            service.observe(&id).unwrap().saved_publication,
            before.saved_publication
        );
        assert_eq!(
            service.observe(&id).unwrap().saved_marker_validity,
            SavedMarkerValidity::Current
        );
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(fs::read(&target).unwrap(), b"previous target");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

#[test]
#[cfg(unix)]
fn uncertain_distinct_destination_never_invalidates_the_incumbent_source_witness() {
    for export in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.ptz.zip");
        let target = dir.path().join("target.ptz.zip");
        seed(&source);
        fs::write(&target, b"previous target").unwrap();
        let original = fs::read(&source).unwrap();
        let mut backend = NativeFileBackend::new(ArchiveLimits::DEFAULT, recovery_root(&dir));
        backend.sync_directory = |_| Err(std::io::Error::other("directory sync failed"));
        let mut service = NativeProjectFiles::from_backend(limits(), backend).unwrap();
        let id = service.open(path(&source)).unwrap();
        let before = service.observe(&id).unwrap();
        let expected = service.snapshot(&id).unwrap().revision().expected();
        let intent = if export {
            SaveIntent::ExportCopy(path(&target))
        } else {
            SaveIntent::SaveAs(path(&target))
        };
        let Err(NativeServiceError::Publication(failure)) = service.save(&id, expected, intent)
        else {
            panic!("post-replacement failure expected")
        };
        assert!(matches!(
            failure.cause,
            SaveError::ReplacedWithoutDurability { .. }
        ));
        assert_ne!(Some(file_publication(&target)), before.saved_publication);
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(service.active_path(&id).unwrap().unwrap().as_path(), source);
        let after = service.observe(&id).unwrap();
        assert_eq!(after.saved_publication, before.saved_publication);
        assert_eq!(after.recovery_base_publication, before.saved_publication);
        assert_eq!(after.saved_marker_validity, SavedMarkerValidity::Current);
        assert_eq!(after.dirty, DirtyState::Clean);
    }
}

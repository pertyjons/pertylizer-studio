//! Explicit export projection, not a native writer or saved-marker operation.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    assets::{AssetEncoding, AssetError, AssetId, CanonicalAsset, CanonicalAssets},
    document::ProjectCandidate,
    format::{DecodedEnvelope, FormatReadLimits, SemanticProjectDigest, encode_envelope},
    sampling::{
        PortableProjectError, ProvenanceRedaction, SampleAsset, SampleOrigin, SampleSource,
        SamplingData, SamplingError, SourceProvenancePolicy, prepare_portable_project,
    },
    snapshot_storage::SnapshotStorageBytes,
};

const PRIVATE_PATH: &str = "/home/private-user/recordings/private-take.wav";
const ORIGINAL: &[u8] = b"opaque original: PRIVATE_DEVICE_749; /home/private-user/raw";
const GRANT: SnapshotStorageBytes = SnapshotStorageBytes::new(64 * 1024 * 1024);

fn replace_source(candidate: &mut ProjectCandidate, source: SampleSource) {
    let old = &candidate.sampling.samples()[0];
    let sample = SampleAsset::new(
        old.id(),
        old.name().into(),
        old.description().into(),
        old.pcm(),
        old.defaults(),
        source,
    );
    candidate.sampling =
        SamplingData::new(vec![sample], candidate.sampling.maps().to_vec()).unwrap();
}

fn fixture(origin: SampleOrigin) -> (ProjectCandidate, CanonicalAssets, AssetId) {
    let (mut candidate, mut assets) = sample_map_fixture::fixture();
    let original = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                ORIGINAL.to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    replace_source(&mut candidate, SampleSource::new(origin, Some(original)));
    let _validated = candidate.clone().validate(&assets).unwrap();
    (candidate, assets, original)
}

#[test]
fn explicit_redaction_removes_hints_and_opaque_originals_with_exact_report_and_asset_closure() {
    let (candidate, assets, original) = fixture(SampleOrigin::Imported {
        path_hint: Some(PRIVATE_PATH.into()),
    });
    let unchanged = candidate.clone().validate(&assets).unwrap();
    let digest = SemanticProjectDigest::of(&unchanged).unwrap();
    let sample = &candidate.sampling.samples()[0];
    let id = sample.id();
    let pcm = sample.pcm();
    let pointer = assets
        .get(pcm, AssetEncoding::PcmF32LeV1)
        .unwrap()
        .bytes()
        .as_ptr();
    let mut expected = candidate.clone();
    replace_source(
        &mut expected,
        SampleSource::new(SampleOrigin::Imported { path_hint: None }, None),
    );
    let image = prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT)
        .unwrap();
    assert_eq!(image.policy(), SourceProvenancePolicy::Redact);
    assert_eq!(
        image.redactions(),
        &[
            ProvenanceRedaction::ImportedPathHint { sample: id },
            ProvenanceRedaction::OriginalSourceBytes {
                sample: id,
                asset: original
            },
        ]
    );
    assert_eq!(
        image.document(),
        &expected.validate(image.assets()).unwrap()
    );
    assert_eq!(image.assets().iter().count(), 1);
    assert!(
        image
            .assets()
            .get(original, AssetEncoding::SourceBytesV1)
            .is_err()
    );
    assert_eq!(
        image
            .assets()
            .get(pcm, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .as_ptr(),
        pointer
    );
    assert!(image.storage_bytes() <= GRANT);
    let json = encode_envelope(
        image.document(),
        image.assets(),
        perty_project::format::PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    assert!(!json.contains(PRIVATE_PATH));
    let report = format!("{:?}", image.redactions());
    assert!(!report.contains(PRIVATE_PATH));
    assert!(!report.contains("PRIVATE_DEVICE_749"));
    let restored = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(image.assets())
        .unwrap();
    assert_eq!(&restored, image.document());
    // Separate input owners remain unchanged, including original private data.
    assert_eq!(SemanticProjectDigest::of(&unchanged).unwrap(), digest);
    assert_eq!(
        assets
            .get(original, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        ORIGINAL
    );
    assert_eq!(
        unchanged.data().sampling.samples()[0].source().origin(),
        &SampleOrigin::Imported {
            path_hint: Some(PRIVATE_PATH.into())
        }
    );
}

#[test]
fn explicit_preservation_keeps_complete_authored_document_and_original_bytes() {
    let (candidate, assets, original) = fixture(SampleOrigin::Imported {
        path_hint: Some(PRIVATE_PATH.into()),
    });
    let expected = candidate.clone().validate(&assets).unwrap();
    let image =
        prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Preserve, GRANT)
            .unwrap();
    assert_eq!(image.document(), &expected);
    assert_eq!(
        SemanticProjectDigest::of(image.document()).unwrap(),
        SemanticProjectDigest::of(&expected).unwrap()
    );
    assert!(image.redactions().is_empty());
    assert_eq!(image.assets().iter().count(), 2);
    assert_eq!(
        image
            .assets()
            .get(original, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        ORIGINAL
    );
}

#[test]
fn absent_empty_recorded_and_generated_provenance_have_deliberate_dispositions() {
    for origin in [
        SampleOrigin::Imported { path_hint: None },
        SampleOrigin::Imported {
            path_hint: Some(String::new()),
        },
        SampleOrigin::Recorded {},
        SampleOrigin::Generated {},
    ] {
        let (candidate, assets, original) = fixture(origin.clone());
        let id = candidate.sampling.samples()[0].id();
        let had_hint = matches!(&origin, SampleOrigin::Imported { path_hint: Some(_) });
        let image =
            prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT)
                .unwrap();
        let expected_origin = match origin {
            SampleOrigin::Imported { .. } => SampleOrigin::Imported { path_hint: None },
            value => value,
        };
        assert_eq!(
            image.document().data().sampling.samples()[0]
                .source()
                .origin(),
            &expected_origin
        );
        let mut report = Vec::new();
        if had_hint {
            report.push(ProvenanceRedaction::ImportedPathHint { sample: id });
        }
        report.push(ProvenanceRedaction::OriginalSourceBytes {
            sample: id,
            asset: original,
        });
        assert_eq!(image.redactions(), report);
    }
}

#[test]
fn invalid_original_reference_is_not_repaired_by_a_policy_that_would_remove_it() {
    let (mut candidate, assets, _) = fixture(SampleOrigin::Generated {});
    let missing = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"missing".to_vec().into_boxed_slice(),
    )
    .unwrap()
    .id();
    replace_source(
        &mut candidate,
        SampleSource::new(SampleOrigin::Generated {}, Some(missing)),
    );
    assert!(matches!(
        prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT),
        Err(PortableProjectError::Sampling(_))
    ));
}

#[test]
fn zero_retained_grant_refuses() {
    let (candidate, assets, original) = fixture(SampleOrigin::Imported {
        path_hint: Some(PRIVATE_PATH.into()),
    });
    assert!(matches!(
        prepare_portable_project(
            candidate,
            &assets,
            SourceProvenancePolicy::Redact,
            SnapshotStorageBytes::NONE
        ),
        Err(PortableProjectError::StorageLimit)
    ));
    assert_eq!(
        assets
            .get(original, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        ORIGINAL
    );
}

#[test]
fn asset_payloads_are_charged_to_retained_output_without_charging_removed_originals() {
    let (mut candidate, mut assets, _) = fixture(SampleOrigin::Generated {});
    let large = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                vec![73; 1_000_000].into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    replace_source(
        &mut candidate,
        SampleSource::new(SampleOrigin::Generated {}, Some(large)),
    );
    let grant = SnapshotStorageBytes::new(200_000);
    assert!(matches!(
        prepare_portable_project(
            candidate.clone(),
            &assets,
            SourceProvenancePolicy::Preserve,
            grant
        ),
        Err(PortableProjectError::StorageLimit)
    ));
    let redacted =
        prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, grant)
            .unwrap();
    assert!(redacted.storage_bytes() <= grant);
    assert_eq!(redacted.assets().iter().count(), 1);
    assert_eq!(
        assets
            .get(large, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes()
            .len(),
        1_000_000
    );
}

#[test]
fn invalid_root_reference_still_refuses_after_valid_sample_redaction() {
    let (mut candidate, assets, _) = fixture(SampleOrigin::Imported {
        path_hint: Some(PRIVATE_PATH.into()),
    });
    candidate.default_tuning = perty_project::identity::TuningId::try_from(999_999_u64).unwrap();
    assert!(matches!(
        prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT),
        Err(PortableProjectError::Document(_))
    ));
}

#[test]
fn conservative_input_preflight_refuses_even_when_the_eventual_image_would_fit() {
    let (candidate, assets, _) = fixture(SampleOrigin::Imported {
        path_hint: Some("p".repeat(1_000_000)),
    });
    let smaller = SnapshotStorageBytes::new(200_000);
    assert!(matches!(
        prepare_portable_project(
            candidate.clone(),
            &assets,
            SourceProvenancePolicy::Redact,
            smaller
        ),
        Err(PortableProjectError::StorageLimit)
    ));
    let admitted =
        prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT)
            .unwrap();
    assert!(admitted.storage_bytes() < smaller);
}

#[test]
fn shared_original_has_one_asset_and_separate_ordered_redactions_for_each_sample() {
    use perty_project::{authoring::AllocationAuthority, identity::SampleId};
    let (mut candidate, assets, original) = fixture(SampleOrigin::Imported {
        path_hint: Some(PRIVATE_PATH.into()),
    });
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let second_id: SampleId = batch.allocate().unwrap();
    let first = candidate.sampling.samples()[0].clone();
    let first_id = first.id();
    let second = SampleAsset::new(
        second_id,
        "Second entity".into(),
        String::new(),
        first.pcm(),
        first.defaults(),
        first.source().clone(),
    );
    candidate.sampling =
        SamplingData::new(vec![second, first], candidate.sampling.maps().to_vec()).unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let preserved = prepare_portable_project(
        candidate.clone(),
        &assets,
        SourceProvenancePolicy::Preserve,
        GRANT,
    )
    .unwrap();
    assert_eq!(preserved.assets().iter().count(), 2);
    assert!(preserved.redactions().is_empty());
    let redacted =
        prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT)
            .unwrap();
    assert_eq!(redacted.assets().iter().count(), 1);
    let expected: Vec<_> = [first_id, second_id]
        .into_iter()
        .flat_map(|sample| {
            [
                ProvenanceRedaction::ImportedPathHint { sample },
                ProvenanceRedaction::OriginalSourceBytes {
                    sample,
                    asset: original,
                },
            ]
        })
        .collect();
    assert_eq!(redacted.redactions(), expected);
}

#[test]
fn wrong_original_encoding_is_not_hidden_by_redaction() {
    let (mut candidate, assets, _) = fixture(SampleOrigin::Generated {});
    let pcm = candidate.sampling.samples()[0].pcm();
    replace_source(
        &mut candidate,
        SampleSource::new(SampleOrigin::Generated {}, Some(pcm)),
    );
    assert!(
        matches!(prepare_portable_project(candidate, &assets, SourceProvenancePolicy::Redact, GRANT),
        Err(PortableProjectError::Sampling(SamplingError::Asset(AssetError::EncodingMismatch { id, .. }))) if id == pcm)
    );
}

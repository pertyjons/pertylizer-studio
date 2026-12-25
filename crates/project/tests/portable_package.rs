//! Real validated package images; no project extraction, archive or memory-grant claim.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;
use perty_project::{
    assets::{AssetEncoding, AssetId, CanonicalAsset, CanonicalAssets},
    authoring::AllocationAuthority,
    format::{
        ByteLength, FormatReadLimits,
        package::{DecodedPackage, ValidatedPackage},
    },
    identity::SampleId,
    sampling::{
        ProvenanceRedaction, SampleAsset, SampleMap, SampleOrigin, SampleSource, SampleZone,
        SamplingData, SourceProvenancePolicy as Policy,
    },
    standalone::{
        PackageProvenanceRedaction as Change, PackageResources, PortablePackageError as Error,
        PresetContent, ProvenanceRedactionCount as Count, SourceContextCandidate,
        SourceSeedProvenance, prepare_portable_package,
    },
    values::ProjectSeed,
};
use serde_json::{Value, json};
const PATH: &str = "/home/private-owner/secret-session/take.wav";
const SEED: u64 = 9_876_543_210;
#[derive(Clone, Copy)]
enum Kind {
    Instrument,
    Bare,
    Template,
}
fn original_bytes() -> Vec<u8> {
    let mut bytes = b"PRIVATE_DEVICE_749; private source file".to_vec();
    bytes.resize(1024, 17);
    bytes
}
fn context() -> SourceContextCandidate {
    SourceContextCandidate {
        inherited_tuning: None,
        inherited_glide: None,
        seed_provenance: SourceSeedProvenance::Value(ProjectSeed::new(SEED)),
    }
}
fn private_sample(resources: &mut PackageResources, assets: &mut CanonicalAssets) -> AssetId {
    let original = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                original_bytes().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let old = &resources.sampling.samples()[0];
    let sample = SampleAsset::new(
        old.id(),
        old.name().into(),
        old.description().into(),
        old.pcm(),
        old.defaults(),
        SampleSource::new(
            SampleOrigin::Imported {
                path_hint: Some(PATH.into()),
            },
            Some(original),
        ),
    );
    resources.sampling =
        SamplingData::new(vec![sample], resources.sampling.maps().to_vec()).unwrap();
    original
}
fn make_package(kind: Kind, with_context: bool) -> (ValidatedPackage, AssetId) {
    let mut assets = fixture::source_with_assets().1;
    match kind {
        Kind::Instrument | Kind::Bare => {
            let mut body = fixture::preset();
            if matches!(kind, Kind::Bare) {
                let PresetContent::Instrument(instrument) = body.content else {
                    panic!("instrument");
                };
                body.content = PresetContent::Patch(Box::new(instrument.patch));
                body.resources.tunings.clear();
                body.source_context = Some(context());
            } else {
                body.source_context.as_mut().unwrap().seed_provenance = context().seed_provenance;
            }
            if !with_context {
                body.source_context = None;
                body.resources.tunings.clear();
            }
            let original = private_sample(&mut body.resources, &mut assets);
            (
                ValidatedPackage::Preset(Box::new(body.validate(assets).unwrap())),
                original,
            )
        }
        Kind::Template => {
            let mut body = fixture::template();
            body.source_context = with_context.then(context);
            let original = private_sample(&mut body.resources, &mut assets);
            (
                ValidatedPackage::Template(Box::new(body.validate(assets).unwrap())),
                original,
            )
        }
    }
}
fn resources(package: &ValidatedPackage) -> &PackageResources {
    match package {
        ValidatedPackage::Preset(preset) => &preset.body().resources,
        ValidatedPackage::Template(template) => &template.body().resources,
    }
}
fn source_context(package: &ValidatedPackage) -> Option<&SourceContextCandidate> {
    match package {
        ValidatedPackage::Preset(preset) => preset.body().source_context.as_ref(),
        ValidatedPackage::Template(template) => template.body().source_context.as_ref(),
    }
}
fn body(package: &ValidatedPackage) -> Value {
    match package {
        ValidatedPackage::Preset(preset) => serde_json::to_value(preset.body()).unwrap(),
        ValidatedPackage::Template(template) => serde_json::to_value(template.body()).unwrap(),
    }
}

#[test]
fn preserve_keeps_exact_members_assets_and_semantic_identity_for_all_three_shapes() {
    for kind in [Kind::Instrument, Kind::Bare, Kind::Template] {
        let (package, original) = make_package(kind, true);
        let encoded = package.encode(FormatReadLimits::DEFAULT).unwrap();
        let digest = package.semantic_digest().unwrap();
        let input = body(&package);
        let image = prepare_portable_package(
            package,
            Policy::Preserve,
            FormatReadLimits::DEFAULT,
            Count::new(0),
        )
        .unwrap();
        assert_eq!(image.policy(), Policy::Preserve);
        assert!(image.redactions().is_empty());
        assert_eq!(body(image.package()), input);
        assert_eq!(
            image.package().encode(FormatReadLimits::DEFAULT).unwrap(),
            encoded
        );
        assert_eq!(image.package().semantic_digest().unwrap(), digest);
        assert_eq!(
            image
                .package()
                .assets()
                .get(original, AssetEncoding::SourceBytesV1)
                .unwrap()
                .bytes(),
            original_bytes()
        );
    }
}

#[test]
fn redact_removes_only_declared_provenance_with_exact_changes_and_pcm_leases() {
    for kind in [Kind::Instrument, Kind::Bare, Kind::Template] {
        let (package, original) = make_package(kind, true);
        let mut expected = body(&package);
        let sample = resources(&package).sampling.samples()[0].id();
        let pcm = resources(&package).sampling.samples()[0].pcm();
        let bytes = package
            .assets()
            .get(pcm, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .to_vec();
        let pointer = package
            .assets()
            .get(pcm, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .as_ptr();
        let shape = package
            .assets()
            .get(pcm, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .pcm_shape();
        let digest = package.semantic_digest().unwrap();
        expected["resources"]["sampling"]["samples"][0]["source"]["origin"]["path_hint"] =
            Value::Null;
        expected["resources"]["sampling"]["samples"][0]["source"]["original_bytes"] = Value::Null;
        expected["source_context"]["seed_provenance"] = json!({"kind":"redacted"});
        let image = prepare_portable_package(
            package,
            Policy::Redact,
            FormatReadLimits::DEFAULT,
            Count::new(3),
        )
        .unwrap();
        assert_eq!(image.policy(), Policy::Redact);
        assert_eq!(body(image.package()), expected);
        assert_ne!(image.package().semantic_digest().unwrap(), digest);
        assert_eq!(
            image.redactions(),
            [
                Change::Sample(ProvenanceRedaction::ImportedPathHint { sample }),
                Change::Sample(ProvenanceRedaction::OriginalSourceBytes {
                    sample,
                    asset: original
                }),
                Change::SeedProvenance
            ]
        );
        assert_eq!(image.package().assets().iter().count(), 1);
        assert!(
            image
                .package()
                .assets()
                .get(original, AssetEncoding::SourceBytesV1)
                .is_err()
        );
        let asset = image
            .package()
            .assets()
            .get(pcm, AssetEncoding::PcmF32LeV1)
            .unwrap();
        assert_eq!(asset.bytes(), bytes);
        assert_eq!(asset.bytes().as_ptr(), pointer);
        assert_eq!(asset.pcm_shape(), shape);
        let report = format!("{:?}", image.redactions());
        assert!(!report.contains(PATH));
        assert!(!report.contains(&SEED.to_string()));
        assert!(!report.contains("PRIVATE_DEVICE_749"));
        let encoded = image.package().encode(FormatReadLimits::DEFAULT).unwrap();
        assert!(!encoded.contains(PATH));
        let loaded = DecodedPackage::decode(&encoded, FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(image.package().assets().clone())
            .unwrap();
        assert_eq!(
            loaded.semantic_digest().unwrap(),
            image.package().semantic_digest().unwrap()
        );
    }
}

#[test]
fn report_quota_is_exact_and_incoming_original_assets_cannot_hide_behind_redaction() {
    let (package, _) = make_package(Kind::Template, true);
    assert!(
        matches!(prepare_portable_package(package,Policy::Redact,FormatReadLimits::DEFAULT,Count::new(2)),Err(Error::ReportLimit{required,limit}) if required==Count::new(3)&&limit==Count::new(2))
    );
    let (package, original) = make_package(Kind::Template, true);
    let pcm = resources(&package).sampling.samples()[0].pcm();
    let limit = ByteLength::new(
        u64::try_from(
            package
                .assets()
                .get(pcm, AssetEncoding::PcmF32LeV1)
                .unwrap()
                .bytes()
                .len(),
        )
        .unwrap(),
    );
    let limits = FormatReadLimits {
        asset_bytes: limit,
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        prepare_portable_package(package, Policy::Redact, limits, Count::new(3)),
        Err(Error::Format(
            perty_project::format::FormatError::AssetRead(error)
        )) if error.asset == original && matches!(error.source, perty_project::format::FormatReadError::Limit(perty_project::format::ReadLimitKind::AssetBytes))
    ));
}

#[test]
fn absent_context_stays_absent_and_redaction_is_idempotent() {
    for kind in [Kind::Instrument, Kind::Bare, Kind::Template] {
        let (package, _) = make_package(kind, false);
        let image = prepare_portable_package(
            package,
            Policy::Redact,
            FormatReadLimits::DEFAULT,
            Count::new(2),
        )
        .unwrap();
        assert_eq!(source_context(image.package()), None);
        assert_eq!(image.redactions().len(), 2);
        let encoded = image.package().encode(FormatReadLimits::DEFAULT).unwrap();
        let (package, _changes, _policy) = image.into_parts();
        let again = prepare_portable_package(
            package,
            Policy::Redact,
            FormatReadLimits::DEFAULT,
            Count::new(0),
        )
        .unwrap();
        assert!(again.redactions().is_empty());
        assert_eq!(
            again.package().encode(FormatReadLimits::DEFAULT).unwrap(),
            encoded
        );
    }
    let (package, _) = make_package(Kind::Template, true);
    let image = prepare_portable_package(
        package,
        Policy::Redact,
        FormatReadLimits::DEFAULT,
        Count::new(3),
    )
    .unwrap();
    let (package, _changes, _policy) = image.into_parts();
    let again = prepare_portable_package(
        package,
        Policy::Redact,
        FormatReadLimits::DEFAULT,
        Count::new(0),
    )
    .unwrap();
    assert!(again.redactions().is_empty());
    assert_eq!(
        source_context(again.package()).unwrap().seed_provenance,
        SourceSeedProvenance::Redacted
    );
}

#[test]
fn shared_originals_are_removed_once_as_assets_and_reported_for_each_sample() {
    let (package, original) = make_package(Kind::Template, true);
    let ValidatedPackage::Template(template) = package else {
        panic!("template");
    };
    let mut body = template.body().clone();
    let assets = template.assets().clone();
    let authority = AllocationAuthority::open(body.resources.allocation.clone());
    let mut batch = authority.begin();
    let old = &body.resources.sampling.samples()[0];
    let sample_id = batch.allocate::<SampleId>().unwrap();
    let sample = SampleAsset::new(
        sample_id,
        "Second".into(),
        String::new(),
        old.pcm(),
        old.defaults(),
        old.source().clone(),
    );
    let first = old.id();
    let map = &body.resources.sampling.maps()[0];
    let mut zones = map.zones().to_vec();
    zones.push(SampleZone::new(
        batch.allocate().unwrap(),
        sample_id,
        map.zones()[0].settings(),
    ));
    let map = SampleMap::new(map.id(), map.name().into(), map.selection(), zones).unwrap();
    body.resources.sampling = SamplingData::new(vec![old.clone(), sample], vec![map]).unwrap();
    body.resources.allocation = batch.candidate_snapshot(&authority).unwrap();
    let package = ValidatedPackage::Template(Box::new(body.validate(assets).unwrap()));
    let image = prepare_portable_package(
        package,
        Policy::Redact,
        FormatReadLimits::DEFAULT,
        Count::new(5),
    )
    .unwrap();
    assert_eq!(image.package().assets().iter().count(), 1);
    assert_eq!(
        image.redactions(),
        [
            Change::Sample(ProvenanceRedaction::ImportedPathHint { sample: first }),
            Change::Sample(ProvenanceRedaction::OriginalSourceBytes {
                sample: first,
                asset: original
            }),
            Change::Sample(ProvenanceRedaction::ImportedPathHint { sample: sample_id }),
            Change::Sample(ProvenanceRedaction::OriginalSourceBytes {
                sample: sample_id,
                asset: original
            }),
            Change::SeedProvenance
        ]
    );
}

#[test]
fn known_unseeded_provenance_is_redacted_and_existing_redaction_is_not_reported_twice() {
    for seed in [
        SourceSeedProvenance::Unseeded,
        SourceSeedProvenance::Redacted,
    ] {
        let (package, _) = make_package(Kind::Template, true);
        let ValidatedPackage::Template(template) = package else {
            panic!("template");
        };
        let mut body = template.body().clone();
        body.source_context.as_mut().unwrap().seed_provenance = seed;
        let package =
            ValidatedPackage::Template(Box::new(body.validate(template.assets().clone()).unwrap()));
        let required = if seed == SourceSeedProvenance::Unseeded {
            3
        } else {
            2
        };
        let image = prepare_portable_package(
            package,
            Policy::Redact,
            FormatReadLimits::DEFAULT,
            Count::new(required),
        )
        .unwrap();
        assert_eq!(
            source_context(image.package()).unwrap().seed_provenance,
            SourceSeedProvenance::Redacted
        );
        assert_eq!(image.redactions().len(), required);
        assert_eq!(
            image.redactions().contains(&Change::SeedProvenance),
            seed == SourceSeedProvenance::Unseeded
        );
    }
}

#[test]
fn authored_text_is_preserved_and_never_claimed_to_be_anonymized() {
    let (package, _) = make_package(Kind::Template, true);
    let ValidatedPackage::Template(template) = package else {
        panic!("template");
    };
    let mut body = template.body().clone();
    body.metadata.author_text = Some(PATH.into());
    body.metadata.description = Some("Authored notes remain authored data".into());
    let metadata = body.metadata.clone();
    let package =
        ValidatedPackage::Template(Box::new(body.validate(template.assets().clone()).unwrap()));
    let image = prepare_portable_package(
        package,
        Policy::Redact,
        FormatReadLimits::DEFAULT,
        Count::new(3),
    )
    .unwrap();
    let ValidatedPackage::Template(template) = image.package() else {
        panic!("template");
    };
    assert_eq!(template.body().metadata, metadata);
    let SampleOrigin::Imported { path_hint } = template.body().resources.sampling.samples()[0]
        .source()
        .origin()
    else {
        panic!("imported");
    };
    assert_eq!(path_hint, &None);
}

#[test]
fn source_json_quota_is_checked_even_when_the_redacted_member_would_fit() {
    use perty_project::json::CanonicalJsonBytes;
    let (package, _) = make_package(Kind::Template, true);
    let source_length = package.encode(FormatReadLimits::DEFAULT).unwrap().len();
    let image = prepare_portable_package(
        package,
        Policy::Redact,
        FormatReadLimits::DEFAULT,
        Count::new(3),
    )
    .unwrap();
    assert!(
        image
            .package()
            .encode(FormatReadLimits::DEFAULT)
            .unwrap()
            .len()
            < source_length - 1
    );
    let (package, _) = make_package(Kind::Template, true);
    let mut limits = FormatReadLimits::DEFAULT;
    limits.json.bytes = CanonicalJsonBytes::new(source_length - 1);
    assert!(matches!(
        prepare_portable_package(package, Policy::Redact, limits, Count::new(3)),
        Err(Error::Format(
            perty_project::format::FormatError::Admission(
                perty_project::json::CanonicalJsonError::Bytes { .. }
            )
        ))
    ));
}

#[test]
fn growing_redacted_json_is_checked_against_the_output_member_limit() {
    use perty_project::json::{CanonicalJsonBytes, CanonicalJsonError};
    fn input() -> ValidatedPackage {
        let mut body = fixture::template();
        let old = &body.resources.sampling.samples()[0];
        let sample = SampleAsset::new(
            old.id(),
            old.name().into(),
            old.description().into(),
            old.pcm(),
            old.defaults(),
            SampleSource::new(
                SampleOrigin::Imported {
                    path_hint: Some(String::new()),
                },
                None,
            ),
        );
        body.resources.sampling =
            SamplingData::new(vec![sample], body.resources.sampling.maps().to_vec()).unwrap();
        ValidatedPackage::Template(Box::new(
            body.validate(fixture::source_with_assets().1).unwrap(),
        ))
    }
    let package = input();
    let length = package.encode(FormatReadLimits::DEFAULT).unwrap().len();
    let image = prepare_portable_package(
        package,
        Policy::Redact,
        FormatReadLimits::DEFAULT,
        Count::new(1),
    )
    .unwrap();
    assert_eq!(
        image
            .package()
            .encode(FormatReadLimits::DEFAULT)
            .unwrap()
            .len(),
        length + 2
    );
    let mut limits = FormatReadLimits::DEFAULT;
    limits.json.bytes = CanonicalJsonBytes::new(length);
    assert!(
        matches!(prepare_portable_package(input(),Policy::Redact,limits,Count::new(1)),Err(Error::Format(perty_project::format::FormatError::Admission(CanonicalJsonError::Bytes{required,limit}))) if required.get()==length+2 && limit.get()==length)
    );
}

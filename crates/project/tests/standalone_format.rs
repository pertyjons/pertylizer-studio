//! Standalone package admission through bounded JSON members and physical archives.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    assets::{AssetEncoding, AssetId, CanonicalAsset, CanonicalAssets},
    format::{
        ArchiveEntryLimit, AssetClosureMismatch, ByteLength, DecodedEnvelope, FormatError,
        FormatReadBudget, FormatReadLimits, PcmChannelLimit, PcmSampleRateLimit,
        package::{
            DecodedPackage, PackageFormatError, PackageKind, ValidatedPackage, dispatch_package,
        },
    },
    json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonError},
};
use serde_json::{Value, json};

fn packages() -> [ValidatedPackage; 2] {
    [
        ValidatedPackage::Preset(Box::new(
            fixture::preset()
                .validate(fixture::source_with_assets().1)
                .unwrap(),
        )),
        ValidatedPackage::Template(Box::new(
            fixture::template()
                .validate(fixture::source_with_assets().1)
                .unwrap(),
        )),
    ]
}

#[test]
fn standalone_zip_round_trip_preserves_each_body_and_asset_without_project_authority() {
    use perty_project::archive::{self, ArchiveLimits};
    use std::io::Cursor;
    for package in packages() {
        let limits = ArchiveLimits::DEFAULT;
        let mut archive = Cursor::new(Vec::new());
        archive::encode_package(&mut archive, &package, limits).unwrap();
        let reread = archive::decode_package(&mut archive, limits).unwrap();
        assert_eq!(
            reread.semantic_digest().unwrap(),
            package.semantic_digest().unwrap()
        );
        for asset in package.assets().iter() {
            assert_eq!(
                reread
                    .assets()
                    .get(asset.id(), asset.encoding())
                    .unwrap()
                    .bytes(),
                asset.bytes()
            );
        }
        assert!(archive::decode(&mut archive, limits).is_err());
        assert!(
            archive::decode_package(&mut Cursor::new(&archive.get_ref()[..16]), limits).is_err()
        );
    }
}

#[test]
fn standalone_archive_refuses_missing_duplicate_foreign_and_undeclared_members() {
    use perty_project::archive::{self, ArchiveError, ArchiveLimits};
    use std::io::{Cursor, Read, Write};
    let mut valid = Cursor::new(Vec::new());
    archive::encode_package(&mut valid, &packages()[0], ArchiveLimits::DEFAULT).unwrap();
    let mut original = zip::ZipArchive::new(valid).unwrap();
    for extra in [
        None,
        Some("project.json"),
        Some("another.json"),
        Some("unknown"),
    ] {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for index in 0..original.len() {
            let mut entry = original.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            if extra.is_none() && name == "package.json" {
                continue;
            }
            writer.start_file(name, options).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        if let Some(name) = extra {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"{}").unwrap();
        }
        let mut bytes = writer.finish().unwrap().into_inner();
        if extra == Some("another.json") {
            let locations: Vec<_> = bytes
                .windows(12)
                .enumerate()
                .filter_map(|(index, name)| (name == b"another.json").then_some(index))
                .collect();
            assert_eq!(locations.len(), 2);
            for index in locations {
                bytes[index..index + 12].copy_from_slice(b"package.json");
            }
        }
        let error =
            archive::decode_package(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).unwrap_err();
        match extra {
            None => assert!(matches!(error, ArchiveError::Missing(name) if name == "package.json")),
            Some("another.json") => assert!(matches!(
                error,
                ArchiveError::Structure("duplicate member name")
            )),
            Some(name) => assert!(matches!(error, ArchiveError::Member(member) if member == name)),
        }
    }
}

fn encoded() -> Value {
    serde_json::from_str(&packages()[1].encode(FormatReadLimits::DEFAULT).unwrap()).unwrap()
}

#[test]
fn both_kinds_round_trip_through_real_bounded_member_reads_with_exact_body_and_bytes() {
    for package in packages() {
        let limits = FormatReadLimits::DEFAULT;
        let text = package.encode(limits).unwrap();
        let expected = package
            .assets()
            .iter()
            .map(|asset| asset.id())
            .min()
            .unwrap();
        let failure = DecodedPackage::decode(&text, limits)
            .unwrap()
            .validate(CanonicalAssets::default())
            .unwrap_err();
        assert!(failure.to_string().contains(&expected.to_string()));
        assert!(
            matches!(failure, PackageFormatError::Format(FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::MissingPayload }) if asset == expected)
        );
        assert_eq!(dispatch_package(&text, limits).unwrap(), package.kind());
        assert!(DecodedEnvelope::decode(&text, limits).is_err());
        let mut budget = FormatReadBudget::new(limits);
        let loaded = budget
            .read_json(
                text.as_bytes(),
                ByteLength::new(u64::try_from(text.len()).unwrap()),
            )
            .unwrap();
        let decoded = DecodedPackage::decode(&loaded, limits).unwrap();
        let mut supplied = CanonicalAssets::default();
        for record in decoded.asset_records() {
            let actual = package
                .assets()
                .get(record.id(), record.encoding())
                .unwrap();
            let reread = budget.read_asset(actual.bytes(), record).unwrap();
            assert_eq!(reread.bytes(), actual.bytes());
            let _id = supplied.insert(reread).unwrap();
        }
        let round_trip = decoded.validate(supplied).unwrap();
        assert_eq!(round_trip.kind(), package.kind());
        assert_eq!(round_trip.encode(limits).unwrap(), text);
        assert_eq!(
            round_trip.semantic_digest().unwrap(),
            package.semantic_digest().unwrap()
        );
        let canonical_body = match &package {
            ValidatedPackage::Preset(preset) => serde_json::to_string(preset.body()).unwrap(),
            ValidatedPackage::Template(template) => serde_json::to_string(template.body()).unwrap(),
        };
        assert!(text.contains(&format!("\"body\":{canonical_body}")));
    }
}

#[test]
fn unknown_kind_or_version_refuses_before_body_and_manifest_decode() {
    for kind in [
        "pertylizer-preset",
        "pertylizer-template",
        "pertylizer-project",
        "unknown",
    ] {
        for version in [
            "0",
            "2",
            "18446744073709551615",
            "1.0",
            "1e0",
            "\"1\"",
            "null",
            "true",
        ] {
            let text =
                format!(r#"{{"format":"{kind}","version":{version},"body":false,"assets":false}}"#);
            assert!(
                matches!(
                    DecodedPackage::decode(&text, FormatReadLimits::DEFAULT),
                    Err(PackageFormatError::Format(FormatError::Unsupported { .. }))
                ),
                "{text}"
            );
        }
    }
    for text in [
        r#"{"file_type":"project","version":"1.1"}"#,
        r#"{"format":"pertylizer-preset","file_type":"patch","version":1}"#,
    ] {
        assert!(matches!(
            dispatch_package(text, FormatReadLimits::DEFAULT),
            Err(FormatError::InvalidDispatch)
        ));
    }
}

#[test]
fn envelope_is_closed_required_object_and_never_cross_decodes_content_kinds() {
    for package in packages() {
        let original: Value =
            serde_json::from_str(&package.encode(FormatReadLimits::DEFAULT).unwrap()).unwrap();
        for field in ["format", "version", "body", "assets"] {
            let mut missing = original.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                DecodedPackage::decode(&missing.to_string(), FormatReadLimits::DEFAULT).is_err(),
                "{field}"
            );
            let mut null = original.clone();
            null[field] = Value::Null;
            assert!(
                DecodedPackage::decode(&null.to_string(), FormatReadLimits::DEFAULT).is_err(),
                "{field}"
            );
        }
        let mut extra = original.clone();
        extra["extra"] = json!(true);
        assert!(DecodedPackage::decode(&extra.to_string(), FormatReadLimits::DEFAULT).is_err());
        let positional = json!([
            original["format"],
            original["version"],
            original["body"],
            original["assets"]
        ]);
        assert!(
            DecodedPackage::decode(&positional.to_string(), FormatReadLimits::DEFAULT).is_err()
        );
    }
    for package in packages() {
        let mut wrong: Value =
            serde_json::from_str(&package.encode(FormatReadLimits::DEFAULT).unwrap()).unwrap();
        wrong["format"] = json!(match package.kind() {
            PackageKind::Preset => "pertylizer-template",
            PackageKind::Template => "pertylizer-preset",
        });
        assert!(DecodedPackage::decode(&wrong.to_string(), FormatReadLimits::DEFAULT).is_err());
    }
    let original = packages()[0].encode(FormatReadLimits::DEFAULT).unwrap();
    for (field, key) in [
        ("\"format\":\"pertylizer-preset\"", "format"),
        ("\"version\":1", "version"),
    ] {
        let text = original.replacen(field, &format!("{field},{field}"), 1);
        assert!(
            matches!(DecodedPackage::decode(&text, FormatReadLimits::DEFAULT),
            Err(PackageFormatError::Format(FormatError::Admission(CanonicalJsonError::DuplicateKey { key: actual, .. }))) if actual == key)
        );
    }
}

#[test]
fn manifest_reuses_canonical_paths_order_and_supplied_byte_validation() {
    let original = encoded();
    for field in ["id", "path", "byte_length", "encoding"] {
        let mut invalid = original.clone();
        invalid["assets"][0].as_object_mut().unwrap().remove(field);
        assert!(DecodedPackage::decode(&invalid.to_string(), FormatReadLimits::DEFAULT).is_err());
    }
    for (field, value) in [
        ("path", json!("../outside.pcm")),
        ("encoding", json!("unknown")),
        ("unexpected", json!(0)),
    ] {
        let mut invalid = original.clone();
        invalid["assets"][0][field] = value;
        assert!(
            DecodedPackage::decode(&invalid.to_string(), FormatReadLimits::DEFAULT).is_err(),
            "{field}"
        );
    }
    let mut duplicate = original.clone();
    duplicate["assets"]
        .as_array_mut()
        .unwrap()
        .push(original["assets"][0].clone());
    assert!(matches!(
        DecodedPackage::decode(&duplicate.to_string(), FormatReadLimits::DEFAULT),
        Err(PackageFormatError::Format(FormatError::AssetDeclaration(_)))
    ));
    let mut length = original.clone();
    length["assets"][0]["byte_length"] = json!(1);
    assert!(matches!(
        DecodedPackage::decode(&length.to_string(), FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(fixture::source_with_assets().1),
        Err(PackageFormatError::Format(FormatError::AssetContent(_)))
    ));
    let expected: AssetId = serde_json::from_value(original["assets"][0]["id"].clone()).unwrap();
    let failure = DecodedPackage::decode(&original.to_string(), FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(CanonicalAssets::default())
        .unwrap_err();
    assert!(failure.to_string().contains(&expected.to_string()));
    assert!(matches!(failure,
        PackageFormatError::Format(FormatError::AssetClosure {
            asset, mismatch: AssetClosureMismatch::MissingPayload
        }) if asset == expected
    ));
    let mut extra = fixture::source_with_assets().1;
    let extra_id = extra
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"unrelated".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        DecodedPackage::decode(&original.to_string(), FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(extra),
        Err(PackageFormatError::Format(FormatError::AssetClosure {
            asset, mismatch: AssetClosureMismatch::UndeclaredPayload
        })) if asset == extra_id
    ));
    let mut no_manifest = original;
    no_manifest["assets"] = json!([]);
    assert!(
        DecodedPackage::decode(&no_manifest.to_string(), FormatReadLimits::DEFAULT)
            .unwrap()
            .validate(CanonicalAssets::default())
            .is_err()
    );
}

#[test]
fn every_shared_read_limit_applies_to_standalone_members_and_writing() {
    let package = packages().into_iter().next().unwrap();
    let encoded = package.encode(FormatReadLimits::DEFAULT).unwrap();
    let mut profiles = [FormatReadLimits::DEFAULT; 7];
    profiles[0].json.bytes = CanonicalJsonBytes::new(encoded.len() - 1);
    profiles[1].json.depth = CanonicalJsonDepth::try_from(1_usize).unwrap();
    profiles[2].entries = ArchiveEntryLimit::new(1);
    profiles[3].asset_bytes = ByteLength::new(0);
    profiles[4].total_decoded_bytes = ByteLength::new(u64::try_from(encoded.len()).unwrap());
    profiles[5].pcm_channels = PcmChannelLimit::new(0);
    profiles[6].pcm_sample_rate = PcmSampleRateLimit::new(1);
    for (index, limits) in profiles.into_iter().enumerate() {
        assert!(package.encode(limits).is_err(), "encode {index}");
        let loaded = DecodedPackage::decode(&encoded, limits)
            .and_then(|decoded| decoded.validate(package.assets().clone()));
        assert!(loaded.is_err(), "decode/validate {index}");
    }
    let mut invalid: Value = serde_json::from_str(&encoded).unwrap();
    invalid["body"] = json!(false);
    assert!(matches!(
        DecodedPackage::decode(&invalid.to_string(), profiles[3]),
        Err(PackageFormatError::Format(FormatError::AssetRead(_)))
    ));
}

#[test]
fn consistently_declared_and_supplied_unreferenced_assets_still_refuse_at_body_admission() {
    use perty_project::standalone::PackageValidationError;
    let mut envelope = encoded();
    let mut assets = fixture::source_with_assets().1;
    let extra = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"unreferenced source bytes".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let id = extra.id();
    let digest = id.to_string();
    envelope["assets"].as_array_mut().unwrap().push(json!({
        "id": id,
        "path": format!("assets/{}.bin", &digest[7..]),
        "byte_length": extra.bytes().len(),
        "encoding": extra.encoding(),
    }));
    envelope["assets"]
        .as_array_mut()
        .unwrap()
        .sort_by(|left, right| {
            left["id"]
                .as_str()
                .unwrap()
                .cmp(right["id"].as_str().unwrap())
        });
    let _id = assets.insert(extra).unwrap();
    let decoded = DecodedPackage::decode(&envelope.to_string(), FormatReadLimits::DEFAULT).unwrap();
    assert_eq!(decoded.asset_records().len(), 2);
    assert!(
        matches!(decoded.validate(assets), Err(PackageFormatError::Body(PackageValidationError::UnexpectedAsset(actual))) if actual == id)
    );
}

#[test]
fn semantic_digest_has_a_kind_version_domain_and_tracks_authored_changes() {
    use sha2::{Digest, Sha256};
    for package in packages() {
        let (kind, body) = match &package {
            ValidatedPackage::Preset(preset) => (
                b"pertylizer-preset".as_slice(),
                serde_json::to_vec(preset.body()).unwrap(),
            ),
            ValidatedPackage::Template(template) => (
                b"pertylizer-template".as_slice(),
                serde_json::to_vec(template.body()).unwrap(),
            ),
        };
        let mut expected = Sha256::new();
        expected.update(b"pertylizer-standalone-semantic\0");
        expected.update(kind);
        expected.update([0]);
        expected.update(1_u64.to_le_bytes());
        expected.update(&body);
        assert_eq!(
            package.semantic_digest().unwrap().bytes(),
            <[u8; 32]>::from(expected.finalize())
        );
        assert_ne!(
            package.semantic_digest().unwrap().bytes(),
            <[u8; 32]>::from(Sha256::digest(&body))
        );
    }
    let original = packages().into_iter().nth(1).unwrap();
    let mut changed = fixture::template();
    changed.metadata.author_text = None;
    let changed = ValidatedPackage::Template(Box::new(
        changed.validate(fixture::source_with_assets().1).unwrap(),
    ));
    assert_ne!(
        original.semantic_digest().unwrap(),
        changed.semantic_digest().unwrap()
    );
}

use super::{
    ArchiveError, ArchiveLimits,
    codec::{self, DecodedArchive},
    directory, member,
};
use crate::{
    assets::CanonicalAssets,
    document::ProjectDocument,
    format::{ArchiveEntryLimit, ByteLength, LegacyProjectVersion, SemanticProjectDigest},
};
use std::{
    cell::Cell,
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
};
use zip::{CompressionMethod, write::SimpleFileOptions};

use crate::{
    canonical_test_fixture as canonical_fixture, sample_test_fixture as sample_map_fixture,
};

mod containers;
use containers::*;
mod quotas;
use quotas::*;
mod source_members;
mod zip64;

fn fixture(sample: bool) -> (ProjectDocument, CanonicalAssets) {
    let (mut candidate, assets) = if sample {
        sample_map_fixture::fixture()
    } else {
        canonical_fixture::fixture()
    };
    candidate.default_glide =
        crate::values::GlideTime::try_from(perty_core::Seconds::new(0.1).unwrap()).unwrap();
    (candidate.validate(&assets).unwrap(), assets)
}
fn encoded(sample: bool) -> Vec<u8> {
    let (document, assets) = fixture(sample);
    let mut writer = Cursor::new(Vec::new());
    codec::encode(
        &mut writer,
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT,
    )
    .unwrap();
    writer.into_inner()
}
fn zip_entries(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes, method) in entries {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(*method),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn native_asset_free_and_sample_packages_round_trip_canonical_source_and_digest() {
    for sample in [false, true] {
        let (expected, originals) = fixture(sample);
        let bytes = encoded(sample);
        let result = codec::decode(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
        let DecodedArchive::Native {
            document, assets, ..
        } = result
        else {
            panic!("expected native package")
        };
        assert_eq!(*document, expected);
        assert_eq!(
            SemanticProjectDigest::of(&document).unwrap(),
            SemanticProjectDigest::of(&expected).unwrap()
        );
        for original in originals.iter() {
            assert_eq!(
                assets
                    .get(original.id(), original.encoding())
                    .unwrap()
                    .bytes(),
                original.bytes()
            );
        }
        let mut directory =
            directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
        directory.validate_native(&mut Cursor::new(&bytes)).unwrap();
        let names: Vec<_> = directory
            .entries
            .iter()
            .map(|entry| entry.name.as_slice())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
        for entry in directory.entries {
            assert_eq!(entry.method, 8);
        }
        let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert!(zip.comment().is_empty());
        for index in 0..zip.len() {
            let file = zip.by_index(index).unwrap();
            assert_eq!(file.last_modified(), Some(zip::DateTime::default()));
            assert!(file.comment().is_empty());
            assert_eq!(file.unix_mode().unwrap() & 0o7777, 0);
        }
    }
}

#[test]
fn native_raw_json_stored_members_unknown_members_and_missing_assets_refuse() {
    let (document, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    assert!(matches!(
        codec::decode(&mut Cursor::new(json.as_bytes()), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure(_))
    ));
    let stored = zip_entries(&[("project.json", json.as_bytes(), CompressionMethod::Stored)]);
    assert!(matches!(
        codec::decode(&mut Cursor::new(stored), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Member(_))
    ));
    let extra = zip_entries(&[
        ("project.json", json.as_bytes(), CompressionMethod::Deflated),
        ("extra.bin", b"x", CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        codec::decode(&mut Cursor::new(extra), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Member(name)) if name == "extra.bin"
    ));
    let (document, assets) = fixture(true);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let missing = zip_entries(&[("project.json", json.as_bytes(), CompressionMethod::Deflated)]);
    let declared =
        crate::format::DecodedEnvelope::decode(&json, ArchiveLimits::DEFAULT.format).unwrap();
    let expected = declared.asset_records()[0].path().as_str();
    let failure = codec::decode(&mut Cursor::new(missing), ArchiveLimits::DEFAULT)
        .err()
        .unwrap();
    assert!(failure.to_string().contains(expected));
    assert!(matches!(failure, ArchiveError::Missing(name) if name == expected));
}

#[test]
fn missing_and_undeclared_members_are_named_before_any_asset_decode_in_either_file_order() {
    use crate::{
        assets::{AssetEncoding, CanonicalAsset},
        format::{DecodedEnvelope, encode_envelope},
        sampling::{SampleAsset, SampleSource, SamplingData},
    };
    let (mut candidate, mut assets) = sample_map_fixture::fixture();
    let original = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"original".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let sample = &candidate.sampling.samples()[0];
    let sample = SampleAsset::new(
        sample.id(),
        sample.name().into(),
        sample.description().into(),
        sample.pcm(),
        sample.defaults(),
        SampleSource::new(sample.source().origin().clone(), Some(original)),
    );
    candidate.sampling =
        SamplingData::new(vec![sample], candidate.sampling.maps().to_vec()).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let json = encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let envelope = DecodedEnvelope::decode(&json, ArchiveLimits::DEFAULT.format).unwrap();
    assert_eq!(envelope.asset_records().len(), 2);
    let first = &envelope.asset_records()[0];
    let second = &envelope.asset_records()[1];
    let mut corrupt = assets
        .get(first.id(), first.encoding())
        .unwrap()
        .bytes()
        .to_vec();
    *corrupt.last_mut().unwrap() ^= 1;
    let other = assets.get(second.id(), second.encoding()).unwrap().bytes();
    for reversed in [false, true] {
        for extra in [false, true] {
            let mut entries = vec![
                ("project.json", json.as_bytes(), CompressionMethod::Deflated),
                (
                    first.path().as_str(),
                    corrupt.as_slice(),
                    CompressionMethod::Deflated,
                ),
            ];
            if extra {
                // Equal counts still hide the second declared member: its
                // name, rather than this replacement, must explain the refusal.
                entries.push(("extra.bin", b"extra", CompressionMethod::Deflated));
            }
            if reversed {
                entries.reverse();
            }
            let failure = codec::decode(
                &mut Cursor::new(zip_entries(&entries)),
                ArchiveLimits::DEFAULT,
            )
            .err()
            .unwrap();
            assert!(failure.to_string().contains(second.path().as_str()));
            assert!(
                matches!(failure, ArchiveError::Missing(name) if name == second.path().as_str())
            );
        }
        let mut entries = vec![
            ("project.json", json.as_bytes(), CompressionMethod::Deflated),
            (
                first.path().as_str(),
                corrupt.as_slice(),
                CompressionMethod::Deflated,
            ),
            (second.path().as_str(), other, CompressionMethod::Deflated),
            ("extra.bin", b"extra", CompressionMethod::Deflated),
        ];
        if reversed {
            entries.reverse();
        }
        assert!(matches!(
            codec::decode(&mut Cursor::new(zip_entries(&entries)), ArchiveLimits::DEFAULT),
            Err(ArchiveError::Member(name)) if name == "extra.bin"
        ));
    }
}

#[test]
fn native_reference_validation_runs_before_returning_a_document() {
    let (document, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value["document"]["default_tuning"] = serde_json::json!("999999");
    let text = value.to_string();
    let bytes = zip_entries(&[("project.json", text.as_bytes(), CompressionMethod::Deflated)]);
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Format(crate::format::FormatError::Document(
            _
        )))
    ));
}

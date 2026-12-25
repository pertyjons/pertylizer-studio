//! V1 source members and dispatch.
use super::*;

#[test]
fn legacy_json_and_zip_dispatch_before_native_closed_member_checks() {
    for version in ["1.0", "1.1"] {
        let json = format!("{{\"file_type\":\"project\",\"version\":\"{version}\",\"song\":{{}}}}");
        let bytes = zip_entries(&[
            ("project.json", json.as_bytes(), CompressionMethod::Stored),
            (
                "legacy-only-metadata.json",
                b"{}",
                CompressionMethod::Stored,
            ),
        ]);
        for source in [json.as_bytes(), bytes.as_slice()] {
            let result = codec::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap();
            let DecodedArchive::Legacy {
                version: found,
                project_json,
            } = result
            else {
                panic!("expected converter dispatch")
            };
            assert_eq!(
                found,
                if version == "1.0" {
                    LegacyProjectVersion::V1_0
                } else {
                    LegacyProjectVersion::V1_1
                }
            );
            assert_eq!(project_json, json);
        }
    }
}

#[test]
fn fragmented_archive_reads_do_not_change_container_dispatch() {
    let bytes = encoded(true);
    let reads = Cell::new(0);
    let mut reader = Counted {
        cursor: Cursor::new(&bytes),
        reads: &reads,
        chunk: 1,
    };
    assert!(matches!(
        codec::decode(&mut reader, ArchiveLimits::DEFAULT),
        Ok(DecodedArchive::Native { .. })
    ));
}

#[test]
fn bundled_v1_zip_selects_the_converter_without_native_member_rejection() {
    let bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/data/echoing-legacy-bundle.ptz.zip"
    ));
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes.as_slice()), ArchiveLimits::DEFAULT),
        Ok(DecodedArchive::Legacy { .. })
    ));
}

#[test]
fn aes_method_in_an_extra_v1_member_cannot_trigger_a_different_fallback_root() {
    let earlier_json = br#"{"file_type":"project","version":"1.0","song":{"name":"earlier"}}"#;
    let later_json = br#"{"file_type":"project","version":"1.0","song":{"name":"later"}}"#;
    let earlier = zip_entries(&[("project.json", earlier_json, CompressionMethod::Stored)]);
    let mut bytes = zip_entries(&[
        ("embedded.zip", &earlier, CompressionMethod::Stored),
        ("project.json", later_json, CompressionMethod::Stored),
        ("aes.bin", b"x", CompressionMethod::Stored),
    ]);
    let directory = directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
    let entry = directory
        .entries
        .iter()
        .find(|entry| entry.name == b"aes.bin")
        .unwrap();
    let local = usize::try_from(entry.local.get()).unwrap();
    bytes[local + 8..local + 10].copy_from_slice(&99_u16.to_le_bytes());
    let central = bytes
        .windows(4)
        .enumerate()
        .find_map(|(at, magic)| {
            (magic == b"PK\x01\x02" && bytes.get(at + 46..at + 53) == Some(b"aes.bin"))
                .then_some(at)
        })
        .unwrap();
    bytes[central + 10..central + 12].copy_from_slice(&99_u16.to_le_bytes());
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure("unsupported AES member method"))
    ));
}

#[test]
fn source_members_preserve_directory_order_and_refuse_corrupt_supporting_data() {
    let source = zip_entries(&[
        ("project.json", b"{}", CompressionMethod::Stored),
        ("sample.wav", b"data", CompressionMethod::Stored),
    ]);
    let footer = source.len() - 22;
    let central = usize::try_from(directory::u32_at(&source, footer + 16).unwrap()).unwrap();
    // Swap only the central records. Physical payload offsets remain unchanged.
    let mut reversed = source.clone();
    let first_len = 46
        + "project.json".len()
        + usize::from(directory::u16_at(&source, central + 30).unwrap())
        + usize::from(directory::u16_at(&source, central + 32).unwrap());
    reversed[central..footer].rotate_left(first_len);
    let mut entries =
        super::super::SourceArchiveMembers::open(Cursor::new(&reversed), ArchiveLimits::DEFAULT)
            .unwrap();
    assert_eq!(entries.remaining().get(), 2);
    let sample = entries.next().unwrap().unwrap();
    assert_eq!(sample.name(), "sample.wav");
    assert_eq!(sample.payload(), b"data");
    assert_eq!(entries.next().unwrap().unwrap().name(), "project.json");
    assert!(entries.next().is_none());

    let offset = reversed
        .windows(4)
        .position(|bytes| bytes == b"data")
        .unwrap();
    reversed[offset] ^= 1;
    let mut entries =
        super::super::SourceArchiveMembers::open(Cursor::new(&reversed), ArchiveLimits::DEFAULT)
            .unwrap();
    assert!(entries.next().unwrap().is_err());
    assert!(entries.next().is_none());
}

#[test]
fn source_member_legacy_name_requires_an_unambiguous_encoding() {
    let name = "räv.wav";
    for (has_unicode_override, mut bytes) in [
        (true, unicode_zip(name, name, b"wave")),
        (
            false,
            zip_entries(&[(name, b"wave", CompressionMethod::Stored)]),
        ),
    ] {
        let footer = bytes.len() - 22;
        let central = usize::try_from(directory::u32_at(&bytes, footer + 16).unwrap()).unwrap();
        for flags_at in [6, central + 8] {
            let flags = directory::u16_at(&bytes, flags_at).unwrap() & !0x0800;
            bytes[flags_at..flags_at + 2].copy_from_slice(&flags.to_le_bytes());
        }
        let mut members =
            super::super::SourceArchiveMembers::open(Cursor::new(&bytes), ArchiveLimits::DEFAULT)
                .unwrap();
        let member = members.next().unwrap();
        if has_unicode_override {
            assert_eq!(member.unwrap().name(), name);
        } else {
            assert!(matches!(
                member,
                Err(ArchiveError::Structure(
                    "unsupported legacy ZIP name encoding"
                ))
            ));
        }
    }
}

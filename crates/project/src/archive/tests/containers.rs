//! Names, directories and compressed ranges.
use super::*;

#[test]
fn mismatched_local_names_offsets_trailing_bytes_and_crc_refuse() {
    let original = encoded(false);
    let mut bytes = original.clone();
    bytes[30] ^= 1;
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure(_))
    ));
    let mut bytes = original.clone();
    bytes.push(0);
    assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
    let directory_at = original
        .windows(4)
        .position(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    let mut bytes = original.clone();
    bytes[directory_at + 42..directory_at + 46].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
    let mut bytes = original;
    bytes[14..18].copy_from_slice(&0_u32.to_le_bytes());
    bytes[directory_at + 16..directory_at + 20].copy_from_slice(&0_u32.to_le_bytes());
    assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
}

#[test]
fn native_unsafe_paths_symlinks_directories_and_encryption_refuse() {
    let (document, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    for name in [
        "../escape",
        "/absolute",
        "a\\b",
        "assets/../x",
        "dir/",
        "C:/file",
        "a//b",
    ] {
        let bytes = zip_entries(&[
            ("project.json", json.as_bytes(), CompressionMethod::Deflated),
            (name, b"x", CompressionMethod::Deflated),
        ]);
        assert!(matches!(
            codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
            Err(ArchiveError::Member(_))
        ));
    }
    let original = encoded(false);
    let central = original
        .windows(4)
        .position(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    let mut bytes = original.clone();
    bytes[central + 4..central + 6].copy_from_slice(&0x0314_u16.to_le_bytes());
    bytes[central + 38..central + 42].copy_from_slice(&(0o120_777_u32 << 16).to_le_bytes());
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Member(_))
    ));
    let mut bytes = original;
    bytes[6..8].copy_from_slice(&1_u16.to_le_bytes());
    bytes[central + 8..central + 10].copy_from_slice(&1_u16.to_le_bytes());
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Member(_))
    ));
}

#[test]
fn duplicate_directory_names_and_undeclared_local_files_refuse() {
    let (document, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let mut bytes = zip_entries(&[
        ("project.json", json.as_bytes(), CompressionMethod::Deflated),
        ("same.txt", b"a", CompressionMethod::Deflated),
        ("diff.txt", b"b", CompressionMethod::Deflated),
    ]);
    for at in 0..bytes.len() - 7 {
        if bytes.get(at..at + 8) == Some(b"diff.txt") {
            bytes[at..at + 8].copy_from_slice(b"same.txt");
        }
    }
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure("duplicate member name"))
    ));

    let mut bytes = zip_entries(&[
        ("hidden.bin", b"hidden", CompressionMethod::Deflated),
        ("project.json", json.as_bytes(), CompressionMethod::Deflated),
    ]);
    let footer = bytes.len() - 22;
    let central = usize::try_from(directory::u32_at(&bytes, footer + 16).unwrap()).unwrap();
    let removed = 46
        + usize::from(directory::u16_at(&bytes, central + 28).unwrap())
        + usize::from(directory::u16_at(&bytes, central + 30).unwrap())
        + usize::from(directory::u16_at(&bytes, central + 32).unwrap());
    let size = directory::u32_at(&bytes, footer + 12).unwrap() - u32::try_from(removed).unwrap();
    bytes.drain(central..central + removed);
    let footer = bytes.len() - 22;
    bytes[footer + 8..footer + 10].copy_from_slice(&1_u16.to_le_bytes());
    bytes[footer + 10..footer + 12].copy_from_slice(&1_u16.to_le_bytes());
    bytes[footer + 12..footer + 16].copy_from_slice(&size.to_le_bytes());
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure(
            "overlapping or undeclared local member"
        ))
    ));
}

#[test]
fn forged_directory_counts_and_multipart_footers_refuse() {
    let original = encoded(false);
    for count in [0_u16, 2, u16::MAX] {
        let mut bytes = original.clone();
        let footer = bytes.len() - 22;
        bytes[footer + 8..footer + 10].copy_from_slice(&count.to_le_bytes());
        bytes[footer + 10..footer + 12].copy_from_slice(&count.to_le_bytes());
        assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
    }
    let mut bytes = original;
    let footer = bytes.len() - 22;
    bytes[footer + 4..footer + 6].copy_from_slice(&1_u16.to_le_bytes());
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure("multipart archive"))
    ));
}

#[test]
fn undeclared_overlapping_compressed_ranges_refuse_after_dispatch() {
    let (document, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let mut bytes = zip_entries(&[
        ("first", b"x", CompressionMethod::Deflated),
        ("project.json", json.as_bytes(), CompressionMethod::Deflated),
    ]);
    let directory = directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
    let root = directory.document("project.json").unwrap();
    let central = usize::try_from(root.data.get() + root.compressed.get()).unwrap();
    let first = &directory.entries[0];
    let overlapping = root.local.get() + 1 - first.data.get();
    let size = u32::try_from(overlapping).unwrap();
    bytes[18..22].copy_from_slice(&size.to_le_bytes());
    bytes[central + 20..central + 24].copy_from_slice(&size.to_le_bytes());
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::Structure("overlapping compressed members"))
    ));
}

#[test]
fn compressed_tail_and_truncated_stream_refuse_even_with_matching_decoded_crc() {
    let original = encoded(false);
    let directory = directory::read(&mut Cursor::new(&original), ArchiveLimits::DEFAULT).unwrap();
    let entry = directory.document("project.json").unwrap();
    let data = usize::try_from(entry.data.get()).unwrap();
    let end = usize::try_from(entry.data.get() + entry.compressed.get()).unwrap();
    for tail in [vec![0], vec![0; 9000]] {
        let mut bytes = original.clone();
        bytes.splice(end..end, tail.iter().copied());
        let mut entry_directory =
            directory::read(&mut Cursor::new(&original), ArchiveLimits::DEFAULT).unwrap();
        let entry = &mut entry_directory.entries[0];
        entry.compressed =
            ByteLength::new(entry.compressed.get() + u64::try_from(tail.len()).unwrap());
        let result = member::decode(&mut Cursor::new(bytes), entry, |reader| {
            let mut decoded = Vec::new();
            reader.read_to_end(&mut decoded)?;
            Ok(decoded)
        });
        assert!(result.is_err());
    }
    // Clip a genuine stream before its final byte. Keep the decoded size and
    // CRC from the complete stream, while bounding the compressed input to the
    // actual truncated span: the decoder must require StreamEnd, not just EOF.
    let mut truncated_directory =
        directory::read(&mut Cursor::new(&original), ArchiveLimits::DEFAULT).unwrap();
    let truncated = &mut truncated_directory.entries[0];
    truncated.compressed = ByteLength::new(truncated.compressed.get() - 1);
    assert!(
        member::decode(
            &mut Cursor::new(&original[..end - 1]),
            truncated,
            |reader| {
                io::copy(reader, &mut io::sink())?;
                Ok(())
            }
        )
        .is_err()
    );
    assert!(data < end - 1);
}

#[test]
fn native_container_rejects_a_declared_compressed_tail() {
    let (document, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let mut bytes = zip_entries(&[("project.json", json.as_bytes(), CompressionMethod::Deflated)]);
    let footer = bytes.len() - 22;
    let central = usize::try_from(directory::u32_at(&bytes, footer + 16).unwrap()).unwrap();
    let compressed = directory::u32_at(&bytes, central + 20).unwrap();
    bytes[18..22].copy_from_slice(&(compressed + 1).to_le_bytes());
    bytes[central + 20..central + 24].copy_from_slice(&(compressed + 1).to_le_bytes());
    bytes.splice(central..central, [0]);
    let footer = bytes.len() - 22;
    bytes[footer + 16..footer + 20]
        .copy_from_slice(&u32::try_from(central + 1).unwrap().to_le_bytes());
    // Directory closure, decoded size and CRC are otherwise all consistent.
    let mut directory = directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
    directory.validate_native(&mut Cursor::new(&bytes)).unwrap();
    assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
}

pub(super) fn zip_with_extra(raw: &str, json: &[u8], kind: u16, value: &[u8]) -> Vec<u8> {
    // Inject after writing: ZipWriter parses Unicode extras before assigning its
    // raw filename, so it cannot construct this adversarial reader fixture.
    let mut bytes = zip_entries(&[(raw, json, CompressionMethod::Deflated)]);
    let footer = bytes.len() - 22;
    let central = usize::try_from(directory::u32_at(&bytes, footer + 16).unwrap()).unwrap();
    let mut extra = Vec::new();
    extra.extend_from_slice(&kind.to_le_bytes());
    extra.extend_from_slice(&u16::try_from(value.len()).unwrap().to_le_bytes());
    extra.extend_from_slice(value);
    let central_extra = central + 46 + raw.len();
    bytes.splice(central_extra..central_extra, extra.iter().copied());
    bytes[central + 30..central + 32]
        .copy_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
    let local_extra = 30 + raw.len();
    bytes.splice(local_extra..local_extra, extra.iter().copied());
    bytes[28..30].copy_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
    let footer = bytes.len() - 22;
    let size = directory::u32_at(&bytes, footer + 12).unwrap();
    bytes[footer + 12..footer + 16]
        .copy_from_slice(&(size + u32::try_from(extra.len()).unwrap()).to_le_bytes());
    bytes[footer + 16..footer + 20]
        .copy_from_slice(&u32::try_from(central + extra.len()).unwrap().to_le_bytes());
    bytes
}

pub(super) fn unicode_zip(raw: &str, effective: &str, json: &[u8]) -> Vec<u8> {
    let mut value = vec![1];
    value.extend_from_slice(&crc32fast::hash(raw.as_bytes()).to_le_bytes());
    value.extend_from_slice(effective.as_bytes());
    zip_with_extra(raw, json, 0x7075, &value)
}

#[test]
fn unicode_path_dispatch_matches_pinned_reader_and_native_aliases_refuse() {
    let legacy = br#"{"file_type":"project","version":"1.0","song":{}}"#;
    let bytes = unicode_zip("source.json", "project.json", legacy);
    let mut pinned = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut expected = String::new();
    pinned
        .by_name("project.json")
        .unwrap()
        .read_to_string(&mut expected)
        .unwrap();
    let DecodedArchive::Legacy { project_json, .. } =
        codec::decode(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected legacy dispatch")
    };
    assert_eq!(project_json, expected);
    let hidden = unicode_zip("project.json", "other.json", legacy);
    assert!(codec::decode(&mut Cursor::new(hidden), ArchiveLimits::DEFAULT).is_err());
    let (document, assets) = fixture(false);
    let native = crate::format::encode_envelope(
        &document,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    for (raw, effective) in [
        ("source.json", "project.json"),
        ("project.json", "../project.json"),
    ] {
        let bytes = unicode_zip(raw, effective, native.as_bytes());
        assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
    }
}

#[test]
fn misleading_footer_comments_and_semantic_extra_fields_refuse() {
    let json = br#"{"file_type":"project","version":"1.0","song":{}}"#;
    let mut bytes = zip_entries(&[("project.json", json, CompressionMethod::Deflated)]);
    let end = bytes.len();
    bytes[end - 2..].copy_from_slice(&23_u16.to_le_bytes());
    bytes.extend_from_slice(b"PK\x05\x06");
    bytes.extend_from_slice(&[0; 18]);
    bytes.push(0);
    assert_eq!(zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().len(), 0);
    assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
    for (kind, value) in [
        (0x000a, vec![0; 31]),
        (0x5455, vec![1]),
        (0x6375, vec![1, 0, 0, 0, 0]),
        (0x9901, vec![0; 7]),
    ] {
        let bytes = zip_with_extra("project.json", json, kind, &value);
        assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
    }
    let mut ntfs = vec![0; 32];
    ntfs[4..6].copy_from_slice(&1_u16.to_le_bytes());
    ntfs[6..8].copy_from_slice(&24_u16.to_le_bytes());
    for (kind, value) in [(0x000a, ntfs), (0x5455, vec![1, 0, 0, 0, 0])] {
        let bytes = zip_with_extra("project.json", json, kind, &value);
        let mut v1 = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut selected = Vec::new();
        v1.by_name("project.json")
            .unwrap()
            .read_to_end(&mut selected)
            .unwrap();
        assert_eq!(selected, json);
        assert!(matches!(
            codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
            Ok(DecodedArchive::Legacy { .. })
        ));
    }
}

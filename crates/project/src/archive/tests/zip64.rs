//! Zip64 records and data descriptors.
use super::*;

fn descriptor_fixture(wide: bool, signature: bool) -> Vec<u8> {
    let mut bytes = encoded(false);
    let directory = directory::read(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
    let entry = directory.document("project.json").unwrap();
    let central = usize::try_from(entry.data.get() + entry.compressed.get()).unwrap();
    let crc = entry.crc;
    let compressed = entry.compressed.get();
    let decoded = entry.decoded.get();
    bytes[6..8].copy_from_slice(&8_u16.to_le_bytes());
    bytes[14..26].fill(0);
    bytes[central + 8..central + 10].copy_from_slice(&8_u16.to_le_bytes());
    if wide {
        bytes[4..6].copy_from_slice(&45_u16.to_le_bytes());
        bytes[central + 6..central + 8].copy_from_slice(&45_u16.to_le_bytes());
    }
    let mut descriptor = Vec::new();
    if signature {
        descriptor.extend_from_slice(b"PK\x07\x08");
    }
    descriptor.extend_from_slice(&crc.to_le_bytes());
    if wide {
        descriptor.extend_from_slice(&compressed.to_le_bytes());
        descriptor.extend_from_slice(&decoded.to_le_bytes());
    } else {
        descriptor.extend_from_slice(&u32::try_from(compressed).unwrap().to_le_bytes());
        descriptor.extend_from_slice(&u32::try_from(decoded).unwrap().to_le_bytes());
    }
    let added = descriptor.len();
    bytes.splice(central..central, descriptor);
    let footer = bytes.len() - 22;
    bytes[footer + 16..footer + 20]
        .copy_from_slice(&u32::try_from(central + added).unwrap().to_le_bytes());
    bytes
}

fn zip64_footer_fixture() -> Vec<u8> {
    let mut bytes = encoded(false);
    let footer = bytes.split_off(bytes.len() - 22);
    let size = u64::from(directory::u32_at(&footer, 12).unwrap());
    let start = u64::from(directory::u32_at(&footer, 16).unwrap());
    let offset = u64::try_from(bytes.len()).unwrap();
    let mut extended = Vec::new();
    extended.extend_from_slice(b"PK\x06\x06");
    extended.extend_from_slice(&44_u64.to_le_bytes());
    extended.extend_from_slice(&45_u16.to_le_bytes());
    extended.extend_from_slice(&45_u16.to_le_bytes());
    extended.extend_from_slice(&0_u32.to_le_bytes());
    extended.extend_from_slice(&0_u32.to_le_bytes());
    extended.extend_from_slice(&1_u64.to_le_bytes());
    extended.extend_from_slice(&1_u64.to_le_bytes());
    extended.extend_from_slice(&size.to_le_bytes());
    extended.extend_from_slice(&start.to_le_bytes());
    extended.extend_from_slice(b"PK\x06\x07");
    extended.extend_from_slice(&0_u32.to_le_bytes());
    extended.extend_from_slice(&offset.to_le_bytes());
    extended.extend_from_slice(&1_u32.to_le_bytes());
    let mut footer = footer;
    footer[8..12].fill(0xff);
    footer[12..20].fill(0xff);
    bytes.extend(extended);
    bytes.extend(footer);
    bytes
}

#[test]
fn signed_unsigned_and_zip64_data_descriptors_preserve_the_native_document() {
    let (expected, _) = fixture(false);
    for wide in [false, true] {
        for signature in [false, true] {
            let bytes = descriptor_fixture(wide, signature);
            let result = codec::decode(&mut Cursor::new(&bytes), ArchiveLimits::DEFAULT).unwrap();
            let DecodedArchive::Native { document, .. } = result else {
                panic!("expected native descriptor package")
            };
            assert_eq!(*document, expected);
            let mut damaged = bytes;
            let dir = directory::read(&mut Cursor::new(&damaged), ArchiveLimits::DEFAULT).unwrap();
            let entry = dir.document("project.json").unwrap();
            let at = usize::try_from(entry.data.get() + entry.compressed.get()).unwrap();
            damaged[at + if signature { 4 } else { 0 }] ^= 1;
            assert!(matches!(
                codec::decode(&mut Cursor::new(damaged), ArchiveLimits::DEFAULT),
                Err(ArchiveError::Structure(_))
            ));
        }
    }
}

#[test]
fn zip64_local_fields_and_footer_are_bounded_and_round_trip() {
    let (expected, assets) = fixture(false);
    let json = crate::format::encode_envelope(
        &expected,
        &assets,
        crate::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT.format,
    )
    .unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "project.json",
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(true),
    )
    .unwrap();
    zip.write_all(json.as_bytes()).unwrap();
    let local = zip.finish().unwrap().into_inner();
    for bytes in [local, zip64_footer_fixture()] {
        let result = codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).unwrap();
        let DecodedArchive::Native { document, .. } = result else {
            panic!("expected native ZIP64 package")
        };
        assert_eq!(*document, expected);
    }
    let mut bytes = zip64_footer_fixture();
    let at = bytes
        .windows(4)
        .position(|bytes| bytes == b"PK\x06\x06")
        .unwrap();
    bytes[at + 24..at + 40].fill(0xff);
    assert!(matches!(
        codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT),
        Err(ArchiveError::EntryLimit)
    ));
    let mut bytes = zip64_footer_fixture();
    bytes[at + 48..at + 56].fill(0xff);
    assert!(codec::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).is_err());
}

#[test]
fn full_zip64_overrides_must_agree_with_zip32_member_values() {
    let json = br#"{"file_type":"project","version":"1.0","song":{}}"#;
    let original = zip_entries(&[("project.json", json, CompressionMethod::Deflated)]);
    let directory = directory::read(&mut Cursor::new(&original), ArchiveLimits::DEFAULT).unwrap();
    let entry = directory.document("project.json").unwrap();
    let mut value = Vec::new();
    value.extend_from_slice(&entry.decoded.get().to_le_bytes());
    value.extend_from_slice(&entry.compressed.get().to_le_bytes());
    value.extend_from_slice(&0_u64.to_le_bytes());
    let valid = zip_with_extra("project.json", json, 1, &value);
    assert!(matches!(
        codec::decode(&mut Cursor::new(valid), ArchiveLimits::DEFAULT),
        Ok(DecodedArchive::Legacy { .. })
    ));
    for at in [0, 8, 16] {
        let mut changed = value.clone();
        changed[at] ^= 1;
        let invalid = zip_with_extra("project.json", json, 1, &changed);
        assert!(codec::decode(&mut Cursor::new(invalid), ArchiveLimits::DEFAULT).is_err());
    }
}

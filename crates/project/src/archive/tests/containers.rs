//! Damaged and misleading native containers.
use super::*;

fn position(bytes: &[u8], signature: &[u8]) -> usize {
    bytes
        .windows(signature.len())
        .position(|window| window == signature)
        .unwrap()
}

#[test]
fn every_truncated_and_every_damaged_payload_refuses() {
    let original = encoded(false);
    for length in [0, 3, 4, 30, original.len() / 2, original.len() - 1] {
        assert!(decode(&original[..length]).is_err());
    }
    let central = position(&original, b"PK\x01\x02");
    for at in [central / 2, central - 1] {
        let mut bytes = original.clone();
        bytes[at] ^= 1;
        assert!(decode(&bytes).is_err());
    }
    // A wrong checksum that both headers agree on.
    let mut bytes = original;
    bytes[14..18].fill(0);
    bytes[central + 16..central + 20].fill(0);
    assert!(decode(&bytes).is_err());
}

#[test]
fn disagreeing_repeated_and_hidden_members_refuse() {
    let mut bytes = encoded(false);
    bytes[30] ^= 1;
    assert!(matches!(decode(&bytes), Err(ArchiveError::Zip(_))));

    let json = project_json();
    let mut bytes = zip_entries(&[
        ("project.json", json.as_bytes(), CompressionMethod::Deflated),
        ("same.txt", b"a", CompressionMethod::Deflated),
        ("diff.txt", b"b", CompressionMethod::Deflated),
    ]);
    for at in 0..bytes.len() - 7 {
        if bytes[at..].starts_with(b"diff.txt") {
            bytes[at..at + 8].copy_from_slice(b"same.txt");
        }
    }
    assert!(matches!(decode(&bytes), Err(ArchiveError::Zip(_))));
    // A save reads only this before it replaces the file.
    let publication =
        codec::read_publication(&mut std::io::Cursor::new(&bytes), ArchiveLimits::DEFAULT);
    assert!(matches!(publication, Err(ArchiveError::Zip(_))));

    // Take the first member out of the directory, but leave its data.
    let mut bytes = zip_entries(&[
        ("hidden.bin", b"hidden", CompressionMethod::Deflated),
        ("project.json", json.as_bytes(), CompressionMethod::Deflated),
    ]);
    let central = position(&bytes, b"PK\x01\x02");
    let removed = position(&bytes[central + 4..], b"PK\x01\x02") + 4;
    bytes.drain(central..central + removed);
    let footer = bytes.len() - 22;
    let size = u32::try_from(footer - central).unwrap();
    bytes[footer + 8..footer + 10].copy_from_slice(&1_u16.to_le_bytes());
    bytes[footer + 10..footer + 12].copy_from_slice(&1_u16.to_le_bytes());
    bytes[footer + 12..footer + 16].copy_from_slice(&size.to_le_bytes());
    assert!(matches!(decode(&bytes), Err(ArchiveError::Zip(_))));
}

#[test]
fn undeclared_paths_and_encrypted_members_refuse() {
    let json = project_json();
    for name in ["../escape", "/absolute", "a\\b", "dir/", "C:/file"] {
        let bytes = zip_entries(&[
            ("project.json", json.as_bytes(), CompressionMethod::Deflated),
            (name, b"", CompressionMethod::Deflated),
        ]);
        assert!(matches!(decode(&bytes), Err(ArchiveError::Member(_))));
    }
    let mut bytes = encoded(false);
    let central = position(&bytes, b"PK\x01\x02");
    bytes[6] |= 1;
    bytes[central + 8] |= 1;
    assert!(matches!(decode(&bytes), Err(ArchiveError::Zip(_))));
}

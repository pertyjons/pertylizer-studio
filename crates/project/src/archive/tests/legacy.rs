//! V1 sources, which only choose the converter.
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

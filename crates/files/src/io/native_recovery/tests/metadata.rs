//! Closed metadata schemas, versions and limits.
use super::*;

#[test]
fn closed_head_schema_rejects_unknown_missing_and_invalid_fields() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let initial = store.observe(&claim).unwrap();
    let value = serde_json::to_value(&initial.0).unwrap();
    for field in ["format", "version", "cache", "line", "order", "body"] {
        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Head>(missing).is_err(), "{field}");
    }
    let mut unknown = value.clone();
    unknown["typo"] = true.into();
    assert!(serde_json::from_value::<Head>(unknown).is_err());
    let mut wrong_version = initial.0.clone();
    wrong_version.version = 2;
    assert!(matches!(
        wrong_version.validate(store.generation, claim.line),
        Err(RecoveryError::UnsupportedHead)
    ));
    let mut invalid = value;
    invalid["order"] = (-1).into();
    assert!(serde_json::from_value::<Head>(invalid).is_err());
}

fn read_metadata_bytes<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    format: &str,
) -> Result<T, RecoveryError> {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(bytes).unwrap();
    read_json(&mut file, format)
}

fn assert_closed_metadata<T: serde::de::DeserializeOwned>(
    value: &serde_json::Value,
    format: &str,
    object_path: &[&str],
) {
    let bytes = serde_json::to_vec(value).unwrap();
    assert!(read_metadata_bytes::<T>(&bytes, format).is_ok());
    let mut extra = value.clone();
    let mut object = &mut extra;
    for key in object_path {
        object = &mut object[*key];
    }
    object["unexpected"] = true.into();
    assert!(read_metadata_bytes::<T>(&serde_json::to_vec(&extra).unwrap(), format).is_err());
    let mut object = value;
    for key in object_path {
        object = &object[*key];
    }
    for key in object.as_object().unwrap().keys() {
        let mut missing = value.clone();
        let mut target = &mut missing;
        for component in object_path {
            target = &mut target[*component];
        }
        target.as_object_mut().unwrap().remove(key);
        assert!(
            read_metadata_bytes::<T>(&serde_json::to_vec(&missing).unwrap(), format).is_err(),
            "missing {object_path:?}/{key}"
        );
    }
    // Preserve duplicate keys in raw JSON rather than normalizing through Value.
    let original = serde_json::to_string(object).unwrap();
    for (key, field) in object.as_object().unwrap() {
        let duplicate = format!("{{\"{key}\":{field},{}", &original[1..]);
        let raw = serde_json::to_string(value)
            .unwrap()
            .replacen(&original, &duplicate, 1);
        assert!(
            read_metadata_bytes::<T>(raw.as_bytes(), format).is_err(),
            "duplicate {key}"
        );
    }
}

#[test]
fn actual_metadata_reader_rejects_unknown_missing_and_duplicate_variant_fields() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let initial = store.observe(&claim).unwrap();
    let retired = serde_json::to_value(&initial.0).unwrap();
    assert_eq!(retired["body"], serde_json::json!({"state": "retired"}));
    for path in [&[][..], &["body"][..]] {
        assert_closed_metadata::<Head>(&retired, "pertylizer-recovery-head", path);
    }
    let live = publish(&store, &claim, &initial);
    let mut value = serde_json::to_value(&live.0).unwrap();
    assert_eq!(
        value["body"]["association"],
        serde_json::json!({"kind": "untitled"})
    );
    for path in [&[][..], &["body"][..], &["body", "association"][..]] {
        assert_closed_metadata::<Head>(&value, "pertylizer-recovery-head", path);
    }
    value["body"]["association"] = serde_json::to_value(Association::Saved {
        original: dir.path().join("original.ptz.zip"),
        base: PublicationId::generate().unwrap(),
    })
    .unwrap();
    assert_closed_metadata::<Head>(&value, "pertylizer-recovery-head", &["body", "association"]);
    let cache = serde_json::to_value(CacheMetadata::new(store.generation)).unwrap();
    assert_closed_metadata::<CacheMetadata>(&cache, "pertylizer-recovery-cache", &[]);
}

#[test]
fn metadata_reader_dispatches_version_before_body_and_enforces_limit_and_identities() {
    for format in ["pertylizer-recovery-head", "pertylizer-recovery-cache"] {
        let bytes = format!(r#"{{"format":"{format}","version":2,"body":false}}"#);
        assert!(matches!(
            read_metadata_bytes::<Head>(bytes.as_bytes(), format),
            Err(RecoveryError::UnsupportedHead)
        ));
    }
    assert!(matches!(
        read_metadata_bytes::<Head>(&vec![b' '; 65_537], "pertylizer-recovery-head"),
        Err(RecoveryError::MetadataLimit)
    ));
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let live = publish(&store, &claim, &store.observe(&claim).unwrap());
    let value = serde_json::to_value(&live.0).unwrap();
    for path in [
        &["cache"][..],
        &["line"][..],
        &["body", "capture"][..],
        &["body", "location"][..],
        &["body", "digest"][..],
    ] {
        let mut invalid = value.clone();
        let mut field = &mut invalid;
        for key in path {
            field = &mut field[*key];
        }
        *field = "invalid-identity".into();
        assert!(
            read_metadata_bytes::<Head>(
                &serde_json::to_vec(&invalid).unwrap(),
                "pertylizer-recovery-head"
            )
            .is_err()
        );
    }
}

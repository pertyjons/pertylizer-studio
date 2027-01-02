#[path = "support/note_rack_fixture.rs"]
mod fixture;
use fixture as canonical_fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    assets::{AssetEncoding, CanonicalAsset, CanonicalAssets},
    format::{
        AssetClosureMismatch, DecodedEnvelope, EnvelopeKind, FormatError, FormatReadLimits,
        LegacyProjectVersion, SemanticProjectDigest, dispatch_envelope, encode_envelope,
    },
    json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonError, CanonicalJsonLimits},
};
use serde_json::{Value, json};

fn limits() -> FormatReadLimits {
    FormatReadLimits {
        json: CanonicalJsonLimits {
            bytes: CanonicalJsonBytes::new(1_000_000),
            depth: CanonicalJsonDepth::MAX,
        },
        ..FormatReadLimits::DEFAULT
    }
}

fn envelope() -> Value {
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    serde_json::from_str(
        &encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            limits(),
        )
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn checked_in_native_fixture_validates_with_its_declared_asset_closure() {
    let source = include_str!("../../../fixtures/data/native-project-v4.json");
    let assets = CanonicalAssets::default();
    let envelope = DecodedEnvelope::decode(source, FormatReadLimits::DEFAULT).unwrap();
    let publication = envelope.publication();
    let document = envelope.validate(&assets).unwrap();
    let encoded =
        encode_envelope(&document, &assets, publication, FormatReadLimits::DEFAULT).unwrap();
    assert_eq!(encoded, source.trim_end());
}

#[test]
fn native_envelope_round_trip_preserves_digest_identity_and_metadata() {
    let (mut candidate, assets) = fixture::fixture();
    // Nemesis exposed binary64 rounding loss in the default JSON decoder.
    candidate.transport.default_tempo =
        perty_project::transport::TempoBpm::try_from(93.983_512_878_417_97).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let decoded = DecodedEnvelope::decode(&encoded, limits())
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(document, decoded);
    assert_eq!(
        SemanticProjectDigest::of(&document).unwrap(),
        SemanticProjectDigest::of(&decoded).unwrap()
    );
    assert_eq!(
        encoded,
        encode_envelope(
            &decoded,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            limits()
        )
        .unwrap()
    );

    let mut candidate = decoded.candidate();
    candidate.metadata.name.push_str(" changed");
    let changed = candidate.validate(&assets).unwrap();
    assert_ne!(
        SemanticProjectDigest::of(&document).unwrap(),
        SemanticProjectDigest::of(&changed).unwrap()
    );
}

#[test]
fn envelope_preserves_direct_typed_float_serialization() {
    let (mut candidate, assets) = fixture::fixture();
    candidate.default_glide =
        perty_project::values::GlideTime::try_from(perty_core::units::Seconds::new(0.1).unwrap())
            .unwrap();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let direct = serde_json::to_string(&document).unwrap();
    assert!(direct.contains("\"default_glide\":0.1"));
    assert!(encoded.contains(&format!("\"document\":{direct}")));
}

#[test]
fn unknown_versions_dispatch_before_document_or_asset_decode() {
    for version in [0, 1, 2, 3, 5, u64::MAX] {
        let input = json!({"format":"pertylizer-project", "version":version, "document":false, "assets":false});
        assert!(matches!(
            DecodedEnvelope::decode(&input.to_string(), limits()),
            Err(FormatError::Unsupported { .. })
        ));
    }
    let input = json!({"format":"other", "version":4, "document":false, "assets":false});
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits()),
        Err(FormatError::Unsupported { .. })
    ));
}

#[test]
fn dispatch_precedes_version_specific_schema_and_distinguishes_v1() {
    for text in [
        r#"{"format":"pertylizer-project","version":3,"legacy_v3":true}"#,
        r#"{"format":"pertylizer-project","version":5,"future_document":true}"#,
        r#"{"format":"future-project","version":10,"future_assets":true}"#,
        r#"{"format":"future-project","version":"10"}"#,
        r#"{"format":"pertylizer-project","version":"4.0"}"#,
        r#"{"file_type":"project","version":10}"#,
    ] {
        assert!(matches!(
            DecodedEnvelope::decode(text, limits()),
            Err(FormatError::Unsupported { .. })
        ));
    }
    for (version, expected) in [
        ("1.0", LegacyProjectVersion::V1_0),
        ("1.1", LegacyProjectVersion::V1_1),
    ] {
        let text = json!({"file_type":"project", "version":version, "instruments":[]}).to_string();
        assert_eq!(
            dispatch_envelope(&text, limits()).unwrap(),
            EnvelopeKind::LegacyProject(expected)
        );
        assert!(
            matches!(DecodedEnvelope::decode(&text, limits()), Err(FormatError::RequiresConversion(found)) if found == expected)
        );
    }
    for text in [
        r#"{"file_type":"project","version":"1.2"}"#,
        r#"{"file_type":"patch","version":"1.1"}"#,
    ] {
        assert!(matches!(
            dispatch_envelope(text, limits()),
            Err(FormatError::Unsupported { .. })
        ));
    }
    assert!(matches!(
        dispatch_envelope(
            r#"{"format":"pertylizer-project","file_type":"project","version":2}"#,
            limits()
        ),
        Err(FormatError::InvalidDispatch)
    ));
}

#[test]
fn named_objects_cannot_be_replaced_by_positional_arrays() {
    let original = envelope();
    let array = json!([
        "pertylizer-project",
        3,
        original["publication"],
        original["document"],
        []
    ]);
    assert!(DecodedEnvelope::decode(&array.to_string(), limits()).is_err());
    let mut input = original.clone();
    input["assets"] = json!([[
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "assets/0000000000000000000000000000000000000000000000000000000000000000.bin",
        3,
        "source-bytes-v1"
    ]]);
    assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
    let mut input = original;
    input["document"]["metadata"] = json!(["name", "description", "author", null]);
    assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
}

#[test]
fn native_depth_profile_accepts_128_and_rejects_129_before_dispatch() {
    assert!(CanonicalJsonDepth::try_from(129_usize).is_err());
    assert_eq!(CanonicalJsonDepth::MAX.get(), 128);
    let text = format!(
        "{{\"format\":\"pertylizer-project\",\"version\":5,\"future\":{}0{}}}",
        "[".repeat(127),
        "]".repeat(127)
    );
    assert!(matches!(
        dispatch_envelope(&text, limits()),
        Err(FormatError::Unsupported { .. })
    ));
    let text = format!(
        "{{\"format\":\"pertylizer-project\",\"version\":5,\"future\":{}0{}}}",
        "[".repeat(128),
        "]".repeat(128)
    );
    assert!(matches!(
        dispatch_envelope(&text, limits()),
        Err(FormatError::Admission(CanonicalJsonError::Depth { .. }))
    ));
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut shallow = limits();
    shallow.json.depth = 1.try_into().unwrap();
    assert!(matches!(
        encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            shallow
        ),
        Err(FormatError::Admission(CanonicalJsonError::Depth { .. }))
    ));
}

#[test]
fn strict_envelope_rejects_missing_unknown_null_and_wrong_version_types() {
    for field in ["format", "version", "publication", "document", "assets"] {
        let mut input = envelope();
        input.as_object_mut().unwrap().remove(field);
        assert!(
            DecodedEnvelope::decode(&input.to_string(), limits()).is_err(),
            "missing {field}"
        );
        let mut input = envelope();
        input[field] = Value::Null;
        assert!(
            DecodedEnvelope::decode(&input.to_string(), limits()).is_err(),
            "null {field}"
        );
    }
    for version in [json!(4.0), json!("4"), json!(-1)] {
        let mut input = envelope();
        input["version"] = version;
        assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
    }
    let mut input = envelope();
    input["extra"] = json!(true);
    assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
    let mut input = envelope();
    input["document"]["extra"] = json!(true);
    assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
}

#[test]
fn duplicate_keys_are_rejected_before_raw_values_can_erase_them() {
    for text in [
        r#"{"format":"pertylizer-project","format":"pertylizer-project","version":4,"document":{},"assets":[]}"#,
        r#"{"format":"pertylizer-project","version":4,"document":{"name":1,"name":2},"assets":[]}"#,
        r#"{"format":"pertylizer-project","version":4,"document":{},"assets":[{"id":1,"id":2}]}"#,
    ] {
        assert!(matches!(
            DecodedEnvelope::decode(text, limits()),
            Err(FormatError::Admission(
                CanonicalJsonError::DuplicateKey { .. }
            ))
        ));
    }
}

#[test]
fn json_admission_limits_cover_the_entire_envelope() {
    let encoded = envelope().to_string();
    let mut small = limits();
    small.json.bytes = CanonicalJsonBytes::new(encoded.len() - 1);
    assert!(matches!(
        DecodedEnvelope::decode(&encoded, small),
        Err(FormatError::Admission(CanonicalJsonError::Bytes { .. }))
    ));
    small = limits();
    small.json.depth = 1.try_into().unwrap();
    assert!(matches!(
        DecodedEnvelope::decode(&encoded, small),
        Err(FormatError::Admission(CanonicalJsonError::Depth { .. }))
    ));
}

#[test]
fn undeclared_unreferenced_or_noncanonical_assets_refuse() {
    let (candidate, mut assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let asset = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        vec![1, 2, 3].into_boxed_slice(),
    )
    .unwrap();
    let id = assets.insert(asset).unwrap();
    assert!(matches!(
        DecodedEnvelope::decode(&encoded, limits())
            .unwrap()
            .validate(&assets),
        Err(FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::UndeclaredPayload }) if asset == id
    ));
    assert!(matches!(
        encode_envelope(&document, &assets, perty_project::format::PublicationId::from([7; 32]), limits()),
        Err(FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::UnreferencedPayload }) if asset == id
    ));
    let mut input: Value = serde_json::from_str(&encoded).unwrap();
    input["assets"] =
        json!([{"id":id, "path":"../escape", "byte_length":3, "encoding":"source-bytes-v1"}]);
    assert!(
        matches!(DecodedEnvelope::decode(&input.to_string(), limits()), Err(FormatError::AssetDeclaration(found)) if found == id)
    );
    let digest = id.to_string();
    input["assets"][0]["path"] = json!(format!("assets/{}.bin", &digest[7..]));
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits())
            .unwrap()
            .validate(&assets),
        Err(FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::UnreferencedDeclaration }) if asset == id
    ));
}

#[test]
fn semantic_digest_ignores_json_key_order_and_whitespace() {
    let (_, assets) = fixture::fixture();
    let value = envelope();
    let compact = value.to_string();
    let pretty = serde_json::to_string_pretty(&value).unwrap();
    let reversed = format!(
        "{{\"version\":4,\"format\":\"pertylizer-project\",\"publication\":{},\"assets\":[],\"document\":{}}}",
        value["publication"], value["document"]
    );
    let documents: Vec<_> = [&compact, &pretty, &reversed]
        .into_iter()
        .map(|text| {
            DecodedEnvelope::decode(text, limits())
                .unwrap()
                .validate(&assets)
                .unwrap()
        })
        .collect();
    let digest = SemanticProjectDigest::of(&documents[0]).unwrap();
    for document in &documents {
        assert_eq!(digest, SemanticProjectDigest::of(document).unwrap());
    }
}

#[test]
fn pcm_manifest_round_trip_rejects_missing_length_encoding_and_duplicate_changes() {
    let (candidate, assets) = sample_map_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let decoded = DecodedEnvelope::decode(&encoded, limits()).unwrap();
    assert_eq!(decoded.asset_records().len(), 1);
    assert!(decoded.asset_records()[0].path().as_str().ends_with(".pcm"));
    assert_eq!(decoded.validate(&assets).unwrap(), document);

    let mut wrong_encoding = perty_project::assets::CanonicalAssets::default();
    for asset in assets.iter() {
        let changed = CanonicalAsset::from_bytes(
            AssetEncoding::SourceBytesV1,
            asset.bytes().to_vec().into_boxed_slice(),
        )
        .unwrap();
        assert_eq!(changed.id(), asset.id());
        assert_eq!(wrong_encoding.insert(changed).unwrap(), asset.id());
    }
    assert!(matches!(
        DecodedEnvelope::decode(&encoded, limits())
            .unwrap()
            .validate(&wrong_encoding),
        Err(FormatError::AssetContent(_))
    ));

    let original: Value = serde_json::from_str(&encoded).unwrap();
    let id = assets.iter().next().unwrap().id();
    let mut input = original.clone();
    input["assets"][0]["byte_length"] = json!(0);
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits())
            .unwrap()
            .validate(&assets),
        Err(FormatError::AssetContent(_))
    ));
    let mut input = original.clone();
    input["assets"] = json!([]);
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits())
            .unwrap()
            .validate(&assets),
        Err(FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::UndeclaredReference }) if asset == id
    ));
    let mut input = original.clone();
    let repeated = input["assets"][0].clone();
    input["assets"].as_array_mut().unwrap().push(repeated);
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits()),
        Err(FormatError::AssetDeclaration(_))
    ));
    for field in ["id", "path", "encoding", "byte_length"] {
        let mut input = original.clone();
        input["assets"][0].as_object_mut().unwrap().remove(field);
        assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
    }
    for encoding in [json!("unknown"), json!("source-bytes-v1"), Value::Null] {
        let mut input = original.clone();
        input["assets"][0]["encoding"] = encoding;
        assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
    }
    let mut input = original;
    input["assets"][0]["unknown"] = json!(true);
    assert!(DecodedEnvelope::decode(&input.to_string(), limits()).is_err());
}

#[test]
fn missing_payloads_name_the_referenced_asset_before_unexpected_payloads() {
    let (candidate, assets) = sample_map_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let expected = assets.iter().next().unwrap().id();
    let mut replacement = CanonicalAssets::default();
    let _unexpected = replacement
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"unrelated".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    for bank in [&CanonicalAssets::default(), &replacement] {
        let reader = DecodedEnvelope::decode(&encoded, limits())
            .unwrap()
            .validate(bank)
            .map(|_| ());
        let writer = encode_envelope(
            &document,
            bank,
            perty_project::format::PublicationId::from([7; 32]),
            limits(),
        )
        .map(|_| ());
        for (result, kind) in [
            (reader, AssetClosureMismatch::MissingPayload),
            (writer, AssetClosureMismatch::MissingReferencedPayload),
        ] {
            let failure = result.unwrap_err();
            assert!(failure.to_string().contains(&expected.to_string()));
            assert!(
                matches!(failure, FormatError::AssetClosure { asset, mismatch } if asset == expected && mismatch == kind)
            );
        }
    }
}

#[test]
fn unexpected_payload_diagnostic_names_the_smallest_asset_id() {
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let first = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"first".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let second = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"second".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let expected = first.id().min(second.id());
    let mut bank = CanonicalAssets::default();
    for asset in [second, first] {
        let _inserted = bank.insert(asset).unwrap();
    }
    let failure = DecodedEnvelope::decode(&encoded, limits())
        .unwrap()
        .validate(&bank)
        .unwrap_err();
    assert!(failure.to_string().contains(&expected.to_string()));
    assert!(
        matches!(failure, FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::UndeclaredPayload } if asset == expected)
    );
}

#[test]
fn source_bytes_and_pcm_have_one_exact_sorted_manifest_closure() {
    use perty_project::sampling::{SampleAsset, SampleSource, SamplingData};
    let (mut candidate, mut assets) = sample_map_fixture::fixture();
    let original = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"original source".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let original_id = assets.insert(original).unwrap();
    let sample = &candidate.sampling.samples()[0];
    let sample = SampleAsset::new(
        sample.id(),
        sample.name().into(),
        sample.description().into(),
        sample.pcm(),
        sample.defaults(),
        SampleSource::new(sample.source().origin().clone(), Some(original_id)),
    );
    candidate.sampling =
        SamplingData::new(vec![sample], candidate.sampling.maps().to_vec()).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits(),
    )
    .unwrap();
    let decoded = DecodedEnvelope::decode(&encoded, limits()).unwrap();
    let records = decoded.asset_records();
    assert_eq!(records.len(), 2);
    assert!(records[0].id() < records[1].id());
    let first = records[0].id();
    let failure = DecodedEnvelope::decode(&encoded, limits())
        .unwrap()
        .validate(&CanonicalAssets::default())
        .unwrap_err();
    assert!(failure.to_string().contains(&first.to_string()));
    assert!(
        matches!(failure, FormatError::AssetClosure { asset, mismatch: AssetClosureMismatch::MissingPayload } if asset == first)
    );
    assert_eq!(decoded.validate(&assets).unwrap(), document);
    let mut input: Value = serde_json::from_str(&encoded).unwrap();
    input["assets"].as_array_mut().unwrap().reverse();
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits()),
        Err(FormatError::AssetDeclaration(_))
    ));
}

#[test]
fn publication_is_required_closed_metadata_and_does_not_change_semantic_digest() {
    use perty_project::format::PublicationId;
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let first = PublicationId::from([0x12; 32]);
    let second = PublicationId::from([0xab; 32]);
    let a = encode_envelope(&document, &assets, first, limits()).unwrap();
    let b = encode_envelope(&document, &assets, second, limits()).unwrap();
    assert_ne!(a, b);
    assert_eq!(
        a,
        encode_envelope(&document, &assets, first, limits()).unwrap()
    );
    for (text, token) in [(&a, first), (&b, second)] {
        let parsed = DecodedEnvelope::decode(text, limits()).unwrap();
        assert_eq!(parsed.publication(), token);
        let restored = parsed.validate(&assets).unwrap();
        assert_eq!(
            SemanticProjectDigest::of(&restored).unwrap(),
            SemanticProjectDigest::of(&document).unwrap()
        );
    }
    let original: Value = serde_json::from_str(&a).unwrap();
    for token in [
        json!(null),
        json!(1),
        json!({}),
        json!([]),
        json!(""),
        json!("A".repeat(64)),
        json!("0".repeat(63)),
        json!("0".repeat(65)),
        json!("g".repeat(64)),
    ] {
        let mut invalid = original.clone();
        invalid["publication"] = token;
        assert!(matches!(
            DecodedEnvelope::decode(&invalid.to_string(), limits()),
            Err(FormatError::Json(_))
        ));
    }
    let duplicated = a.replacen("{", &format!("{{\"publication\":\"{second}\","), 1);
    assert!(matches!(
        DecodedEnvelope::decode(&duplicated, limits()),
        Err(FormatError::Admission(
            CanonicalJsonError::DuplicateKey { .. }
        ))
    ));
    let mut old = original;
    old["version"] = json!(2);
    old.as_object_mut().unwrap().remove("publication");
    assert!(
        matches!(DecodedEnvelope::decode(&old.to_string(), limits()), Err(FormatError::Unsupported { version, .. }) if version == "2")
    );
}

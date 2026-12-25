//! Real normal-dependency canonical/envelope witnesses under JSON feature unions.
use perty_core::{Cents, Seconds};
use perty_project::{
    document::ProjectDocument,
    format::{DecodedEnvelope, FormatReadLimits, SemanticProjectDigest, encode_envelope},
    json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonLimits},
    tuning::{ScaleCents, ScaleInterval},
    values::GlideTime,
};
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum PriorInterval {
    Cents { value: ScaleCents },
}
fn limits() -> CanonicalJsonLimits {
    CanonicalJsonLimits {
        bytes: CanonicalJsonBytes::new(2_000_000),
        depth: CanonicalJsonDepth::MAX,
    }
}
#[test]
fn tagged_tuning_round_trips_the_complete_native_document_under_json_feature_unions() {
    let (original, assets) = super::tests::fixture();
    let mut candidate = original.candidate();
    candidate.default_glide = GlideTime::try_from(Seconds::new(0.1).unwrap()).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let json = serde_json::to_string(&document).unwrap();
    let canonical = ProjectDocument::decode_json(&json, &assets, limits()).unwrap();
    assert_eq!(canonical, document);
    assert_eq!(serde_json::to_string(&canonical).unwrap(), json);
    let encoded = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    let native = DecodedEnvelope::decode(&encoded, FormatReadLimits::DEFAULT)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(native, document);
    assert_eq!(
        encode_envelope(
            &native,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            FormatReadLimits::DEFAULT
        )
        .unwrap(),
        encoded
    );
    let expected = SemanticProjectDigest::of(&document).unwrap();
    assert_eq!(SemanticProjectDigest::of(&canonical).unwrap(), expected);
    assert_eq!(SemanticProjectDigest::of(&native).unwrap(), expected);
    println!(
        "TAGGED_TUNING_DIGEST {:?}; envelope_bytes {}",
        expected.bytes(),
        encoded.len()
    );
}
#[test]
fn tagged_cents_leaf_retains_signed_zero_and_refuses_synthetic_number_objects() {
    let original = ScaleInterval::Cents {
        value: ScaleCents::try_from(Cents::new(-0.0).unwrap()).unwrap(),
    };
    let json = serde_json::to_string(&original).unwrap();
    assert_eq!(json, r#"{"kind":"cents","value":-0.0}"#);
    let ScaleInterval::Cents { value } = serde_json::from_str(&json).unwrap() else {
        panic!("cents")
    };
    assert_eq!(value.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
    let ScaleInterval::Cents { value } =
        serde_json::from_value(serde_json::to_value(original).unwrap()).unwrap()
    else {
        panic!("cents")
    };
    assert_eq!(value.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
    // This executes under every declared feature union in the boundary gate.
    // Since serde_json 1.0.152, bare -0 preserves its negative sign in every
    // feature combination (including arbitrary_precision, where the old
    // untyped-buffered PriorInterval refuses floating tokens as private maps).
    let bare = r#"{"kind":"cents","value":-0}"#;
    #[cfg(feature = "arbitrary-precision")]
    {
        let PriorInterval::Cents { value: int_zero } =
            serde_json::from_str(r#"{"kind":"cents","value":0}"#).unwrap();
        assert_eq!(int_zero.as_cents().as_f32().to_bits(), 0.0_f32.to_bits());
        assert!(serde_json::from_str::<PriorInterval>(bare).is_err());
        assert!(serde_json::from_str::<PriorInterval>(r#"{"kind":"cents","value":0.1}"#).is_err());
    }
    #[cfg(not(feature = "arbitrary-precision"))]
    {
        let PriorInterval::Cents { value: prior } = serde_json::from_str(bare).unwrap();
        assert_eq!(prior.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
    }
    let ScaleInterval::Cents { value: current } = serde_json::from_str(bare).unwrap() else {
        panic!("cents")
    };
    assert_eq!(current.as_cents().as_f32().to_bits(), (-0.0_f32).to_bits());
    let (document, assets) = super::tests::fixture();
    let canonical = serde_json::to_string(&document).unwrap();
    let target = r#""kind":"cents","value":0.0"#;
    assert!(canonical.contains(target));
    for replacement in [
        r#""kind":"cents","value":{"$serde_json::private::Number":"0.0"}"#,
        r#""kind":"cents","value":null"#,
        r#""kind":"cents","value":0.0,"value":1.0"#,
        r#""kind":"cents","value":0.0,"numerator":1"#,
    ] {
        let invalid = canonical.replacen(target, replacement, 1);
        assert!(ProjectDocument::decode_json(&invalid, &assets, limits()).is_err());
    }
}

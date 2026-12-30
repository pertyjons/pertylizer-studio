//! Tagged tuning values in the canonical JSON and the envelope.
use perty_core::units::{Cents, Seconds};
use perty_project::{
    document::ProjectDocument,
    format::{DecodedEnvelope, FormatReadLimits, SemanticProjectDigest, encode_envelope},
    json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonLimits},
    tuning::{ScaleCents, ScaleInterval},
    values::GlideTime,
};
fn limits() -> CanonicalJsonLimits {
    CanonicalJsonLimits {
        bytes: CanonicalJsonBytes::new(2_000_000),
        depth: CanonicalJsonDepth::MAX,
    }
}
#[test]
fn tagged_tuning_round_trips_the_complete_native_document() {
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
    let bare = r#"{"kind":"cents","value":-0}"#;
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

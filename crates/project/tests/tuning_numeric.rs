//! Compare the new object reader with the previous derived enum's numeric meaning.
use perty_project::tuning::{ScaleCents, ScaleInterval};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum PriorInterval {
    Cents {
        value: ScaleCents,
    },
    Ratio {
        numerator: NonZeroU32,
        denominator: NonZeroU32,
    },
}
fn bits(value: ScaleInterval) -> u32 {
    let ScaleInterval::Cents { value } = value else {
        panic!("expected cents")
    };
    value.as_cents().as_f32().to_bits()
}
#[test]
fn explicit_interval_reader_preserves_every_prior_accepted_numeric_token_and_encoding() {
    let mut tokens: Vec<String> = [
        "0",
        "-0",
        "0.0",
        "-0.0",
        "-0e10",
        "0e-999",
        "1",
        "-1",
        "0.1",
        "1.00000005960464477539062500000000001",
        "-1.00000005960464477539062500000000001",
        "9007199254740993",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775808",
        "-9223372036854775809",
        "1e-999",
        "1e39",
        "3.4028234663852886e38",
        "1.401298464324817e-45",
        "7.006492321624085e-46",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    // Construct finite source floats across signs/exponents without an external
    // generator. The prior derived reader is the oracle, not the new reader.
    for index in 0..256_u32 {
        let value = f32::from_bits(index.wrapping_mul(0x9e37_79b9));
        if value.is_finite() {
            tokens.push(serde_json::to_string(&value).unwrap());
        }
    }
    for token in tokens {
        let text = format!("{{\"kind\":\"cents\",\"value\":{token}}}");
        let old = serde_json::from_str::<PriorInterval>(&text);
        let current = serde_json::from_str::<ScaleInterval>(&text);
        match old {
            Ok(old @ PriorInterval::Cents { .. }) => {
                let PriorInterval::Cents { value } = &old else {
                    unreachable!()
                };
                let current = current.unwrap_or_else(|error| panic!("{token}: {error}"));
                assert_eq!(
                    bits(current),
                    value.as_cents().as_f32().to_bits(),
                    "{token}"
                );
                assert_eq!(
                    serde_json::to_string(&current).unwrap(),
                    serde_json::to_string(&old).unwrap()
                );
            }
            Ok(PriorInterval::Ratio { .. }) => unreachable!(),
            Err(error)
                if error
                    .to_string()
                    .contains("invalid type: map, expected f32") =>
            {
                // arbitrary_precision previously refuses floating tokens while
                // buffering the tag. The typed f64 path preserves the established
                // floating-token narrowing policy without that private map.
                let value = serde_json::from_str::<f64>(&token).unwrap();
                let expected = ScaleCents::deserialize(serde::de::value::F64Deserializer::<
                    serde_json::Error,
                >::new(value));
                if let Ok(expected) = expected {
                    assert_eq!(
                        bits(current.unwrap()),
                        expected.as_cents().as_f32().to_bits(),
                        "{token}"
                    );
                } else {
                    assert!(current.is_err(), "{token}");
                }
            }
            Err(_) => assert!(current.is_err(), "{token}"),
        }
    }
}

#[test]
fn tagged_intervals_keep_closed_required_variant_fields_and_order_independence() {
    assert!(serde_json::from_str::<PriorInterval>(r#"{"kind":0,"value":1}"#).is_err());
    for text in [
        r#"{"value":-0.0,"kind":"cents"}"#,
        r#"{"kind":"cents","value":-0.0}"#,
    ] {
        assert_eq!(
            bits(serde_json::from_str(text).unwrap()),
            (-0.0_f32).to_bits()
        );
    }
    for text in [
        r#"{"kind":"ratio","numerator":6,"denominator":3}"#,
        r#"{"denominator":3,"numerator":6,"kind":"ratio"}"#,
    ] {
        assert_eq!(
            serde_json::to_string(&serde_json::from_str::<ScaleInterval>(text).unwrap()).unwrap(),
            r#"{"kind":"ratio","numerator":6,"denominator":3}"#
        );
    }
    for text in [
        "[]",
        r#"["cents",1.0]"#,
        "null",
        "{}",
        r#"{"value":1}"#,
        r#"{"kind":"cents"}"#,
        r#"{"kind":null,"value":1}"#,
        r#"{"kind":0,"value":1}"#,
        r#"{"kind":{"cents":null},"value":1}"#,
        r#"{"kind":"cents","value":null}"#,
        r#"{"kind":"cents","value":"1"}"#,
        r#"{"kind":"cents","value":{"$serde_json::private::Number":"1"}}"#,
        r#"{"kind":"cents","value":1,"value":2}"#,
        r#"{"kind":"cents","kind":"cents","value":1}"#,
        r#"{"kind":"cents","value":1,"numerator":1}"#,
        r#"{"kind":"cents","value":1,"denominator":1}"#,
        r#"{"kind":"ratio","numerator":1}"#,
        r#"{"kind":"ratio","denominator":1}"#,
        r#"{"kind":"ratio","numerator":null,"denominator":1}"#,
        r#"{"kind":"ratio","numerator":0,"denominator":1}"#,
        r#"{"kind":"ratio","numerator":1.0,"denominator":1}"#,
        r#"{"kind":"ratio","numerator":1,"denominator":1,"value":0}"#,
        r#"{"kind":"ratio","numerator":1,"denominator":1,"extra":null}"#,
    ] {
        assert!(
            serde_json::from_str::<ScaleInterval>(text).is_err(),
            "{text}"
        );
    }
}

#[test]
fn bare_negative_zero_retains_the_prior_feature_selected_meaning() {
    let text = r#"{"kind":"cents","value":-0}"#;
    let PriorInterval::Cents { value } = serde_json::from_str(text).unwrap() else {
        panic!("cents")
    };
    assert_eq!(
        bits(serde_json::from_str(text).unwrap()),
        value.as_cents().as_f32().to_bits()
    );
    // The authored floating token emitted by Serialize is stable in every mode.
    assert_eq!(
        bits(serde_json::from_str(r#"{"kind":"cents","value":-0.0}"#).unwrap()),
        (-0.0_f32).to_bits()
    );
}

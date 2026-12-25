use super::*;

#[test]
fn all_byte_values_round_trip_in_the_closed_hex_representation() {
    for byte in u8::MIN..=u8::MAX {
        let id = PublicationId::from([byte; 32]);
        let text = serde_json::to_string(&id).unwrap();
        assert_eq!(text.len(), 66);
        assert_eq!(serde_json::from_str::<PublicationId>(&text).unwrap(), id);
    }
}

#[test]
fn malformed_tokens_and_non_strings_are_rejected() {
    for value in [
        "".into(),
        "0".repeat(63),
        "0".repeat(65),
        "A".repeat(64),
        "g".repeat(64),
        "é".repeat(32),
        " ".repeat(64),
    ] {
        assert!(PublicationId::try_from(value.as_str()).is_err());
    }
    for text in ["null", "0", "[]", "{}", "true"] {
        assert!(serde_json::from_str::<PublicationId>(text).is_err());
    }
}

#[test]
fn partial_entropy_failure_never_produces_an_identity() {
    let result = PublicationId::generate_with(|bytes| {
        bytes.fill(7);
        Err(getrandom::Error::UNSUPPORTED)
    });
    assert!(matches!(result, Err(PublicationError::Entropy(_))));
}

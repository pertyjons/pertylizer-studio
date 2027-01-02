//! Checked arpeggiator octave bounds in Note Grid.
use perty_project::note_grid::{ArpOctaves, NoteGridConfig};
use serde_json::{Value, json};

fn config(raw: Value) -> Value {
    json!({"arpeggiator":{"mode":"up","rate":{"ticks":10},"octaves":raw,
        "gate":0.75,"swing":0.25,"velocity":"as_played","latch":false,
        "legato":false,"continuous_phase":false,"custom":[0,7,12]}})
}

#[test]
fn valid_octave_counts_round_trip_and_out_of_range_values_are_refused() {
    for raw in 1_u8..=4 {
        let octaves = ArpOctaves::try_from(raw).unwrap();
        assert_eq!(octaves.get(), raw);
        let encoded = serde_json::to_string(&octaves).unwrap();
        assert_eq!(encoded, raw.to_string());
        assert_eq!(
            serde_json::from_str::<ArpOctaves>(&encoded).unwrap(),
            octaves
        );
        let input = config(json!(raw));
        let decoded: NoteGridConfig = serde_json::from_str(&input.to_string()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), input);
    }
    for invalid in [0_u8, 5, 255] {
        assert!(ArpOctaves::try_from(invalid).is_err());
        let input = config(json!(invalid));
        assert!(serde_json::from_str::<NoteGridConfig>(&input.to_string()).is_err());
    }
}

#[test]
fn malformed_or_non_integer_requests_refuse_before_entering_authoring() {
    for input in [
        "-1",
        "0",
        "5",
        "256",
        "18446744073709551616",
        "1.0",
        "1e0",
        "0.999999999999999999999",
        "true",
        "null",
        "\"1\"",
        "[]",
        "{}",
    ] {
        assert!(
            serde_json::from_str::<ArpOctaves>(input).is_err(),
            "{input}"
        );
        let wrapped = config(json!(1))
            .to_string()
            .replace("\"octaves\":1", &format!("\"octaves\":{input}"));
        assert!(
            serde_json::from_str::<NoteGridConfig>(&wrapped).is_err(),
            "{input}"
        );
    }
    let mut missing = config(json!(1));
    missing["arpeggiator"]
        .as_object_mut()
        .unwrap()
        .remove("octaves");
    assert!(serde_json::from_str::<NoteGridConfig>(&missing.to_string()).is_err());
    let mut unknown = config(json!(1));
    unknown["arpeggiator"]["octavez"] = json!(1);
    assert!(serde_json::from_str::<NoteGridConfig>(&unknown.to_string()).is_err());
}

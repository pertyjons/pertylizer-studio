//! Checked Mod Grid MIDI CC channel selection.
use std::collections::BTreeSet;

use perty_project::{
    document::MidiChannelSelection,
    mod_grid::{ModGridConfig, ModGridDefinition},
};
use serde_json::{Value, json};

fn config(channel: Value) -> Value {
    json!({"midi_cc":{"cc":127,"channel":channel}})
}
fn decode(value: &Value) -> Result<ModGridConfig, serde_json::Error> {
    serde_json::from_str(&value.to_string())
}
fn grid(config: Value) -> Value {
    json!({"id":"1","name":"Checked channels","description":"","color":null,
        "scope":"global","assigned_tracks":[],"nodes":[
            {"id":"2","description":"CC","config":config}],"edges":[]})
}

#[test]
fn every_valid_midi_channel_round_trips_in_mod_grid() {
    let mut distinct = BTreeSet::new();
    for raw in 1_u8..=16 {
        let ch = perty_core::midi::MidiChannel::new(raw).unwrap();
        let input = config(json!({"channel": ch}));
        let actual = decode(&input).unwrap();
        assert!(matches!(
            actual,
            ModGridConfig::MidiCc {
                channel: MidiChannelSelection::Channel(stored),
                ..
            } if stored == ch
        ));
        assert_eq!(serde_json::to_value(actual).unwrap(), input);
        let grid: ModGridDefinition = serde_json::from_str(&grid(input).to_string()).unwrap();
        let encoded = serde_json::to_vec(&grid).unwrap();
        let restored: ModGridDefinition = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored, grid);
        assert!(distinct.insert(encoded));
    }
    assert_eq!(distinct.len(), 16);
}

#[test]
fn omni_round_trips_and_stays_distinct_from_channel_one() {
    let omni = config(json!({"omni":{}}));
    assert_eq!(serde_json::to_value(decode(&omni).unwrap()).unwrap(), omni);
    assert_ne!(omni, config(json!({"channel":1})));
}

#[test]
fn legacy_request_and_inner_version_shapes_are_refused() {
    assert!(decode(&json!({"midi_cc":{"version":2,"cc":127,"channel":{"omni":{}}}})).is_err());
    assert!(decode(&config(json!({"channel_request":0}))).is_err());
    assert!(decode(&config(json!({"channel":0}))).is_err());
    assert!(decode(&config(json!({"channel":17}))).is_err());
}

#[test]
fn closed_channels_reject_missing_unknown_null_and_out_of_domain_fields() {
    let valid = config(json!({"channel":16}));
    for field in ["cc", "channel"] {
        let mut value = valid.clone();
        value["midi_cc"].as_object_mut().unwrap().remove(field);
        assert!(decode(&value).is_err(), "missing {field}");
    }
    for channel in [
        json!(null),
        json!({}),
        json!({"channel":null}),
        json!({"channel":0}),
        json!({"channel":-1}),
        json!({"channel":17}),
        json!({"channel":1.5}),
        json!({"channel":1.0}),
        json!({"channel":"16"}),
        json!({"omni":{"extra":0}}),
        json!({"channel":1,"omni":{}}),
    ] {
        assert!(decode(&config(channel)).is_err());
    }
    let mut extra = valid;
    extra["midi_cc"]["extra"] = json!(0);
    assert!(decode(&extra).is_err());
}

//! Full saved requests remain authored data; effective reads are derived.
use std::collections::BTreeSet;

use perty_project::{
    document::MidiChannelSelection,
    mod_grid::{
        ModGridConfig, ModGridDefinition, ModMidiCcVersion, ModMidiChannelRequest,
        ModMidiChannelSelection,
    },
};
use serde_json::{Value, json};

fn config(channel: Value) -> Value {
    json!({"midi_cc":{"version":2,"cc":127,"channel":channel}})
}
fn decode(value: &Value) -> Result<ModGridConfig, serde_json::Error> {
    serde_json::from_str(&value.to_string())
}
fn grid(config: Value) -> Value {
    json!({"id":"1","name":"Stored requests","description":"","color":null,
        "version":2,"scope":"global","assigned_tracks":[],"nodes":[
            {"id":"2","description":"CC","config":config}],"edges":[]})
}

#[test]
fn every_saved_request_survives_complete_grid_serialization_without_collapsing() {
    let mut distinct = BTreeSet::new();
    for raw in u8::MIN..=u8::MAX {
        let request = ModMidiChannelRequest::new(raw);
        assert_eq!(request.as_u8(), raw);
        let input = config(json!({"channel_request":request}));
        let actual = decode(&input).unwrap();
        assert!(matches!(actual, ModGridConfig::MidiCc {
            version: ModMidiCcVersion,
            channel: ModMidiChannelSelection::ChannelRequest(stored), ..
        } if stored.as_u8() == raw));
        assert_eq!(serde_json::to_value(actual).unwrap(), input);
        let grid: ModGridDefinition = serde_json::from_str(&grid(input).to_string()).unwrap();
        let encoded = serde_json::to_vec(&grid).unwrap();
        let restored: ModGridDefinition = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored, grid);
        assert!(distinct.insert(encoded));
        assert_eq!(request.as_u8(), raw);
        let effective = ModMidiChannelSelection::ChannelRequest(request).effective();
        assert_eq!(
            effective,
            MidiChannelSelection::Channel(
                perty_core::midi::MidiChannel::new(raw.min(15) + 1).unwrap(),
            )
        );
        assert_eq!(request.as_u8(), raw, "derivation cannot rewrite storage");
    }
    assert_eq!(distinct.len(), 256);
}

#[test]
fn omni_has_an_explicit_version_and_stays_distinct_from_channel_zero() {
    let omni = config(json!({"omni":{}}));
    assert_eq!(serde_json::to_value(decode(&omni).unwrap()).unwrap(), omni);
    assert_eq!(
        ModMidiChannelSelection::Omni {}.effective(),
        MidiChannelSelection::Omni {}
    );
    assert_ne!(omni, config(json!({"channel_request":0})));
}

#[test]
fn older_one_based_shapes_never_acquire_the_new_request_meaning() {
    for channel in [
        json!({"channel":1}),
        json!({"channel":16}),
        json!({"omni":{}}),
    ] {
        let old = json!({"midi_cc":{"cc":127,"channel":channel}});
        assert!(decode(&old).is_err());
    }
    for old_channel in [1, 16] {
        assert!(decode(&config(json!({"channel":old_channel}))).is_err());
    }
    for version in [
        json!(0),
        json!(1),
        json!(3),
        json!(u32::MAX),
        json!(null),
        json!("2"),
        json!(2.0),
    ] {
        let mut value = config(json!({"channel_request":255}));
        value["midi_cc"]["version"] = version;
        assert!(decode(&value).is_err());
    }
}

#[test]
fn closed_requests_reject_missing_unknown_null_and_out_of_domain_fields() {
    let valid = config(json!({"channel_request":255}));
    for field in ["version", "cc", "channel"] {
        let mut value = valid.clone();
        value["midi_cc"].as_object_mut().unwrap().remove(field);
        assert!(decode(&value).is_err(), "missing {field}");
    }
    for channel in [
        json!(null),
        json!({}),
        json!({"channel_request":null}),
        json!({"channel_request":-1}),
        json!({"channel_request":256}),
        json!({"channel_request":1.5}),
        json!({"channel_request":1.0}),
        json!({"channel_request":"255"}),
        json!({"omni":{"extra":0}}),
        json!({"channel_request":0,"omni":{}}),
    ] {
        assert!(decode(&config(channel)).is_err());
    }
    let mut extra = valid;
    extra["midi_cc"]["extra"] = json!(0);
    assert!(decode(&extra).is_err());
}

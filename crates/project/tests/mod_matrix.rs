use perty_project::choices::{MacroSource, ModMatrixGridSize};
use perty_project::{
    graph::NodeDefinition,
    identity::{NodeId, ScriptStateId},
    mod_matrix::*,
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory},
};
use serde_json::{Value, json};

fn fixture() -> Value {
    json!({
        "grid_size": "Grid1x1",
        "slots": (0..16).map(|position| json!({
            "position": position,
            "source": {"signal": {"node": "1", "port": "out"}},
            "destination": {"node": "2", "parameter": {"native":"cutoff"}},
            "amount": -0.75, "enabled": position % 2 == 0,
            "script": {"id": (100 + position * 2).to_string(), "description": format!("Child {position}"),
                "definition": {"domain": "control", "source": "invalid authoring text is retained",
                    "state": (101 + position * 2).to_string(), "version": 2, "bindings": {"rows": []}, "parameter_state": {"history": {"next": "0", "entries": []}, "values": []}}}
        })).collect::<Vec<_>>()
    })
}
fn decode(value: &Value) -> Result<ModMatrixDefinition, serde_json::Error> {
    serde_json::from_str(&value.to_string())
}
fn reject_each_field(value: &Value, mut reject: impl FnMut(Value)) {
    for field in value.as_object().unwrap().keys() {
        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove(field);
        reject(missing);
    }
    let mut unknown = value.clone();
    unknown["unknown"] = json!(false);
    reject(unknown);
}

#[test]
fn all_sixteen_positions_and_children_round_trip_in_canonical_order() {
    let value = fixture();
    let expected = decode(&value).unwrap();
    assert_eq!(expected.grid_size(), ModMatrixGridSize::Grid1x1);
    assert_eq!(expected.slots().len(), 16);
    assert_eq!(
        expected.slots()[15].script.as_ref().unwrap().id(),
        NodeId::try_from(130).unwrap()
    );
    let mut reversed = value.clone();
    reversed["slots"].as_array_mut().unwrap().reverse();
    let reordered = decode(&reversed).unwrap();
    assert_eq!(reordered, expected);
    assert_eq!(
        serde_json::to_vec(&reordered).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    let tagged = json!({"mod_matrix": value});
    let node: NodeDefinition = serde_json::from_str(&tagged.to_string()).unwrap();
    assert_eq!(
        serde_json::from_slice::<NodeDefinition>(&serde_json::to_vec(&node).unwrap()).unwrap(),
        node
    );
    for grid in ModMatrixGridSize::ALL {
        let changed = ModMatrixDefinition::new(grid, expected.slots().to_vec()).unwrap();
        assert_eq!(changed.slots(), expected.slots());
        assert_eq!(
            decode(&serde_json::to_value(&changed).unwrap()).unwrap(),
            changed
        );
    }
}

#[test]
fn every_nested_field_is_closed_and_optional_fields_are_required() {
    let value = fixture();
    reject_each_field(&value, |bad| assert!(decode(&bad).is_err()));
    reject_each_field(&value["slots"][0], |bad| {
        let mut root = value.clone();
        root["slots"][0] = bad;
        assert!(decode(&root).is_err());
    });
    for path in ["script", "destination"] {
        reject_each_field(&value["slots"][0][path], |bad| {
            let mut root = value.clone();
            root["slots"][0][path] = bad;
            assert!(decode(&root).is_err());
        });
    }
    reject_each_field(&value["slots"][0]["source"]["signal"], |bad| {
        let mut root = value.clone();
        root["slots"][0]["source"]["signal"] = bad;
        assert!(decode(&root).is_err());
    });
    reject_each_field(&value["slots"][0]["script"]["definition"], |bad| {
        let mut root = value.clone();
        root["slots"][0]["script"]["definition"] = bad;
        assert!(decode(&root).is_err());
    });
    reject_each_field(
        &value["slots"][0]["script"]["definition"]["parameter_state"],
        |bad| {
            let mut root = value.clone();
            root["slots"][0]["script"]["definition"]["parameter_state"] = bad;
            assert!(decode(&root).is_err());
        },
    );
    reject_each_field(
        &value["slots"][0]["script"]["definition"]["parameter_state"]["history"],
        |bad| {
            let mut root = value.clone();
            root["slots"][0]["script"]["definition"]["parameter_state"]["history"] = bad;
            assert!(decode(&root).is_err());
        },
    );
    let mut unknown_grid = value.clone();
    unknown_grid["grid_size"] = json!("unknown_grid");
    assert!(decode(&unknown_grid).is_err());
    let mut empty = value;
    empty["slots"][0]["source"] = Value::Null;
    empty["slots"][0]["destination"] = Value::Null;
    empty["slots"][0]["script"] = Value::Null;
    assert!(decode(&empty).is_ok());
}

#[test]
fn fixed_position_coverage_and_numeric_domains_never_clamp() {
    for position in [json!(-1), json!(16), json!(256), json!(1.0), json!("1")] {
        let mut root = fixture();
        root["slots"][0]["position"] = position;
        assert!(decode(&root).is_err());
    }
    for length in [15, 17] {
        let mut root = fixture();
        let slots = root["slots"].as_array_mut().unwrap();
        if length == 15 {
            slots.pop();
        } else {
            slots.push(slots[0].clone());
        }
        assert!(decode(&root).is_err());
    }
    let mut root = fixture();
    root["slots"][15]["position"] = json!(0);
    assert!(decode(&root).is_err());
    for amount in [
        "1.00000000000000000001",
        "-1.00000000000000000001",
        "1e999",
        "1e-999",
    ] {
        let text = fixture().to_string().replacen("-0.75", amount, 1);
        assert!(serde_json::from_str::<ModMatrixDefinition>(&text).is_err());
    }
    for position in [0, 15] {
        let position = ModMatrixPosition::try_from(position).unwrap();
        for (role, suffix) in [
            (ModMatrixParameter::Source, "source"),
            (ModMatrixParameter::Destination, "dest"),
            (ModMatrixParameter::Amount, "amount"),
            (ModMatrixParameter::Enabled, "enabled"),
        ] {
            assert_eq!(
                position.parameter_key(role).unwrap().as_str(),
                format!("slot_{}_{suffix}", position.as_u8() + 1)
            );
        }
    }
}

#[test]
fn source_kinds_macros_and_parameter_layers_are_explicit() {
    for source in MacroSource::ALL {
        let value = ModulationSource::Macro(source);
        let encoded = serde_json::to_string(&value).unwrap();
        assert_eq!(
            serde_json::from_str::<ModulationSource>(&encoded).unwrap(),
            value
        );
    }
    for layer in ["base", "automated", "previous_resolved"] {
        let value = json!({"parameter": {"address": {"node": "42", "parameter": {"native":"cutoff"}}, "layer": layer}});
        let decoded: ModulationSource = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), value);
        reject_each_field(&value["parameter"]["address"], |bad| {
            let mut root = value.clone();
            root["parameter"]["address"] = bad;
            assert!(serde_json::from_value::<ModulationSource>(root).is_err());
        });
        reject_each_field(&value["parameter"], |bad| {
            assert!(serde_json::from_value::<ModulationSource>(json!({"parameter": bad})).is_err());
        });
    }
    for value in [
        json!({"macro": "unknown"}),
        json!({"signal": {"node": 42, "port": "out"}}),
        json!({"parameter": {"address": {"node": "42", "parameter": {"native":"cutoff"}}, "layer": "current"}}),
        json!("lfo-1.out"),
        json!({"signal": {"node": "0", "port": "out"}}),
    ] {
        assert!(serde_json::from_value::<ModulationSource>(value).is_err());
    }
}

#[test]
fn child_script_domain_and_entity_encoding_are_checked_before_use() {
    for domain in [ScriptDomain::AudioMono, ScriptDomain::AudioStereo] {
        let definition = ScriptDefinition::new(
            domain,
            "out = 1".to_owned().into(),
            ScriptStateId::try_from(2).unwrap(),
            perty_project::script_parameters::ScriptParameterState::new(
                ScriptParameterHistory::empty(),
                Vec::new(),
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        );
        assert!(matches!(
            ControlScriptNode::new(NodeId::try_from(1).unwrap(), String::new(), definition),
            Err(ModMatrixDataError::ScriptDomain)
        ));
    }
    for (field, invalid) in [
        ("id", json!(100)),
        ("id", json!("0")),
        ("id", json!("0100")),
    ] {
        let mut root = fixture();
        root["slots"][0]["script"][field] = invalid;
        assert!(decode(&root).is_err());
    }
    for domain in ["audio_mono", "audio_stereo", "note"] {
        let mut root = fixture();
        root["slots"][0]["script"]["definition"]["domain"] = json!(domain);
        assert!(decode(&root).is_err());
    }
}

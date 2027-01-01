use perty_core::modulation::MacroSource;
use perty_project::{
    graph::NodeDefinition,
    identity::{NodeId, ScriptStateId},
    mod_matrix::*,
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory},
};
use serde_json::{Value, json};

fn fixture() -> Value {
    json!({
        "next_slot": 16,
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
fn every_row_and_its_child_round_trips_in_the_order_of_its_number() {
    let value = fixture();
    let expected = decode(&value).unwrap();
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
    let mut empty = value;
    empty["slots"][0]["source"] = Value::Null;
    empty["slots"][0]["destination"] = Value::Null;
    empty["slots"][0]["script"] = Value::Null;
    assert!(decode(&empty).is_ok());
}

/// Before rows could be added, a file had a grid size and always sixteen rows.
#[test]
fn an_old_file_opens_with_the_rows_that_it_uses() {
    let mut old = fixture();
    let fields = old.as_object_mut().unwrap();
    fields.remove("next_slot");
    fields.insert("grid_size".to_owned(), json!("Grid2x2"));
    for row in (0..16).filter(|row| ![2, 7].contains(row)) {
        old["slots"][row] = json!({
            "position": row, "source": null, "destination": null,
            "amount": 0.0, "enabled": true, "script": null
        });
    }
    let matrix = decode(&old).unwrap();
    let rows: Vec<_> = (matrix.slots().iter())
        .map(|slot| slot.position.index())
        .collect();
    assert_eq!(rows, [2, 7]);
    assert_eq!(matrix.free_slot(), Some(ModMatrixPosition::new(8)));
    let saved = serde_json::to_value(&matrix).unwrap();
    assert!(saved.get("grid_size").is_none());
    assert_eq!(decode(&saved).unwrap(), matrix);
    // Another size, a row too few, and a row in the place of another.
    let mut wrong = old.clone();
    wrong["grid_size"] = json!("Grid5x5");
    assert!(decode(&wrong).is_err());
    let mut wrong = old.clone();
    wrong["slots"].as_array_mut().unwrap().pop();
    assert!(decode(&wrong).is_err());
    let mut wrong = old.clone();
    wrong["slots"][15]["position"] = json!(16);
    assert!(decode(&wrong).is_err());
    let mut wrong = saved.clone();
    wrong["grid_size"] = Value::Null;
    assert!(decode(&wrong).is_err());
    // An empty row is never saved.
    let mut wrong = saved;
    wrong["next_slot"] = json!(9);
    wrong["slots"].as_array_mut().unwrap().push(json!({
        "position": 8, "source": null, "destination": null,
        "amount": 0.0, "enabled": true, "script": null
    }));
    assert!(decode(&wrong).is_err());
    // Neither old nor new, or both.
    old["next_slot"] = json!(16);
    assert!(decode(&old).is_err());
    let both = old.as_object_mut().unwrap();
    both.remove("next_slot");
    both.remove("grid_size");
    assert!(decode(&old).is_err());
}

#[test]
fn a_row_begins_with_its_first_value_and_its_number_is_never_used_again() {
    use perty_project::authoring::parameter_fields::FieldChange;
    let mut node = NodeDefinition::ModMatrix(Box::default());
    let write = |node: &mut NodeDefinition, path: &str, value: &str| {
        FieldChange::new(path, value).unwrap().apply(node)
    };
    let matrix = |node: &NodeDefinition| match node {
        NodeDefinition::ModMatrix(matrix) => (**matrix).clone(),
        _ => unreachable!(),
    };
    for row in 0..3 {
        assert_eq!(matrix(&node).free_slot(), Some(ModMatrixPosition::new(row)));
        write(&mut node, &format!("/slots/{row}/amount"), "0.5").unwrap();
    }
    write(&mut node, "/slots/2/amount", "0").unwrap();
    let left = matrix(&node);
    assert_eq!(left.slots().len(), 2);
    assert_eq!(left.free_slot(), Some(ModMatrixPosition::new(3)));
    // Row 2 is gone. Emptying it again is harmless.
    assert!(write(&mut node, "/slots/2/amount", "0.5").is_err());
    write(&mut node, "/slots/2/source", "null").unwrap();
    assert_eq!(decode(&serde_json::to_value(&left).unwrap()).unwrap(), left);
    for row in 3..3 + MAX_SLOTS - 2 {
        write(&mut node, &format!("/slots/{row}/amount"), "0.5").unwrap();
    }
    assert_eq!(matrix(&node).free_slot(), None);
    assert!(write(&mut node, "/slots/900/amount", "0.5").is_err());
    assert!(write(&mut node, "/slots/70000/amount", "0.5").is_err());
}

#[test]
fn the_amount_of_a_row_reads_back_with_the_digits_it_was_given() {
    use perty_project::authoring::parameter_fields::{FieldChange, ParameterOwner};
    let mut node = NodeDefinition::ModMatrix(Box::default());
    let change = FieldChange::new("/slots/0/amount", "0.7").unwrap();
    change.apply(&mut node).unwrap();
    let field = ParameterOwner::Native(&node).descriptor("/slots/0/amount");
    assert_eq!(field.unwrap().unwrap()["native_value"].to_string(), "0.7");
}

#[test]
fn row_numbers_are_distinct_and_numeric_domains_never_clamp() {
    for position in [json!(-1), json!(16), json!(65_536), json!(1.0), json!("1")] {
        let mut root = fixture();
        root["slots"][0]["position"] = position;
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

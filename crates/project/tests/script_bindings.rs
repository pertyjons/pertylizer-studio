use perty_project::{
    identity::NodeId,
    mod_matrix::ModulationParameterLayer,
    script_bindings::*,
    scripts::ScriptParameterId,
    values::{ParameterKey, PortKey},
};
use perty_script::compile::{CompileOptions, SourceInput, compile};
use serde_json::{Value, json};

fn key(value: &str) -> ParameterKey {
    ParameterKey::try_from(value.to_owned()).unwrap()
}
fn selector(module: &str, instance: u32, member: &str) -> ScriptModuleSelector {
    ScriptModuleSelector::new(
        key(module),
        ScriptModuleInstance::new(instance),
        key(member),
    )
    .unwrap()
}
fn constant(module: &str, instance: u32, member: &str, value: f32) -> ScriptBinding {
    ScriptBinding {
        selector: selector(module, instance, member),
        target: ScriptBindingTarget::Constant(ScriptBindingConstant::try_from(value).unwrap()),
    }
}
fn compiled(source: &str) -> Vec<SourceInput> {
    let (program, diagnostics) = compile(
        source,
        &CompileOptions {
            control_ports: true,
            ..CompileOptions::default()
        },
    );
    assert!(
        !diagnostics
            .iter()
            .any(perty_script::diag::Diagnostic::is_error),
        "{diagnostics:?}"
    );
    program.unwrap().inputs
}
fn fixture() -> ScriptBindingTable {
    let node = NodeId::try_from(53).unwrap();
    let mut rows = vec![constant("z", 7, "param", -0.0)];
    for (module, target) in [
        (
            "signal",
            ScriptBindingTarget::Signal {
                node,
                port: PortKey::try_from("out".to_owned()).unwrap(),
            },
        ),
        (
            "audio",
            ScriptBindingTarget::AudioSignal {
                node,
                port: PortKey::try_from("out".to_owned()).unwrap(),
                layout: ScriptAudioLayout::Stereo,
                channel: ScriptAudioChannel::Right,
            },
        ),
        (
            "native",
            ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Native {
                    node,
                    parameter: key("frequency"),
                },
                layer: ModulationParameterLayer::Automated,
                representation: ScriptParameterRepresentation::NormalizedDescriptor,
            },
        ),
        (
            "dynamic",
            ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Script {
                    node,
                    parameter: ScriptParameterId::new(9),
                },
                layer: ModulationParameterLayer::PreviousResolved,
                representation: ScriptParameterRepresentation::Physical,
            },
        ),
    ] {
        rows.push(ScriptBinding {
            selector: selector(module, 1, "out"),
            target,
        });
    }
    ScriptBindingTable::new(rows).unwrap()
}

#[test]
fn actual_compiler_inputs_canonicalize_default_instances_and_ignore_unused_aliases() {
    let table = ScriptBindingTable::new(vec![
        constant("osc", 1, "out", 0.75),
        constant("osc", 0, "state", -0.25),
        constant("osc", u32::MAX, "param", 0.125),
    ])
    .unwrap();
    for source in ["src x = osc.out\nout = x", "src x = osc-1.out\nout = x"] {
        let inputs = compiled(source);
        let resolved = table.resolve_compiled_modules(&inputs).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].target, &constant("osc", 1, "out", 0.75).target);
    }
    // Valid u32::MAX resolves cleanly, while oversized (> u32::MAX) is rejected.
    let inputs = compiled("src x = osc-4294967295.param\nout = x");
    assert_eq!(
        table.resolve_compiled_modules(&inputs).unwrap()[0].target,
        &constant("osc", u32::MAX, "param", 0.125).target
    );
    let (oversized_prog, oversized_diags) = compile(
        "src x = osc-4294967296.param\nout = x",
        &CompileOptions {
            control_ports: true,
            ..CompileOptions::default()
        },
    );
    assert!(oversized_prog.is_none());
    assert!(
        oversized_diags
            .iter()
            .any(|d| d.message.contains("module instance number is out of range"))
    );
    let inputs = compiled("src x = osc-0.state\nout = x");
    assert_eq!(
        table.resolve_compiled_modules(&inputs).unwrap()[0].target,
        &constant("osc", 0, "state", -0.25).target
    );
    let inputs = compiled("src unused = absent.out\nparam p = 0.5\nout = p");
    assert!(table.resolve_compiled_modules(&inputs).unwrap().is_empty());
    let inputs = compiled("src used = absent.out\nout = used");
    assert!(matches!(table.resolve_compiled_modules(&inputs),
        Err(ScriptBindingError::MissingSelector { selector: missing })
        if missing == selector("absent", 1, "out")));
}

#[test]
fn selectors_are_unique_lexical_keys_and_all_members_follow_the_parser() {
    for word in ["src", "let", "out", "arr", "state", "param"] {
        assert!(
            ScriptModuleSelector::new(key(word), ScriptModuleInstance::new(1), key("out")).is_err()
        );
        let source = format!("src x = m.{word}\nout = x");
        let inputs = compiled(&source);
        let table = ScriptBindingTable::new(vec![constant("m", 1, word, 1.0)]).unwrap();
        assert_eq!(table.resolve_compiled_modules(&inputs).unwrap().len(), 1);
    }
    for module in ["_", "_Module", "MixedCase9"] {
        let inputs = compiled(&format!("src x = {module}.out\nout = x"));
        let table = ScriptBindingTable::new(vec![constant(module, 1, "out", 1.0)]).unwrap();
        assert_eq!(table.resolve_compiled_modules(&inputs).unwrap().len(), 1);
    }
    assert!(matches!(
        ScriptBindingTable::new(vec![
            constant("m", 1, "out", 1.0),
            constant("m", 1, "out", 2.0)
        ]),
        Err(ScriptBindingError::DuplicateSelector { .. })
    ));
    let a = fixture();
    let mut rows = a.rows().to_vec();
    rows.reverse();
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&ScriptBindingTable::new(rows).unwrap()).unwrap()
    );
}

#[test]
fn closed_required_binding_records_and_strict_scalars_reject_malformed_input() {
    let table = fixture();
    let encoded = serde_json::to_vec(&table).unwrap();
    let decoded: ScriptBindingTable = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(table, decoded);
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
    assert_eq!(
        decoded.rows().last().unwrap().target,
        ScriptBindingTarget::Constant(ScriptBindingConstant::try_from(-0.0).unwrap())
    );
    assert_ne!(
        ScriptBindingConstant::try_from(-0.0).unwrap(),
        ScriptBindingConstant::try_from(0.0).unwrap()
    );
    for text in ["1e999", "1e-999", "null", "\"0\""] {
        assert!(serde_json::from_str::<ScriptBindingConstant>(text).is_err());
    }
    for raw in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(ScriptBindingConstant::try_from(raw).is_err());
    }
    fn objects(value: &Value, path: String, paths: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                paths.push(path.clone());
                for (key, value) in map {
                    objects(value, format!("{path}/{key}"), paths);
                }
            }
            Value::Array(rows) => {
                for (index, row) in rows.iter().enumerate() {
                    objects(row, format!("{path}/{index}"), paths);
                }
            }
            _ => {}
        }
    }
    let value: Value = serde_json::from_slice(&encoded).unwrap();
    let mut paths = vec![];
    objects(&value, String::new(), &mut paths);
    for path in paths {
        let object = value.pointer(&path).unwrap().as_object().unwrap();
        for field in object.keys() {
            let mut bad = value.clone();
            bad.pointer_mut(&path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<ScriptBindingTable>(bad).is_err(),
                "missing {path}/{field}"
            );
        }
        let mut bad = value.clone();
        bad.pointer_mut(&path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".to_owned(), json!(false));
        assert!(
            serde_json::from_value::<ScriptBindingTable>(bad).is_err(),
            "unknown {path}"
        );
    }
    let mut bad = value.clone();
    bad["rows"][0]["selector"]["instance"] = json!(1.0);
    assert!(serde_json::from_value::<ScriptBindingTable>(bad).is_err());
    let mut bad = value.clone();
    bad["rows"][0]["selector"]["module"] = json!("out");
    assert!(serde_json::from_value::<ScriptBindingTable>(bad).is_err());
    let duplicate = json!({"rows": [value["rows"][0], value["rows"][0]]});
    assert!(serde_json::from_value::<ScriptBindingTable>(duplicate).is_err());
    assert!(serde_json::from_str::<ScriptBindingTable>("{\"rows\":[],\"rows\":[]}").is_err());
}

#[test]
fn audio_channel_shape_is_checked_without_erasing_the_layout_expectation() {
    for layout in [ScriptAudioLayout::Mono, ScriptAudioLayout::Stereo] {
        for channel in [
            ScriptAudioChannel::Mono,
            ScriptAudioChannel::Left,
            ScriptAudioChannel::Right,
        ] {
            let row = ScriptBinding {
                selector: selector("audio", 1, "out"),
                target: ScriptBindingTarget::AudioSignal {
                    node: NodeId::try_from(5).unwrap(),
                    port: PortKey::try_from("out".to_owned()).unwrap(),
                    layout,
                    channel,
                },
            };
            let valid = matches!(
                (layout, channel),
                (ScriptAudioLayout::Mono, ScriptAudioChannel::Mono)
                    | (
                        ScriptAudioLayout::Stereo,
                        ScriptAudioChannel::Left | ScriptAudioChannel::Right
                    )
            );
            let candidate = ScriptBindingTable::new(vec![row]);
            assert_eq!(candidate.is_ok(), valid);
            if let Ok(table) = candidate {
                assert_eq!(
                    serde_json::from_slice::<ScriptBindingTable>(
                        &serde_json::to_vec(&table).unwrap()
                    )
                    .unwrap(),
                    table
                );
            }
        }
    }
}

#[test]
fn target_rewriting_is_exhaustive_preserves_local_ids_and_has_no_partial_result() {
    let original = fixture();
    let encoded = serde_json::to_vec(&original).unwrap();
    let new = NodeId::try_from(999).unwrap();
    let mut calls = vec![];
    let copied = original
        .remap_targets(|node| {
            calls.push(node);
            Ok::<_, ()>(new)
        })
        .unwrap();
    assert_eq!(calls, vec![NodeId::try_from(53).unwrap(); 4]);
    assert_eq!(copied.referenced_nodes().collect::<Vec<_>>(), vec![new; 4]);
    let a = serde_json::to_value(&original).unwrap();
    let mut expected = a.clone();
    for row in expected["rows"].as_array_mut().unwrap() {
        let target = row["target"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        if let Some(address) = target.get_mut("address") {
            address
                .as_object_mut()
                .unwrap()
                .values_mut()
                .next()
                .unwrap()["node"] = json!("999");
        } else if target.is_object() {
            target["node"] = json!("999");
        }
    }
    assert_eq!(serde_json::to_value(&copied).unwrap(), expected);
    let mut calls = 0;
    let failed = original.remap_targets(|_| {
        calls += 1;
        if calls == 3 {
            Err("missing owned mapping")
        } else {
            Ok(new)
        }
    });
    assert_eq!(failed.unwrap_err(), "missing owned mapping");
    assert_eq!(calls, 3);
    assert_eq!(serde_json::to_vec(&original).unwrap(), encoded);
}

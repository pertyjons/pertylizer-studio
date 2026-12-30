//! Every reference in a project that uses all of them is checked on load and on edit.
use super::*;
use perty_project::{
    authoring::revision::*,
    mod_grid::{ModGridConfig, ModGridDefinition, ModGridTarget},
    mod_matrix::{
        ModMatrixDefinition, ModulationParameter, ModulationParameterLayer, ModulationSource,
    },
    parameter_reference::ParameterSelector,
    script_bindings::*,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptParameterId},
    timeline::*,
};
use std::collections::BTreeMap;

fn selector() -> ParameterSelector {
    ScriptParameterId::new(1).into()
}
fn full_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = full_fixture::all_fixture();
    let (candidate, assets) = native_configuration_conformance::enrich(candidate, assets);
    let (candidate, assets) = mod_matrix_conformance::enrich(candidate, assets);
    let (candidate, assets) = mod_grid_root_conformance::enrich(candidate, assets);
    add_parameter_and_binding_families(candidate, assets)
}
fn binding_table(native: NodeId, root: NodeId, child: NodeId) -> ScriptBindingTable {
    let parameter = |node| ScriptBindingTarget::Parameter {
        address: ScriptParameterAddress::Script {
            node,
            parameter: ScriptParameterId::new(1),
        },
        layer: ModulationParameterLayer::Base,
        representation: ScriptParameterRepresentation::Physical,
    };
    let targets = [
        ScriptBindingTarget::Signal {
            node: native,
            port: port("out"),
        },
        ScriptBindingTarget::AudioSignal {
            node: root,
            port: port("out"),
            layout: ScriptAudioLayout::Stereo,
            channel: ScriptAudioChannel::Right,
        },
        ScriptBindingTarget::Parameter {
            address: ScriptParameterAddress::Native {
                node: native,
                parameter: key("level"),
            },
            layer: ModulationParameterLayer::Automated,
            representation: ScriptParameterRepresentation::NormalizedDescriptor,
        },
        parameter(root),
        parameter(child),
        ScriptBindingTarget::Constant(ScriptBindingConstant::try_from(-0.0).unwrap()),
    ];
    ScriptBindingTable::new(
        targets
            .into_iter()
            .enumerate()
            .map(|(index, target)| ScriptBinding {
                selector: ScriptModuleSelector::new(
                    key(&format!("alias_{index}")),
                    ScriptModuleInstance::new(1),
                    key("out"),
                )
                .unwrap(),
                target,
            })
            .collect(),
    )
    .unwrap()
}
fn add_parameter_and_binding_families(
    mut data: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let script_id = mint(&mut batch);
    let script = ScriptDefinition::new(
        ScriptDomain::AudioMono,
        "param active = 0.5\nout = active".to_owned().into(),
        mint(&mut batch),
        ScriptParameterState::new(
            ScriptParameterHistory::empty()
                .reserve([key("active"), key("retired")])
                .unwrap(),
            vec![],
        )
        .unwrap(),
        ScriptBindingTable::empty(),
    );
    data.instruments[0].patch.graph.nodes.push(GraphNode {
        id: script_id,
        description: data.default_tuning.to_string(),
        definition: NodeDefinition::Script(script),
    });
    add_script_bindings_and_matrix_targets(&mut data, script_id);
    let absolute = AbsoluteTarget {
        owner: TargetOwner::Node(script_id),
        parameter: selector(),
    };
    data.automation.push(ProjectAutomationLane {
        id: mint(&mut batch),
        target: absolute.clone(),
        points: points(),
    });
    let Track::Instrument(track) = &mut data.tracks[0] else {
        panic!("instrument track")
    };
    track.automation.push(TrackAutomationLane {
        id: mint(&mut batch),
        target: TrackLaneTarget::Absolute(absolute),
        points: points(),
    });
    let control_track = mint(&mut batch);
    data.tracks.push(Track::Automation(AutomationTrack {
        id: control_track,
        metadata: metadata(),
        enabled: true,
        target: Some(TargetOwner::Node(script_id)),
        automation: vec![TrackAutomationLane {
            id: mint(&mut batch),
            target: TrackLaneTarget::ThisTarget(selector()),
            points: points(),
        }],
    }));
    add_relative_targets(&mut data, script_id, control_track, &mut batch);
    let mut grid = data.mod_grids[0].candidate();
    let ModGridConfig::Target { target, .. } = &mut grid
        .nodes
        .iter_mut()
        .find(|n| {
            matches!(
                n.config,
                ModGridConfig::Target {
                    target: ModGridTarget::Absolute(_),
                    ..
                }
            )
        })
        .unwrap()
        .config
    else {
        panic!("absolute grid target")
    };
    *target = ModGridTarget::Absolute(AbsoluteTarget {
        owner: TargetOwner::Node(script_id),
        parameter: selector(),
    });
    data.mod_grids[0] = ModGridDefinition::try_from(grid).unwrap();
    add_instrument_surface(&mut data, &mut batch);
    data.metadata.description = data.default_tuning.to_string();
    for instrument in &mut data.instruments {
        instrument.name = "Same display name".into();
    }
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (data, assets)
}
fn add_script_bindings_and_matrix_targets(data: &mut ProjectCandidate, script: NodeId) {
    let graph = &mut data.instruments[0].patch.graph;
    let native = graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    let matrix_index = graph
        .nodes
        .iter()
        .position(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    let NodeDefinition::ModMatrix(matrix) = &graph.nodes[matrix_index].definition else {
        panic!("matrix")
    };
    let mut slots = matrix.slots().to_vec();
    let child = slots[15].script.as_ref().unwrap().id();
    let bindings = binding_table(native, script, child);
    let child_definition = slots[15]
        .script
        .as_ref()
        .unwrap()
        .definition()
        .with_bindings(bindings.clone());
    let old_child = slots[15].script.as_ref().unwrap();
    slots[15].script = Some(
        perty_project::mod_matrix::ControlScriptNode::new(
            child,
            old_child.description().to_owned(),
            child_definition,
        )
        .unwrap(),
    );
    slots[0].source = Some(ModulationSource::Parameter {
        address: ModulationParameter {
            node: script,
            parameter: selector(),
        },
        layer: ModulationParameterLayer::PreviousResolved,
    });
    slots[0].destination = Some(ModulationParameter {
        node: script,
        parameter: selector(),
    });
    graph.nodes[matrix_index].definition = NodeDefinition::ModMatrix(Box::new(
        ModMatrixDefinition::new(matrix.grid_size(), slots).unwrap(),
    ));
    let node = graph.nodes.iter_mut().find(|n| n.id == script).unwrap();
    let NodeDefinition::Script(definition) = &node.definition else {
        panic!("script")
    };
    node.definition = NodeDefinition::Script(definition.with_bindings(bindings));
}
fn add_relative_targets(
    data: &mut ProjectCandidate,
    script: NodeId,
    track: TrackId,
    batch: &mut AllocationBatch,
) {
    let slot = mint(batch);
    let pattern = &mut data.patterns[0];
    pattern.node_slots.push(NodeBindingSlot {
        id: slot,
        name: "Same display name".into(),
    });
    pattern.automation.push(ClipLane {
        id: mint(batch),
        target: RelativeTarget::Node {
            slot,
            parameter: selector(),
        },
        points: vec![],
    });
    for placement in &mut data.placements {
        if let Placement::Pattern(p) = placement
            && p.pattern == pattern.id
        {
            p.node_bindings.push(NodeBinding {
                slot,
                node: Some(script),
            });
        }
    }
    let clip_slot = mint(batch);
    let clip = AutomationClip {
        id: mint(batch),
        name: "Same display name".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![NodeBindingSlot {
            id: clip_slot,
            name: "Same display name".into(),
        }],
        lanes: vec![
            ClipLane {
                id: mint(batch),
                target: RelativeTarget::Node {
                    slot: clip_slot,
                    parameter: selector(),
                },
                points: vec![],
            },
            ClipLane {
                id: mint(batch),
                target: RelativeTarget::ThisTarget(selector()),
                points: vec![],
            },
        ],
    };
    data.placements
        .push(Placement::Automation(AutomationPlacement {
            id: mint(batch),
            clip: clip.id,
            track,
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Clip,
            node_bindings: vec![NodeBinding {
                slot: clip_slot,
                node: Some(script),
            }],
        }));
    data.automation_clips.push(clip);
}
fn add_instrument_surface(data: &mut ProjectCandidate, batch: &mut AllocationBatch) {
    let instance = &data.instruments[0];
    let a = instance.patch.graph.nodes[0].id;
    let b = instance.channel.inserts.nodes[0].id;
    let position = CanvasPosition {
        x: CanvasCoordinate::try_from(1.25).unwrap(),
        y: CanvasCoordinate::try_from(-2.5).unwrap(),
    };
    let graphs = [instance.patch.graph.id, instance.channel.inserts.id];
    let old: Vec<_> = data
        .editor
        .layouts
        .iter()
        .filter(|layout| layout.scope.graph().is_some_and(|id| graphs.contains(&id)))
        .cloned()
        .collect();
    data.editor
        .layouts
        .retain(|layout| !layout.scope.graph().is_some_and(|id| graphs.contains(&id)));
    let nodes = old
        .iter()
        .flat_map(|layout| layout.nodes.iter().cloned())
        .collect();
    let mut groups: Vec<_> = old
        .iter()
        .flat_map(|layout| layout.groups.iter().cloned())
        .collect();
    groups.push(ModuleGroup {
        id: mint(batch),
        name: "Same display name".into(),
        color: None,
        position,
        collapsed: true,
        members: vec![b, a],
        inputs: vec![ExposedPort {
            label: "Same display name".into(),
            node: a,
            port: port("in"),
        }],
        outputs: vec![ExposedPort {
            label: "Same display name".into(),
            node: b,
            port: port("out"),
        }],
    });
    data.editor.layouts.push(GraphLayout {
        version: EditorLayoutVersion,
        id: mint(batch),
        scope: EditorLayoutScope::Instrument {
            instrument: instance.id,
        },
        nodes,
        viewport: old.first().and_then(|layout| layout.viewport),
        groups,
    });
}

// Controlled-fixture inspection, never a production reference parser. Numeric
// free text and Script-local parameter IDs are deliberately present as traps.
fn identity_role(path: &str, key: &str) -> Option<bool> {
    if path.contains("/parameter_state/") {
        return None;
    }
    if key == "id" || key == "state" {
        return Some(true);
    }
    [
        "channel",
        "instance",
        "instrument",
        "patch",
        "bus",
        "target",
        "sample",
        "map",
        "tuning",
        "default_tuning",
        "from",
        "to",
        "node",
        "graph",
        "note_graph",
        "pattern",
        "track",
        "clip",
        "slot",
        "focused_instrument",
        "note",
        "note_order",
        "effect_order",
        "insert_order",
        "members",
        "assigned_tracks",
    ]
    .contains(&key)
    .then_some(false)
}
fn identity_paths(
    value: &Value,
    path: &str,
    key: &str,
    declarations: &mut BTreeMap<String, String>,
    references: &mut Vec<String>,
) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                identity_paths(
                    value,
                    &format!("{path}/{key}"),
                    key,
                    declarations,
                    references,
                );
            }
        }
        Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                identity_paths(
                    value,
                    &format!("{path}/{index}"),
                    key,
                    declarations,
                    references,
                );
            }
        }
        Value::String(text) if text.parse::<EntityOrdinal>().is_ok() => {
            match identity_role(path, key) {
                Some(true) => {
                    assert!(
                        declarations.insert(text.clone(), path.into()).is_none(),
                        "duplicate declaration {path}"
                    );
                }
                Some(false) => references.push(path.into()),
                None => {}
            }
        }
        _ => {}
    }
}
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(4))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(1);
            Ok(())
        })
        .unwrap()
}

#[test]
fn each_joined_reference_refuses_missing_and_wrong_kind_identities_before_owner_publication() {
    let (candidate, assets) = full_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, candidate, assets);
    let before = owner.snapshot();
    let value = serde_json::to_value(before.document()).unwrap();
    let mut references = vec![];
    identity_paths(&value, "", "", &mut BTreeMap::new(), &mut references);
    let census = before.document().identity_table().unwrap();
    let entities: BTreeMap<_, _> = census
        .identities()
        .map(|entity| (entity.ordinal().to_string(), entity.kind()))
        .collect();
    for path in references {
        let original = value.pointer(&path).unwrap().as_str().unwrap();
        let kind = entities[original];
        let foreign = entities
            .iter()
            .find(|(_, other)| **other != kind)
            .unwrap()
            .0;
        for replacement in [&u64::MAX.to_string(), foreign] {
            let mut bad = value.clone();
            *bad.pointer_mut(&path).unwrap() = json!(replacement);
            let input = bad.to_string();
            if let Ok(candidate) = serde_json::from_value::<ProjectCandidate>(bad) {
                assert!(
                    owner
                        .prepare(
                            before.revision().expected(),
                            candidate,
                            before.assets().clone()
                        )
                        .is_err(),
                    "owner admitted {path}"
                );
            }
            assert!(
                ProjectDocument::decode_json(
                    &input,
                    before.assets(),
                    perty_project::json::CanonicalJsonLimits {
                        bytes: perty_project::json::CanonicalJsonBytes::new(input.len()),
                        depth: perty_project::json::CanonicalJsonDepth::MAX,
                    }
                )
                .is_err(),
                "unvalidated reference {path}"
            );
            assert!(owner.is_current(&before));
        }
    }
}

/// A Mod Matrix takes its own Scripts along, so what they look up in it does not keep it.
#[test]
fn what_a_module_refers_to_within_itself_does_not_keep_it() {
    let (candidate, _) = full_fixture();
    let nodes = &candidate.instruments[0].patch.graph.nodes;
    let matrix = nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    let uses = candidate.uses(matrix.id).unwrap();
    let by = |field| uses.iter().any(|found| found.field == field);
    assert!(by("script.binding.target"), "{uses:?}");
    assert!(!by("mod_matrix.script.binding.target"), "{uses:?}");
}

//! Joined current-schema reference/copy evidence, independent of audio support.
use super::*;
use perty_project::{
    authoring::{copy::*, revision::*},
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
use std::collections::{BTreeMap, BTreeSet};

fn selector() -> ParameterSelector {
    ScriptParameterId::new(1).into()
}
fn full_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = complete_copy_conformance::all_fixture();
    let (candidate, assets) = native_configuration_conformance::enrich(candidate, assets);
    let (candidate, assets) = mod_matrix_conformance::enrich(candidate, assets);
    let (candidate, assets) = mod_grid_root_conformance::enrich(candidate, assets);
    add_parameter_and_binding_families(candidate, assets)
}
fn assert_catalog(data: &ProjectCandidate) {
    assert!(!data.note_graphs.is_empty());
    assert!(!data.mod_grids.is_empty());
    assert!(!data.patterns.is_empty() && !data.automation_clips.is_empty());
    assert!(
        data.placements
            .iter()
            .any(|p| matches!(p, Placement::Automation(_)))
    );
    assert!(
        data.editor
            .layouts
            .iter()
            .any(|l| matches!(l.scope, EditorLayoutScope::Instrument { .. }))
    );
    for graph in [
        &data.instruments[0].patch.graph,
        &data.instruments[0].channel.inserts,
        &data.master.effects,
        &data.returns[0].effects,
    ] {
        let native: BTreeSet<_> = graph
            .nodes
            .iter()
            .map(|node| {
                serde_json::to_value(&node.definition)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .keys()
                    .next()
                    .unwrap()
                    .clone()
            })
            .collect();
        for (name, _) in native_configurations::cases() {
            assert!(native.contains(name), "missing {name}");
        }
        let matrix = graph
            .nodes
            .iter()
            .find_map(|n| {
                if let NodeDefinition::ModMatrix(m) = &n.definition {
                    Some(m)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(
            matrix.slots().iter().filter(|s| s.script.is_some()).count(),
            16
        );
    }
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
fn compare_fields(
    old: &Value,
    new: &Value,
    path: &str,
    key: &str,
    mapping: &BTreeMap<String, String>,
) {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(
                a.keys().collect::<Vec<_>>(),
                b.keys().collect::<Vec<_>>(),
                "{path}"
            );
            for (key, old) in a {
                compare_fields(old, &b[key], &format!("{path}/{key}"), key, mapping);
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (index, (old, new)) in a.iter().zip(b).enumerate() {
                compare_fields(old, new, &format!("{path}/{index}"), key, mapping);
            }
        }
        (Value::String(a), Value::String(b))
            if identity_role(path, key).is_some() && a.parse::<EntityOrdinal>().is_ok() =>
        {
            assert_eq!(mapping.get(a), Some(b), "{path}")
        }
        (Value::Number(a), Value::Number(b)) => {
            assert_eq!(a, b, "{path}");
            if a.is_f64() || b.is_f64() {
                assert_eq!(
                    a.as_f64().map(f64::to_bits),
                    b.as_f64().map(f64::to_bits),
                    "{path}"
                );
            }
        }
        _ => assert_eq!(old, new, "{path}"),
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
fn joined_current_root_copy_remaps_all_declarations_and_reference_families_without_changing_literals()
 {
    let (candidate, assets) = full_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, candidate, assets);
    let source = owner.snapshot();
    assert_catalog(source.document().data());
    let original_bytes = serde_json::to_vec(source.document()).unwrap();
    let source_json = serde_json::to_value(source.document()).unwrap();
    let mut declarations = BTreeMap::new();
    let mut references = vec![];
    identity_paths(&source_json, "", "", &mut declarations, &mut references);
    let census = source.document().identity_table().unwrap();
    let closure = census
        .owned_closure(complete_copy_conformance::all_roots(
            source.document().data(),
        ))
        .unwrap();
    let entities: Vec<_> = closure.entities().collect();
    assert_eq!(
        declarations.keys().cloned().collect::<BTreeSet<_>>(),
        entities.iter().map(|e| e.ordinal().to_string()).collect()
    );
    assert!(
        references.len() > 150,
        "joined references: {}",
        references.len()
    );
    eprintln!(
        "joined reference copy: {} declarations, {} reference paths",
        declarations.len(),
        references.len()
    );
    let copied = registry
        .copy_independent_with(
            source.clone(),
            &[],
            complete_copy_conformance::limits(),
            |bytes| {
                bytes.fill(42);
                Ok(())
            },
            |bytes| {
                bytes.fill(2);
                Ok(())
            },
        )
        .unwrap();
    let target = copied.snapshot();
    let target_census = target.document().identity_table().unwrap();
    let target_closure = target_census
        .owned_closure(complete_copy_conformance::all_roots(
            target.document().data(),
        ))
        .unwrap();
    let mapping: BTreeMap<_, _> = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| {
            let new = u64::try_from(index).unwrap() + 5;
            assert_eq!(
                target_closure
                    .entities()
                    .find(|id| id.ordinal().as_u64() == new)
                    .unwrap()
                    .kind(),
                entity.kind()
            );
            (entity.ordinal().to_string(), new.to_string())
        })
        .collect();
    let mut old = source_json;
    let mut new = serde_json::to_value(target.document()).unwrap();
    old.as_object_mut().unwrap().remove("allocation");
    new.as_object_mut().unwrap().remove("allocation");
    compare_fields(&old, &new, "", "", &mapping);
    assert_ne!(
        source.document().data().allocation.namespace(),
        target.document().data().allocation.namespace()
    );
    assert_eq!(target_closure.entities().count(), entities.len());
    assert_relative_script_lookup(target.document());
    let text = serde_json::to_string(target.document()).unwrap();
    let restored = ProjectDocument::decode_json(
        &text,
        target.assets(),
        perty_project::json::CanonicalJsonLimits {
            bytes: perty_project::json::CanonicalJsonBytes::new(text.len()),
            depth: perty_project::json::CanonicalJsonDepth::MAX,
        },
    )
    .unwrap();
    assert_eq!(restored.data(), target.document().data());
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        original_bytes
    );
    for old in source.assets().iter() {
        assert_eq!(
            target
                .assets()
                .iter()
                .find(|new| new.id() == old.id())
                .unwrap()
                .bytes(),
            old.bytes()
        );
    }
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
    let closure = census
        .owned_closure(complete_copy_conformance::all_roots(
            before.document().data(),
        ))
        .unwrap();
    let entities: BTreeMap<_, _> = closure
        .entities()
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

#[path = "note_rack_fixture.rs"]
mod empty_destination;

fn selected_root_projection(value: &mut Value, selected: &BTreeSet<String>) {
    fn entity_id(value: &Value) -> &str {
        if let Some(id) = value.get("id") {
            return id.as_str().unwrap();
        }
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), 1);
        entity_id(object.values().next().unwrap())
    }
    for pointer in [
        "/tunings",
        "/patterns",
        "/note_graphs",
        "/mod_grids",
        "/automation_clips",
        "/placements",
        "/instruments",
        "/tracks",
        "/returns",
        "/automation",
        "/sampling/samples",
        "/sampling/maps",
        "/transport/sections",
        "/editor/layouts",
    ] {
        value
            .pointer_mut(pointer)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .retain(|entity| selected.contains(entity_id(entity)));
    }
    value.as_object_mut().unwrap().remove("allocation");
}

#[test]
fn joined_current_root_import_publishes_one_mapping_and_keeps_the_old_snapshot() {
    let (candidate, assets) = full_fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, candidate, assets);
    let source = source_owner.snapshot();
    let (candidate, assets) = empty_destination::fixture();
    let mut destination = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(3);
            Ok(())
        })
        .unwrap();
    let before = destination.snapshot();
    let old_bytes = serde_json::to_vec(before.document()).unwrap();
    let plan = destination
        .plan_copy_identities(
            source.clone(),
            complete_copy_conformance::all_roots(source.document().data()),
        )
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    for instance in &source.document().data().instruments {
        if matches!(
            instance.performance.tuning,
            TuningSelection::ProjectDefault { .. }
        ) {
            bindings
                .bind_default_tuning(instance.id, DefaultTuningCopy::FollowDestinationDefault)
                .unwrap();
        }
    }
    let prepared = destination
        .prepare_copy(
            &plan,
            &bindings,
            CopyPolicies {
                project: RootProjectIntentCopy::CopySource,
                master: MasterBusCopy::ReplaceSelectedSource,
                clock: TransportClockCopy::CopySource,
                editor: EditorProjectIntentCopy::CopySource,
            },
            complete_copy_conformance::limits(),
        )
        .unwrap();
    assert!(destination.is_current(&before));
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot();
    let mapping: BTreeMap<_, _> = plan
        .mappings()
        .map(|(old, new)| (old.ordinal().to_string(), new.ordinal().to_string()))
        .collect();
    let selected: BTreeSet<_> = mapping.values().cloned().collect();
    let mut target = serde_json::to_value(current.document()).unwrap();
    selected_root_projection(&mut target, &selected);
    let mut old = serde_json::to_value(source.document()).unwrap();
    old.as_object_mut().unwrap().remove("allocation");
    compare_fields(&old, &target, "", "", &mapping);
    assert_eq!(serde_json::to_vec(before.document()).unwrap(), old_bytes);
    assert!(source_owner.is_current(&source));
    assert_relative_script_lookup(current.document());
}

fn assert_relative_script_lookup(document: &ProjectDocument) {
    let data = document.data();
    let clip = data.automation_clips.iter().find(|clip| clip.lanes.iter().any(|lane| matches!(&lane.target, RelativeTarget::ThisTarget(parameter) if *parameter == selector()))).unwrap();
    let placement = data
        .placements
        .iter()
        .find(|placement| matches!(placement, Placement::Automation(p) if p.clip == clip.id))
        .unwrap();
    let track = data
        .tracks
        .iter()
        .find(|track| track.id() == placement.track())
        .unwrap();
    let Track::Automation(track) = track else {
        panic!("explicit control track")
    };
    let Some(TargetOwner::Node(script)) = track.target else {
        panic!("explicit Script owner")
    };
    assert_eq!(
        document
            .resolve_clip_target(placement.id(), clip.lanes[1].id)
            .unwrap(),
        ClipTargetResolution::Resolved(ResolvedClipTarget::BoundTarget {
            owner: TargetOwner::Node(script),
            parameter: selector()
        })
    );
}

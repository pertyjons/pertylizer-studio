//! Binding reference qualification against actual validated Project documents.

use super::*;
use perty_project::choices::ModMatrixGridSize;
use perty_project::{
    mod_matrix::{
        ControlScriptNode, ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot,
        ModulationParameterLayer,
    },
    script_bindings::*,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory, ScriptParameterId},
};

pub(super) struct BindingFixture {
    pub(super) document: ProjectDocument,
    pub(super) assets: CanonicalAssets,
    graph: GraphId,
    pub(super) root: NodeId,
    native: NodeId,
    pub(super) child: NodeId,
    foreign: NodeId,
    note_node: NodeId,
    note_script: NodeId,
}
fn key(value: &str) -> ParameterKey {
    ParameterKey::try_from(value.to_owned()).unwrap()
}
fn port() -> PortKey {
    PortKey::try_from("out".to_owned()).unwrap()
}
fn row(target: ScriptBindingTarget) -> ScriptBinding {
    ScriptBinding {
        selector: ScriptModuleSelector::new(key("alias"), ScriptModuleInstance::new(1), key("out"))
            .unwrap(),
        target,
    }
}
fn table(target: ScriptBindingTarget) -> ScriptBindingTable {
    ScriptBindingTable::new(vec![row(target)]).unwrap()
}
fn parameter(node: NodeId, dynamic: bool) -> ScriptBindingTarget {
    ScriptBindingTarget::Parameter {
        address: if dynamic {
            ScriptParameterAddress::Script {
                node,
                parameter: ScriptParameterId::new(0),
            }
        } else {
            ScriptParameterAddress::Native {
                node,
                parameter: key("a"),
            }
        },
        layer: ModulationParameterLayer::Base,
        representation: ScriptParameterRepresentation::Physical,
    }
}
pub(super) fn binding_fixture() -> BindingFixture {
    let (candidate, assets, root) = saved_script_fixture();
    let (mut candidate, assets) = add_note_grid_fixture(candidate, assets);
    let authority = AllocationAuthority::open(candidate.allocation);
    let mut batch = authority.begin();
    let child = mint(&mut batch);
    let state = mint(&mut batch);
    let parent = mint(&mut batch);
    let child_definition = ScriptDefinition::new(
        ScriptDomain::Control,
        "out = 0".to_owned().into(),
        state,
        ScriptParameterState::new(
            ScriptParameterHistory::empty()
                .reserve([key("retired")])
                .unwrap(),
            vec![],
        )
        .unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    let slots = (0_u8..16)
        .map(|position| ModMatrixSlot {
            position: ModMatrixPosition::try_from(position).unwrap(),
            source: None,
            destination: None,
            amount: serde_json::from_str("0").unwrap(),
            enabled: false,
            script: if position == 15 {
                Some(
                    ControlScriptNode::new(
                        child,
                        "Hidden child".to_owned(),
                        child_definition.clone(),
                    )
                    .unwrap(),
                )
            } else {
                None
            },
        })
        .collect();
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: parent,
        description: "Real child owner".to_owned(),
        definition: NodeDefinition::ModMatrix(Box::new(
            ModMatrixDefinition::new(ModMatrixGridSize::Grid1x1, slots).unwrap(),
        )),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let graph = candidate.instruments[0].patch.graph.id;
    let native = candidate.instruments[0].patch.graph.nodes[0].id;
    let foreign = candidate.master.effects.nodes[0].id;
    let note_node = candidate.note_graphs[0].nodes[0].id;
    let note_script = candidate.note_graphs[0]
        .nodes
        .iter()
        .find(|node| {
            matches!(
                node.config,
                perty_project::note_grid::NoteGridConfig::Script { .. }
            )
        })
        .unwrap()
        .id;
    BindingFixture {
        document: candidate.validate(&assets).unwrap(),
        assets,
        graph,
        root,
        native,
        child,
        foreign,
        note_node,
        note_script,
    }
}

#[test]
fn binding_targets_require_real_graph_ownership_and_typed_script_knobs() {
    let f = binding_fixture();
    for node in [f.root, f.child] {
        table(parameter(node, true))
            .validate_targets(&f.document, f.graph)
            .unwrap();
        assert!(
            matches!(table(parameter(node, false)).validate_targets(&f.document, f.graph),
            Err(ScriptBindingError::NativeParameterOnScript { node: bad }) if bad == node)
        );
        let bad = ScriptBindingTarget::Parameter {
            address: ScriptParameterAddress::Script {
                node,
                parameter: ScriptParameterId::new(100),
            },
            layer: ModulationParameterLayer::PreviousResolved,
            representation: ScriptParameterRepresentation::NormalizedDescriptor,
        };
        assert!(matches!(
            table(bad).validate_targets(&f.document, f.graph),
            Err(ScriptBindingError::UnreservedParameter { .. })
        ));
    }
    table(parameter(f.native, false))
        .validate_targets(&f.document, f.graph)
        .unwrap();
    assert!(matches!(
        table(parameter(f.native, true)).validate_targets(&f.document, f.graph),
        Err(ScriptBindingError::ScriptParameterTarget { .. })
    ));
    for node in [
        f.child,
        f.foreign,
        f.note_node,
        f.note_script,
        NodeId::try_from(u64::MAX).unwrap(),
    ] {
        let target = table(ScriptBindingTarget::Signal { node, port: port() });
        // No Module input is active. Validation must still see the retained row.
        assert!(target.resolve_compiled_modules(&[]).unwrap().is_empty());
        assert!(matches!(target.validate_targets(&f.document, f.graph),
            Err(ScriptBindingError::RootTarget { node: bad }) if bad == node));
        let target = table(ScriptBindingTarget::AudioSignal {
            node,
            port: port(),
            layout: ScriptAudioLayout::Mono,
            channel: ScriptAudioChannel::Mono,
        });
        assert!(target.validate_targets(&f.document, f.graph).is_err());
    }
    for target in [
        parameter(f.foreign, false),
        parameter(f.note_node, false),
        parameter(f.note_script, false),
        parameter(f.note_script, true),
        parameter(f.foreign, true),
    ] {
        assert!(
            table(target)
                .validate_targets(&f.document, f.graph)
                .is_err()
        );
    }
    let missing_graph = GraphId::try_from(u64::MAX).unwrap();
    assert!(matches!(
        table(parameter(f.root, true)).validate_targets(&f.document, missing_graph),
        Err(ScriptBindingError::Graph { .. })
    ));
}

#[test]
fn target_validation_follows_ids_after_reload_reorder_and_child_exchange() {
    let f = binding_fixture();
    let bindings = table(parameter(f.child, true));
    let mut candidate = f.document.candidate();
    candidate.instruments[0].patch.graph.nodes.reverse();
    for node in &mut candidate.instruments[0].patch.graph.nodes {
        if let NodeDefinition::ModMatrix(matrix) = &node.definition {
            let mut slots = matrix.slots().to_vec();
            let child = slots[15].script.take();
            slots[0].script = child;
            node.definition = NodeDefinition::ModMatrix(Box::new(
                ModMatrixDefinition::new(matrix.grid_size(), slots).unwrap(),
            ));
        }
    }
    let encoded = serde_json::to_vec(&candidate).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&encoded)
        .unwrap()
        .validate(&f.assets)
        .unwrap();
    bindings.validate_targets(&restored, f.graph).unwrap();
    let mut deleted = restored.candidate();
    deleted.instruments[0]
        .patch
        .graph
        .nodes
        .retain(|node| !matches!(node.definition, NodeDefinition::ModMatrix(_)));
    let deleted = deleted.validate(&f.assets).unwrap();
    assert!(bindings.validate_targets(&deleted, f.graph).is_err());
    bindings.validate_targets(&f.document, f.graph).unwrap();
}

#[test]
fn authored_audio_expectation_survives_target_layout_edits_for_later_admission() {
    let f = binding_fixture();
    let bindings = table(ScriptBindingTarget::AudioSignal {
        node: f.root,
        port: port(),
        layout: ScriptAudioLayout::Stereo,
        channel: ScriptAudioChannel::Right,
    });
    // This table retains the expectation even while the target is Control.
    // Execution admission must reject an incompatible actual port; editing does
    // not rewrite or discard the authored expectation.
    bindings.validate_targets(&f.document, f.graph).unwrap();
    let before = serde_json::to_vec(&bindings).unwrap();
    let mut candidate = f.document.candidate();
    let old = script_definition(&candidate, f.root);
    let changed = ScriptDefinition::new(
        ScriptDomain::AudioMono,
        "out = 1".to_owned().into(),
        old.state(),
        old.parameter_state().clone(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    replace_script(&mut candidate, f.root, changed);
    let changed = candidate.validate(&f.assets).unwrap();
    bindings.validate_targets(&changed, f.graph).unwrap();
    assert_eq!(serde_json::to_vec(&bindings).unwrap(), before);
}

#[test]
fn dynamic_child_target_scope_follows_its_real_parents_graph() {
    let f = binding_fixture();
    let bindings = table(parameter(f.child, true));
    let foreign_graph = f.document.data().master.effects.id;
    assert!(
        bindings
            .validate_targets(&f.document, foreign_graph)
            .is_err()
    );
    let mut candidate = f.document.candidate();
    let patch = &mut candidate.instruments[0].patch.graph;
    let index = patch
        .nodes
        .iter()
        .position(|node| matches!(node.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    let parent = patch.nodes.remove(index);
    candidate.master.effect_order.push(parent.id);
    candidate.master.effects.nodes.push(parent);
    let moved = candidate.validate(&f.assets).unwrap();
    assert!(bindings.validate_targets(&moved, f.graph).is_err());
    bindings.validate_targets(&moved, foreign_graph).unwrap();
    for target in [
        parameter(f.child, false),
        ScriptBindingTarget::Signal {
            node: f.child,
            port: port(),
        },
    ] {
        assert!(
            table(target)
                .validate_targets(&moved, foreign_graph)
                .is_err()
        );
    }
}

pub(super) fn edit_child(
    candidate: &mut ProjectCandidate,
    id: NodeId,
    edit: impl FnOnce(&ScriptDefinition) -> ScriptDefinition,
) {
    for node in &mut candidate.instruments[0].patch.graph.nodes {
        if let NodeDefinition::ModMatrix(matrix) = &node.definition {
            let mut slots = matrix.slots().to_vec();
            if let Some(slot) = slots
                .iter_mut()
                .find(|slot| slot.script.as_ref().is_some_and(|child| child.id() == id))
            {
                let old = slot.script.as_ref().unwrap();
                slot.script = Some(
                    ControlScriptNode::new(
                        id,
                        old.description().to_owned(),
                        edit(old.definition()),
                    )
                    .unwrap(),
                );
                node.definition = NodeDefinition::ModMatrix(Box::new(
                    ModMatrixDefinition::new(matrix.grid_size(), slots).unwrap(),
                ));
                return;
            }
        }
    }
    panic!("child fixture is absent")
}
fn attach(
    candidate: &mut ProjectCandidate,
    f: &BindingFixture,
    owner: NodeId,
    bindings: ScriptBindingTable,
) {
    if owner == f.root {
        let changed = script_definition(candidate, owner).with_bindings(bindings);
        replace_script(candidate, owner, changed);
    } else {
        edit_child(candidate, owner, |old| old.with_bindings(bindings));
    }
}
fn rich(f: &BindingFixture) -> ScriptBindingTable {
    let targets = vec![
        ScriptBindingTarget::Signal {
            node: f.native,
            port: port(),
        },
        ScriptBindingTarget::AudioSignal {
            node: f.root,
            port: port(),
            layout: ScriptAudioLayout::Stereo,
            channel: ScriptAudioChannel::Right,
        },
        ScriptBindingTarget::Parameter {
            address: ScriptParameterAddress::Native {
                node: f.native,
                parameter: key("level"),
            },
            layer: ModulationParameterLayer::Automated,
            representation: ScriptParameterRepresentation::NormalizedDescriptor,
        },
        parameter(f.root, true),
        parameter(f.child, true),
        ScriptBindingTarget::Constant(ScriptBindingConstant::try_from(-0.0).unwrap()),
    ];
    ScriptBindingTable::new(
        targets
            .into_iter()
            .enumerate()
            .map(|(index, target)| ScriptBinding {
                selector: ScriptModuleSelector::new(
                    key(&format!("binding_{index}")),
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
fn bound_candidate(f: &BindingFixture) -> ProjectCandidate {
    let mut candidate = f.document.candidate();
    for owner in [f.root, f.child] {
        attach(&mut candidate, f, owner, rich(f));
    }
    let changed = script_definition(&candidate, f.root)
        .with_values(vec![super::script_parameter_values_conformance::row(
            0, 0.75,
        )])
        .unwrap();
    replace_script(&mut candidate, f.root, changed);
    edit_child(&mut candidate, f.child, |old| {
        old.with_values(vec![super::script_parameter_values_conformance::row(
            0, -0.0,
        )])
        .unwrap()
    });
    candidate
}
fn open(
    registry: &mut perty_project::authoring::revision::OpenInstanceRegistry,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
    token: u8,
) -> perty_project::authoring::revision::DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(token);
            Ok(())
        })
        .unwrap()
}

#[test]
fn persisted_root_and_hidden_child_bindings_are_required_closed_and_versioned() {
    let f = binding_fixture();
    let document = bound_candidate(&f).validate(&f.assets).unwrap();
    let bytes = serde_json::to_vec(&document).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&bytes)
        .unwrap()
        .validate(&f.assets)
        .unwrap();
    assert_eq!(document, restored);
    assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
    for owner in [f.root, f.child] {
        assert_eq!(
            saved_script_definition(restored.data(), owner).bindings(),
            &rich(&f)
        );
    }
    fn definitions(value: &Value, path: String, result: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if map.contains_key("parameter_state") && map.contains_key("domain") {
                    result.push(path.clone());
                }
                for (key, value) in map {
                    definitions(value, format!("{path}/{key}"), result);
                }
            }
            Value::Array(rows) => {
                for (index, value) in rows.iter().enumerate() {
                    definitions(value, format!("{path}/{index}"), result);
                }
            }
            _ => {}
        }
    }
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let mut paths = vec![];
    definitions(&value, String::new(), &mut paths);
    assert_eq!(paths.len(), 2);
    for path in paths {
        assert_eq!(value.pointer(&path).unwrap()["version"], json!(2));
        for alteration in 0..5 {
            let mut bad = value.clone();
            let definition = bad.pointer_mut(&path).unwrap();
            match alteration {
                0 => {
                    definition["version"] = json!(1);
                    definition.as_object_mut().unwrap().remove("bindings");
                }
                1 => {
                    definition.as_object_mut().unwrap().remove("bindings");
                }
                2 => {
                    definition["bindings"]["unknown"] = json!(true);
                }
                3 => {
                    definition["bindings"]["rows"][0]["unknown"] = json!(true);
                }
                _ => {
                    definition["bindings"]["rows"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("target");
                }
            }
            assert!(
                serde_json::from_str::<ProjectCandidate>(&bad.to_string()).is_err(),
                "{path}: {alteration}"
            );
        }
    }
}

#[test]
fn every_persisted_binding_validates_in_its_actual_root_or_child_owner_graph() {
    let f = binding_fixture();
    for owner in [f.root, f.child] {
        for target in [
            ScriptBindingTarget::Signal {
                node: f.foreign,
                port: port(),
            },
            ScriptBindingTarget::Signal {
                node: f.child,
                port: port(),
            },
            parameter(f.root, false),
            parameter(f.child, false),
            parameter(f.note_script, true),
            ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Script {
                    node: f.child,
                    parameter: ScriptParameterId::new(99),
                },
                layer: ModulationParameterLayer::Base,
                representation: ScriptParameterRepresentation::Physical,
            },
        ] {
            let mut candidate = f.document.candidate();
            attach(&mut candidate, &f, owner, table(target));
            assert!(
                matches!(candidate.validate(&f.assets), Err(DocumentError::ScriptBinding { owner: bad, .. }) if bad == owner)
            );
        }
        let mut candidate = f.document.candidate();
        attach(
            &mut candidate,
            &f,
            owner,
            table(ScriptBindingTarget::Signal {
                node: NodeId::try_from(u64::MAX).unwrap(),
                port: port(),
            }),
        );
        assert!(matches!(
            candidate.validate(&f.assets),
            Err(DocumentError::Reference { .. })
        ));
    }
}

#[test]
fn owner_refuses_deletion_with_hidden_dependents_and_restores_historical_bindings_only() {
    use perty_project::authoring::revision::{
        OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
    };
    let f = binding_fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let mut owner = open(&mut registry, bound_candidate(&f), f.assets.clone(), 1);
    let original = owner.snapshot();
    let bytes = serde_json::to_vec(original.document()).unwrap();
    let mut bad = original.document().candidate();
    bad.instruments[0]
        .patch
        .graph
        .nodes
        .retain(|node| !matches!(node.definition, NodeDefinition::ModMatrix(_)));
    assert!(
        owner
            .prepare(
                original.revision().expected(),
                bad,
                original.assets().clone()
            )
            .is_err()
    );
    assert!(owner.is_current(&original));
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        bytes
    );

    let mut later = original.document().candidate();
    let changed = script_definition(&later, f.root)
        .stage_source(
            "invalid but editable source".to_owned().into(),
            [key("future")],
        )
        .unwrap();
    assert_eq!(changed.bindings(), &rich(&f));
    replace_script(&mut later, f.root, changed);
    edit_child(&mut later, f.child, |old| {
        let changed = old
            .stage_source("also invalid".to_owned().into(), [key("future_child")])
            .unwrap();
        assert_eq!(changed.bindings(), &rich(&f));
        changed
    });
    for id in [f.root, f.child] {
        attach(&mut later, &f, id, ScriptBindingTable::empty());
    }
    let prepared = owner
        .prepare(
            original.revision().expected(),
            later,
            original.assets().clone(),
        )
        .unwrap();
    let later = owner.commit(prepared).unwrap().snapshot().clone();
    let mut removed = later.document().candidate();
    removed.instruments[0].patch.graph.nodes.retain(|node| {
        node.id != f.root && !matches!(node.definition, NodeDefinition::ModMatrix(_))
    });
    let prepared = owner
        .prepare(later.revision().expected(), removed, later.assets().clone())
        .unwrap();
    let removed = owner.commit(prepared).unwrap().snapshot().clone();
    let prepared = owner
        .prepare(
            removed.revision().expected(),
            original.document().candidate(),
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(prepared).unwrap().snapshot().clone();
    for id in [f.root, f.child] {
        let old = saved_script_definition(original.document().data(), id);
        let new = saved_script_definition(restored.document().data(), id);
        assert_eq!(new.bindings(), old.bindings());
        assert_eq!(
            new.parameter_state().values(),
            old.parameter_state().values()
        );
        assert_eq!(new.state(), old.state());
    }
    assert!(
        saved_script_definition(restored.document().data(), f.root)
            .parameters()
            .get(&key("future"))
            .is_some()
    );
    assert!(
        saved_script_definition(restored.document().data(), f.child)
            .parameters()
            .get(&key("future_child"))
            .is_some()
    );
    let prepared = owner
        .prepare(
            restored.revision().expected(),
            restored.document().candidate(),
            restored.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
}

fn expected_table(
    original: &ScriptBindingTable,
    mut map: impl FnMut(NodeId) -> NodeId,
) -> ScriptBindingTable {
    // Independent serialized-field oracle: only the explicitly named global
    // `node` fields change. Local parameter IDs and lexical selectors never do.
    fn rewrite(value: &mut Value, map: &mut impl FnMut(NodeId) -> NodeId) {
        match value {
            Value::Object(object) => {
                for (key, value) in object {
                    if key == "node" {
                        let id = serde_json::from_value::<NodeId>(value.clone()).unwrap();
                        *value = serde_json::to_value(map(id)).unwrap();
                    } else {
                        rewrite(value, map);
                    }
                }
            }
            Value::Array(rows) => {
                for value in rows {
                    rewrite(value, map);
                }
            }
            _ => {}
        }
    }
    let mut value = serde_json::to_value(original).unwrap();
    rewrite(&mut value, &mut map);
    serde_json::from_value(value).unwrap()
}

#[test]
fn central_graph_copy_remaps_root_and_child_bindings_without_external_rebinding() {
    use perty_project::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};
    let f = binding_fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let owner = open(&mut registry, bound_candidate(&f), f.assets.clone(), 1);
    let source = owner.snapshot();
    let plan = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(f.graph)])
        .unwrap();
    let graph = plan
        .copy_dsp_graph(f.graph, &plan.reference_bindings().unwrap())
        .unwrap();
    let mapped = |id| plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap();
    let new_root = graph
        .graph()
        .nodes
        .iter()
        .find(|node| node.id == mapped(f.root))
        .unwrap();
    let NodeDefinition::Script(script) = &new_root.definition else {
        panic!("copied root Script")
    };
    assert_eq!(script.bindings(), &expected_table(&rich(&f), mapped));
    let child = graph
        .graph()
        .nodes
        .iter()
        .find_map(|node| match &node.definition {
            NodeDefinition::ModMatrix(matrix) => matrix
                .slots()
                .iter()
                .filter_map(|slot| slot.script.as_ref())
                .find(|child| child.id() == mapped(f.child)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        child.definition().bindings(),
        &expected_table(&rich(&f), mapped)
    );
    assert_eq!(
        script.bindings().referenced_nodes().count()
            + child.definition().bindings().referenced_nodes().count(),
        10
    );
    assert!(owner.is_current(&source));
}

#[test]
fn full_import_publishes_binding_targets_owned_by_the_imported_graph() {
    use perty_project::authoring::{
        copy::{
            CopyPolicies, DefaultTuningCopy, EditorProjectIntentCopy, MasterBusCopy,
            RootProjectIntentCopy, TransportClockCopy,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    };
    let f = binding_fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let source_owner = open(&mut registry, bound_candidate(&f), f.assets.clone(), 1);
    let source = source_owner.snapshot();
    let (candidate, assets) =
        fixture_with_allocation(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let mut destination = open(&mut registry, candidate, assets, 2);
    let plan = destination
        .plan_copy_identities(
            source.clone(),
            complete_copy_conformance::all_roots(source.document().data()),
        )
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    for instrument in &source.document().data().instruments {
        if matches!(
            instrument.performance.tuning,
            TuningSelection::ProjectDefault {}
        ) {
            bindings
                .bind_default_tuning(instrument.id, DefaultTuningCopy::FollowDestinationDefault)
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
    let imported = destination.commit(prepared).unwrap().snapshot().clone();
    let mapped = |id| plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap();
    for old in [f.root, f.child] {
        let new = saved_script_definition(imported.document().data(), mapped(old));
        assert_eq!(new.bindings(), &expected_table(&rich(&f), mapped));
        assert_eq!(
            new.parameters(),
            saved_script_definition(source.document().data(), old).parameters()
        );
    }
    assert!(source_owner.is_current(&source));
}

#[test]
fn independent_copy_preserves_local_knobs_and_remaps_bindings_into_its_new_namespace() {
    use perty_project::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};
    let f = binding_fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let source_owner = open(&mut registry, bound_candidate(&f), f.assets.clone(), 1);
    let source = source_owner.snapshot();
    let source_bytes = serde_json::to_vec(source.document()).unwrap();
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
    let new = copied.snapshot();
    assert_ne!(
        new.document().data().allocation.namespace(),
        source.document().data().allocation.namespace()
    );
    assert_eq!(new.document().data().seed, source.document().data().seed);
    let before = source
        .document()
        .identity_table()
        .unwrap()
        .owned_closure(complete_copy_conformance::all_roots(
            source.document().data(),
        ))
        .unwrap();
    let after = new
        .document()
        .identity_table()
        .unwrap()
        .owned_closure(complete_copy_conformance::all_roots(new.document().data()))
        .unwrap();
    let before: Vec<_> = before.entities().collect();
    let after: Vec<_> = after.entities().collect();
    assert_eq!(before.len(), after.len());
    let mut nodes = std::collections::BTreeMap::new();
    for (old, new) in before.into_iter().zip(after) {
        assert_eq!(old.kind(), new.kind());
        if old.kind() == EntityKind::Node {
            nodes.insert(
                NodeId::try_from(old.ordinal().as_u64()).unwrap(),
                NodeId::try_from(new.ordinal().as_u64()).unwrap(),
            );
        }
    }
    let mapped = |node| nodes[&node];
    for id in [f.root, f.child] {
        let old = saved_script_definition(source.document().data(), id);
        let new = saved_script_definition(new.document().data(), mapped(id));
        assert_eq!(new.source(), old.source());
        assert_eq!(new.parameter_state(), old.parameter_state());
        assert!(!new.parameter_state().values().is_empty());
        assert_eq!(new.bindings(), &expected_table(&rich(&f), mapped));
    }
    assert_eq!(serde_json::to_vec(source.document()).unwrap(), source_bytes);
    assert!(source_owner.is_current(&source));
}

#[test]
fn restoring_empty_bindings_never_imports_later_rows_from_history_floors() {
    use perty_project::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};
    let f = binding_fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let mut owner = open(&mut registry, f.document.candidate(), f.assets.clone(), 1);
    let original = owner.snapshot();
    let mut later = bound_candidate(&f);
    let definition = script_definition(&later, f.root)
        .stage_source("invalid source".to_owned().into(), [key("future")])
        .unwrap();
    replace_script(&mut later, f.root, definition);
    edit_child(&mut later, f.child, |old| {
        old.stage_source("invalid child".to_owned().into(), [key("future_child")])
            .unwrap()
    });
    let prepared = owner
        .prepare(
            original.revision().expected(),
            later,
            original.assets().clone(),
        )
        .unwrap();
    let later = owner.commit(prepared).unwrap().snapshot().clone();
    let prepared = owner
        .prepare(
            later.revision().expected(),
            original.document().candidate(),
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(prepared).unwrap().snapshot().clone();
    for node in [f.root, f.child] {
        assert!(
            saved_script_definition(restored.document().data(), node)
                .bindings()
                .rows()
                .is_empty()
        );
        assert!(
            saved_script_definition(restored.document().data(), node)
                .parameter_state()
                .values()
                .is_empty()
        );
    }
    assert!(
        saved_script_definition(restored.document().data(), f.root)
            .parameters()
            .get(&key("future"))
            .is_some()
    );
    assert!(
        saved_script_definition(restored.document().data(), f.child)
            .parameters()
            .get(&key("future_child"))
            .is_some()
    );
}

use super::*;
use perty_core::modulation::MacroSource;
use perty_project::{
    authoring::revision::{
        DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, RevisionError,
        SnapshotEffect,
    },
    mod_matrix::*,
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterHistory},
};
fn containers(data: &ProjectCandidate) -> [DspContainer<'_>; 4] {
    [
        DspContainer::Patch(&data.instruments[0].patch.graph),
        DspContainer::Chain(&data.instruments[0].channel.inserts, DspGraphRole::Channel),
        DspContainer::Chain(&data.master.effects, DspGraphRole::Master),
        DspContainer::Chain(&data.returns[0].effects, DspGraphRole::Return),
    ]
}
fn history(reverse: bool) -> ScriptParameterHistory {
    let names = if reverse { ["b", "a"] } else { ["a", "b"] };
    ScriptParameterHistory::empty()
        .reserve(names.map(|s| ParameterKey::try_from(s.to_owned()).unwrap()))
        .unwrap()
}
fn matrix(container: DspContainer<'_>) -> (&GraphNode, &ModMatrixDefinition) {
    container
        .nodes()
        .find_map(|n| match &n.definition {
            NodeDefinition::ModMatrix(m) => Some((n, m.as_ref())),
            _ => None,
        })
        .unwrap()
}
fn edit_node(n: &mut GraphNode, change: impl FnOnce(&mut Vec<ModMatrixSlot>)) {
    let NodeDefinition::ModMatrix(m) = &n.definition else {
        panic!("matrix fixture")
    };
    let mut slots = m.slots().to_vec();
    change(&mut slots);
    n.definition = NodeDefinition::ModMatrix(Box::new(ModMatrixDefinition::new(slots).unwrap()));
}
fn edit(graph: &mut GraphDefinition, change: impl FnOnce(&mut Vec<ModMatrixSlot>)) {
    let n = graph
        .nodes
        .iter_mut()
        .find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    edit_node(n, change);
}
fn edit_chain(chain: &mut EffectChain, change: impl FnOnce(&mut Vec<ModMatrixSlot>)) {
    let n = chain
        .effects
        .iter_mut()
        .map(|e| &mut e.node)
        .find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    edit_node(n, change);
}
fn fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = full_fixture::all_fixture();
    enrich(candidate, assets)
}
pub(super) fn enrich(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    fn build(target: NodeId, batch: &mut AllocationBatch) -> GraphNode {
        let parent = mint(batch);
        let slots = (0..16)
            .map(|i| {
                let source = match i % 3 {
                    0 => Some(ModulationSource::Signal {
                        node: target,
                        port: PortKey::try_from("out".to_owned()).unwrap(),
                    }),
                    1 => Some(ModulationSource::Parameter {
                        address: ModulationParameter {
                            node: target,
                            parameter: ParameterKey::try_from("level".to_owned()).unwrap().into(),
                        },
                        layer: ModulationParameterLayer::PreviousResolved,
                    }),
                    _ => Some(ModulationSource::Macro(MacroSource::Velocity)),
                };
                ModMatrixSlot {
                    position: ModMatrixPosition::new(i),
                    source: if i == 15 { None } else { source },
                    destination: Some(ModulationParameter {
                        node: target,
                        parameter: ParameterKey::try_from("level".to_owned()).unwrap().into(),
                    }),
                    amount: serde_json::from_str("-0.75").unwrap(),
                    enabled: i % 2 == 0,
                    script: Some(
                        ControlScriptNode::new(
                            mint(batch),
                            format!("slot {i}"),
                            ScriptDefinition::new(
                                ScriptDomain::Control,
                                format!("Uncompilable source {i}, retained for editing").into(),
                                mint(batch),
                                perty_project::script_parameters::ScriptParameterState::new(
                                    history(i % 2 != 0),
                                    vec![
                                        script_parameter_values_conformance::row(
                                            0,
                                            if i % 2 == 0 { 0.125 } else { -0.25 },
                                        ),
                                        script_parameter_values_conformance::row(1, -0.0),
                                    ],
                                )
                                .unwrap(),
                                perty_project::script_bindings::ScriptBindingTable::empty(),
                            ),
                        )
                        .unwrap(),
                    ),
                }
            })
            .collect();
        GraphNode {
            id: parent,
            description: "Owned ModMatrix".into(),
            definition: NodeDefinition::ModMatrix(Box::new(
                ModMatrixDefinition::new(slots).unwrap(),
            )),
        }
    }
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let target = candidate.instruments[0].patch.graph.nodes[0].id;
    let node = build(target, &mut batch);
    candidate.instruments[0].patch.graph.nodes.push(node);
    let channel = &mut candidate.instruments[0].channel;
    let target = channel.inserts.effects[0].node.id;
    channel.inserts.effects.push(Effect {
        node: build(target, &mut batch),
        bypassed: false,
    });
    let target = candidate.master.effects.effects[0].node.id;
    candidate.master.effects.effects.push(Effect {
        node: build(target, &mut batch),
        bypassed: false,
    });
    let bus = &mut candidate.returns[0];
    let target = bus
        .effects
        .nodes()
        .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
        .unwrap()
        .id;
    bus.effects.effects.push(Effect {
        node: build(target, &mut batch),
        bypassed: false,
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |b| {
            b.fill(token);
            Ok(())
        })
        .unwrap()
}
#[test]
fn child_nodes_have_real_owners_and_cannot_escape_into_graph_or_automation_roles() {
    let (candidate, assets) = fixture();
    let doc = candidate.clone().validate(&assets).unwrap();
    let census = doc.identity_table().unwrap();
    for container in containers(doc.data()) {
        let (parent, matrix) = matrix(container);
        assert_eq!(matrix.slots().len(), 16);
        for slot in matrix.slots() {
            let child = slot.script.as_ref().unwrap();
            census
                .require_owner(
                    child.id(),
                    EntityOwner::Entity(EntityIdentity::of(parent.id)),
                )
                .unwrap();
            census
                .require_owner(
                    child.definition().state(),
                    EntityOwner::Entity(EntityIdentity::of(child.id())),
                )
                .unwrap();
            assert_ne!(child.id(), parent.id);
            let core_node = perty_engine::logical::LogicalNodeIdentity::new(
                doc.data().allocation.namespace(),
                child.id().ordinal().as_u64(),
            )
            .unwrap();
            let identity = perty_engine::script::CanonicalScriptIdentity::new(
                core_node,
                perty_engine::script::ScriptStateId::new(
                    child.definition().state().ordinal().as_u64(),
                ),
            )
            .unwrap();
            assert_eq!(identity.node().ordinal(), child.id().ordinal().as_u64());
        }
    }
    let child = matrix(DspContainer::Patch(&candidate.instruments[0].patch.graph))
        .1
        .slots()[15]
        .script
        .as_ref()
        .unwrap()
        .id();
    let mut bad = candidate.clone();
    bad.instruments[0].patch.graph.output = Some(GraphEndpoint {
        node: child,
        port: PortKey::try_from("out".to_owned()).unwrap(),
    });
    assert!(matches!(
        bad.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
    let mut bad = candidate.clone();
    bad.automation[0].target.owner = TargetOwner::Node(child);
    assert!(matches!(
        bad.validate(&assets),
        Err(DocumentError::NodeRole { .. })
    ));
}
#[test]
fn hidden_disabled_and_script_unused_references_still_validate_graph_role_and_identity() {
    let (candidate, assets) = fixture();
    let child = matrix(DspContainer::Patch(&candidate.instruments[0].patch.graph))
        .1
        .slots()[15]
        .script
        .as_ref()
        .unwrap()
        .id();
    let foreign = candidate.instruments[0].channel.inserts.effects[0].node.id;
    let note = candidate.note_graphs[0].nodes[0].id;
    for target in [child, foreign, note, NodeId::try_from(u64::MAX).unwrap()] {
        for mode in 0..3 {
            let mut bad = candidate.clone();
            edit(&mut bad.instruments[0].patch.graph, |slots| {
                let slot = &mut slots[15];
                slot.enabled = false;
                match mode {
                    0 => {
                        slot.source = Some(ModulationSource::Signal {
                            node: target,
                            port: PortKey::try_from("out".to_owned()).unwrap(),
                        });
                        slot.destination = None;
                    }
                    1 => {
                        slot.source = Some(ModulationSource::Parameter {
                            address: ModulationParameter {
                                node: target,
                                parameter: ParameterKey::try_from("level".to_owned())
                                    .unwrap()
                                    .into(),
                            },
                            layer: ModulationParameterLayer::Base,
                        });
                        slot.destination = None;
                    }
                    _ => {
                        slot.destination.as_mut().unwrap().node = target;
                    }
                }
            });
            assert!(matches!(
                bad.validate(&assets),
                Err(DocumentError::Reference { .. }) | Err(DocumentError::NodeRole { .. })
            ));
        }
    }
    for reuse_state in [true, false] {
        let mut bad = candidate.clone();
        edit(&mut bad.instruments[0].patch.graph, |slots| {
            let old = slots[0].script.as_ref().unwrap();
            let duplicate = slots[1].script.as_ref().unwrap();
            let definition = old.definition();
            slots[0].script = Some(
                ControlScriptNode::new(
                    if reuse_state {
                        old.id()
                    } else {
                        duplicate.id()
                    },
                    old.description().into(),
                    ScriptDefinition::new(
                        definition.domain(),
                        definition.source().clone(),
                        if reuse_state {
                            duplicate.definition().state()
                        } else {
                            definition.state()
                        },
                        perty_project::script_parameters::ScriptParameterState::new(
                            definition.parameters().clone(),
                            Vec::new(),
                        )
                        .unwrap(),
                        perty_project::script_bindings::ScriptBindingTable::empty(),
                    ),
                )
                .unwrap(),
            );
        });
        assert!(matches!(
            bad.validate(&assets),
            Err(DocumentError::Identity(
                IdentityTableError::Duplicate { .. }
            ))
        ));
    }
}
#[test]
fn absent_and_repositioned_child_histories_restore_by_node_not_parent_or_position() {
    fn remove_graph(graph: &mut GraphDefinition) {
        let id = matrix(DspContainer::Patch(graph)).0.id;
        graph.nodes.retain(|n| n.id != id);
    }
    fn remove_chain(chain: &mut EffectChain, role: DspGraphRole) {
        let id = matrix(DspContainer::Chain(chain, role)).0.id;
        chain.effects.retain(|e| e.node.id != id);
    }
    let (candidate, assets) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let mut owner = open(&mut registry, 1, candidate, assets);
    let original = owner.snapshot();
    let mut removed = original.document().candidate();
    remove_graph(&mut removed.instruments[0].patch.graph);
    remove_chain(
        &mut removed.instruments[0].channel.inserts,
        DspGraphRole::Channel,
    );
    remove_chain(&mut removed.master.effects, DspGraphRole::Master);
    remove_chain(&mut removed.returns[0].effects, DspGraphRole::Return);
    let prepared = owner
        .prepare(
            original.revision().expected(),
            removed,
            original.assets().clone(),
        )
        .unwrap();
    let empty = owner.commit(prepared).unwrap().snapshot().clone();
    let mut restored = original.document().candidate();
    let reset = |slots: &mut Vec<ModMatrixSlot>| {
        for slot in slots.iter_mut() {
            let old = slot.script.as_ref().unwrap();
            let definition = old.definition();
            slot.script = Some(
                ControlScriptNode::new(
                    old.id(),
                    old.description().into(),
                    ScriptDefinition::new(
                        definition.domain(),
                        definition.source().clone(),
                        definition.state(),
                        perty_project::script_parameters::ScriptParameterState::new(
                            ScriptParameterHistory::empty(),
                            Vec::new(),
                        )
                        .unwrap(),
                        perty_project::script_bindings::ScriptBindingTable::empty(),
                    ),
                )
                .unwrap(),
            );
        }
        let a = slots[0].position;
        let b = slots[1].position;
        slots.swap(0, 1);
        slots[0].position = a;
        slots[1].position = b;
    };
    edit(&mut restored.instruments[0].patch.graph, reset);
    edit_chain(&mut restored.instruments[0].channel.inserts, reset);
    edit_chain(&mut restored.master.effects, reset);
    edit_chain(&mut restored.returns[0].effects, reset);
    let prepared = owner
        .prepare(
            empty.revision().expected(),
            restored,
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(prepared).unwrap().snapshot().clone();
    for (old, new) in containers(original.document().data())
        .into_iter()
        .zip(containers(restored.document().data()))
    {
        let old = matrix(old).1;
        let new = matrix(new).1;
        for slot in new.slots() {
            let child = slot.script.as_ref().unwrap();
            let previous = old
                .slots()
                .iter()
                .filter_map(|s| s.script.as_ref())
                .find(|s| s.id() == child.id())
                .unwrap();
            assert_eq!(
                child.definition().parameters(),
                previous.definition().parameters()
            );
            assert!(child.definition().parameter_state().values().is_empty());
            assert!(!previous.definition().parameter_state().values().is_empty());
        }
    }
    let mut bad = restored.document().candidate();
    edit(&mut bad.instruments[0].patch.graph, |slots| {
        let old = slots[0].script.as_ref().unwrap();
        let d = old.definition();
        slots[0].script = Some(
            ControlScriptNode::new(
                old.id(),
                old.description().into(),
                ScriptDefinition::new(
                    d.domain(),
                    d.source().clone(),
                    d.state(),
                    perty_project::script_parameters::ScriptParameterState::new(
                        history(false),
                        Vec::new(),
                    )
                    .unwrap(),
                    perty_project::script_bindings::ScriptBindingTable::empty(),
                ),
            )
            .unwrap(),
        );
    });
    assert!(matches!(
        owner.prepare(
            restored.revision().expected(),
            bad,
            restored.assets().clone()
        ),
        Err(RevisionError::Script(_))
    ));
    assert!(owner.is_current(&restored));
    let noop = owner
        .prepare(
            restored.revision().expected(),
            restored.document().candidate(),
            restored.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(noop).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
}

#[test]
fn child_values_restore_historical_content_by_identity_after_delete_and_exchange() {
    let (candidate, assets) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let mut owner = open(&mut registry, 1, candidate, assets);
    let original = owner.snapshot();
    let mut later = original.document().candidate();
    let update = |slots: &mut Vec<ModMatrixSlot>| {
        let child = slots[0].script.as_ref().unwrap();
        slots[0].script = Some(
            ControlScriptNode::new(
                child.id(),
                child.description().into(),
                child
                    .definition()
                    .with_values(vec![script_parameter_values_conformance::row(0, 0.875)])
                    .unwrap(),
            )
            .unwrap(),
        );
    };
    edit(&mut later.instruments[0].patch.graph, update);
    edit_chain(&mut later.master.effects, update);
    let prepared = owner
        .prepare(
            original.revision().expected(),
            later,
            original.assets().clone(),
        )
        .unwrap();
    let later = owner.commit(prepared).unwrap().snapshot().clone();
    let mut removed = later.document().candidate();
    let parent = matrix(DspContainer::Patch(&removed.instruments[0].patch.graph))
        .0
        .id;
    removed.instruments[0]
        .patch
        .graph
        .nodes
        .retain(|node| node.id != parent);
    let parent = matrix(DspContainer::Chain(
        &removed.master.effects,
        DspGraphRole::Master,
    ))
    .0
    .id;
    removed
        .master
        .effects
        .effects
        .retain(|effect| effect.node.id != parent);
    let prepared = owner
        .prepare(later.revision().expected(), removed, later.assets().clone())
        .unwrap();
    let removed = owner.commit(prepared).unwrap().snapshot().clone();
    let mut historical = original.document().candidate();
    let swap = |slots: &mut Vec<ModMatrixSlot>| {
        let a = slots[0].position;
        let b = slots[1].position;
        slots.swap(0, 1);
        slots[0].position = a;
        slots[1].position = b;
    };
    edit(&mut historical.instruments[0].patch.graph, swap);
    edit_chain(&mut historical.master.effects, swap);
    let prepared = owner
        .prepare(
            removed.revision().expected(),
            historical,
            original.assets().clone(),
        )
        .unwrap();
    let restored = owner.commit(prepared).unwrap().snapshot().clone();
    for (old, new) in containers(original.document().data())
        .into_iter()
        .zip(containers(restored.document().data()))
    {
        let old = matrix(old).1;
        for slot in matrix(new).1.slots() {
            let child = slot.script.as_ref().unwrap();
            let previous = old
                .slots()
                .iter()
                .filter_map(|slot| slot.script.as_ref())
                .find(|previous| previous.id() == child.id())
                .unwrap();
            assert_eq!(
                child.definition().parameter_state(),
                previous.definition().parameter_state()
            );
        }
    }
}

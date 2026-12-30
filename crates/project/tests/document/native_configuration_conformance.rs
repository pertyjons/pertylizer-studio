use super::*;
use perty_project::authoring::revision::{
    DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry,
};
fn definitions() -> Vec<NodeDefinition> {
    native_configurations::cases()
        .into_iter()
        .map(|(kind, body)| {
            let value = Value::Object([(kind.to_owned(), body)].into_iter().collect());
            serde_json::from_str(&value.to_string()).unwrap()
        })
        .collect()
}
fn append(
    graph: &mut GraphDefinition,
    order: Option<&mut Vec<NodeId>>,
    batch: &mut AllocationBatch,
    definitions: &[NodeDefinition],
) {
    let mut added = Vec::new();
    for (i, definition) in definitions.iter().enumerate() {
        let id = mint(batch);
        added.push(id);
        graph.nodes.push(GraphNode {
            id,
            description: format!("Reference-free authored configuration {i}"),
            definition: definition.clone(),
        });
    }
    if let Some(order) = order {
        order.extend(added);
    }
}
pub(super) fn enrich(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    let definitions = definitions();
    assert_eq!(definitions.len(), 69);
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    append(
        &mut candidate.instruments[0].patch.graph,
        None,
        &mut batch,
        &definitions,
    );
    let channel = &mut candidate.instruments[0].channel;
    append(
        &mut channel.inserts,
        Some(&mut channel.insert_order),
        &mut batch,
        &definitions,
    );
    append(
        &mut candidate.master.effects,
        Some(&mut candidate.master.effect_order),
        &mut batch,
        &definitions,
    );
    let bus = &mut candidate.returns[0];
    append(
        &mut bus.effects,
        Some(&mut bus.effect_order),
        &mut batch,
        &definitions,
    );
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(8))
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
fn every_new_kind_keeps_retained_script_floors_when_a_script_node_is_restored() {
    use perty_project::scripts::{ScriptDefinition, ScriptParameterHistory};
    for definition in definitions() {
        let (candidate, assets, node) = saved_script_fixture();
        let mut registry = registry();
        let mut owner = open(&mut registry, 1, candidate, assets);
        let original = owner.snapshot();
        let script = script_definition(original.document().data(), node);
        let mut changed = original.document().candidate();
        changed.instruments[0]
            .patch
            .graph
            .nodes
            .iter_mut()
            .find(|n| n.id == node)
            .unwrap()
            .definition = definition;
        let prepared = owner
            .prepare(
                original.revision().expected(),
                changed,
                original.assets().clone(),
            )
            .unwrap();
        let interim = owner.commit(prepared).unwrap().snapshot().clone();
        assert_eq!(
            interim.document().data().allocation,
            original.document().data().allocation
        );
        let mut restored = original.document().candidate();
        replace_script(
            &mut restored,
            node,
            ScriptDefinition::new(
                script.domain(),
                script.source().clone(),
                script.state(),
                perty_project::script_parameters::ScriptParameterState::new(
                    ScriptParameterHistory::empty(),
                    Vec::new(),
                )
                .unwrap(),
                perty_project::script_bindings::ScriptBindingTable::empty(),
            ),
        );
        let prepared = owner
            .prepare(
                interim.revision().expected(),
                restored,
                original.assets().clone(),
            )
            .unwrap();
        let publication = owner.commit(prepared).unwrap();
        assert_eq!(
            script_definition(publication.snapshot().document().data(), node).parameters(),
            script.parameters()
        );
        assert_eq!(
            publication.snapshot().document().data().allocation,
            original.document().data().allocation
        );
    }
}

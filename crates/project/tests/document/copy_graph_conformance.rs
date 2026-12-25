use super::*;
use perty_project::authoring::{
    copy::{CopyIdentityError, CopyIdentityPlan, CopyReferenceError},
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
};

fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(token);
            Ok(())
        })
        .unwrap()
}
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(32))
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn map_in(graph: &GraphDefinition) -> SampleMapId {
    graph
        .nodes
        .iter()
        .find_map(|node| match &node.definition {
            NodeDefinition::Sampler(sampler) => Some(sampler.map),
            _ => None,
        })
        .unwrap()
}
fn second_map(mut candidate: ProjectCandidate) -> (ProjectCandidate, SampleMapId) {
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let id = mint(&mut batch);
    let mut maps = candidate.sampling.maps().to_vec();
    maps.push(
        SampleMap::new(
            id,
            "Explicit import target".into(),
            ZoneSelection::FirstMatch,
            vec![],
        )
        .unwrap(),
    );
    candidate.sampling = SamplingData::new(candidate.sampling.samples().to_vec(), maps).unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, id)
}

#[test]
fn patch_copy_remaps_edges_output_and_script_state_and_preserves_all_configuration() {
    let (candidate, assets, _) = saved_script_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 1, candidate, assets);
    let snapshot = owner.snapshot();
    let original = &snapshot.document().data().instruments[0].patch.graph;
    let plan = owner
        .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(original.id)])
        .unwrap();
    let mut bindings = plan.reference_bindings().unwrap();
    let map = map_in(original);
    assert!(matches!(
        bindings.bind(map, map),
        Err(CopyReferenceError::InDocumentBinding(_))
    ));
    let copied = plan.copy_dsp_graph(original.id, &bindings).unwrap();
    assert_eq!(copied.role(), DspGraphRole::Patch);
    assert!(copied.order().is_none());
    let graph = copied.graph();
    assert_eq!(graph.id, mapped(&plan, original.id));
    assert_eq!(graph.nodes.len(), original.nodes.len());
    assert_eq!(graph.edges.len(), original.edges.len());
    for (old, new) in original.nodes.iter().zip(&graph.nodes) {
        assert_eq!(new.id, mapped(&plan, old.id));
        assert_ne!(old.id, new.id);
        assert_eq!(new.description, old.description);
        let mut expected = serde_json::to_value(&old.definition).unwrap();
        if let NodeDefinition::Script(script) = &old.definition {
            expected["script"]["state"] =
                serde_json::to_value(mapped(&plan, script.state())).unwrap();
        }
        assert_eq!(serde_json::to_value(&new.definition).unwrap(), expected);
    }
    for (old, new) in original.edges.iter().zip(&graph.edges) {
        assert_eq!(new.id, mapped(&plan, old.id));
        assert_eq!(new.from.node, mapped(&plan, old.from.node));
        assert_eq!(new.to.node, mapped(&plan, old.to.node));
        assert_eq!(new.from.port, old.from.port);
        assert_eq!(new.to.port, old.to.port);
    }
    let output = graph.output.as_ref().unwrap();
    let old = original.output.as_ref().unwrap();
    assert_eq!(output.node, mapped(&plan, old.node));
    assert_eq!(output.port, old.port);
    assert_eq!(map_in(graph), map);
    let other = owner
        .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(original.id)])
        .unwrap();
    assert!(matches!(
        plan.copy_dsp_graph(original.id, &other.reference_bindings().unwrap()),
        Err(CopyReferenceError::ForeignBindings)
    ));
    assert!(owner.is_current(&snapshot));
}

#[test]
fn import_never_binds_equal_ids_or_tokens_and_pair_failures_preserve_valid_bindings() {
    for namespace in [7, 9] {
        let (candidate, assets, _) = saved_script_fixture();
        let (candidate, target) = second_map(candidate);
        let mut source_registry = registry();
        let mut destination_registry = registry();
        let source = open(&mut source_registry, 3, candidate.clone(), assets.clone());
        let mut foreign = candidate;
        foreign.allocation = serde_json::from_value(json!({"namespace":ProjectNamespace::from_bytes([namespace;16]).to_string(),"high_water":foreign.allocation.high_water().to_string()})).unwrap();
        let destination = open(&mut destination_registry, 3, foreign, assets);
        let source = source.snapshot();
        let before = destination.snapshot();
        assert_eq!(source.revision(), before.revision());
        let graph = &source.document().data().instruments[0].patch.graph;
        let map = map_in(graph);
        let plan = destination
            .plan_copy_identities(source.clone(), [EntityIdentity::of(graph.id)])
            .unwrap();
        let mut bindings = plan.reference_bindings().unwrap();
        assert!(
            matches!(plan.copy_dsp_graph(graph.id,&bindings),Err(CopyReferenceError::MissingBinding(found)) if found==EntityIdentity::of(map))
        );
        let wrong_kind = SampleMapId::try_from(graph.nodes[0].id.as_u64()).unwrap();
        assert!(matches!(
            bindings.bind(map, wrong_kind),
            Err(CopyReferenceError::DestinationTarget {
                error: IdentityTableError::KindMismatch { .. },
                ..
            })
        ));
        assert!(matches!(
            bindings.bind(wrong_kind, target),
            Err(CopyReferenceError::SourceIdentity(
                IdentityTableError::KindMismatch { .. }
            ))
        ));
        assert!(matches!(
            bindings.bind(graph.id, graph.id),
            Err(CopyReferenceError::OwnedBinding(_))
        ));
        bindings.bind(map, target).unwrap();
        assert!(matches!(
            bindings.bind(map, map),
            Err(CopyReferenceError::DuplicateBinding(_))
        ));
        assert!(matches!(
            bindings.bind(map, SampleMapId::try_from(u64::MAX).unwrap()),
            Err(CopyReferenceError::DestinationTarget {
                error: IdentityTableError::Missing(_),
                ..
            })
        ));
        assert_eq!(
            map_in(plan.copy_dsp_graph(graph.id, &bindings).unwrap().graph()),
            target
        );
        assert!(destination.is_current(&before));
    }
}

#[test]
fn historical_same_owner_source_requires_explicit_external_binding() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 5, candidate, assets);
    let old = owner.snapshot();
    let mut changed = old.document().candidate();
    changed.metadata.name = "New revision".into();
    let prepared = owner
        .prepare(old.revision().expected(), changed, old.assets().clone())
        .unwrap();
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let graph = &old.document().data().instruments[0].patch.graph;
    let plan = owner
        .plan_copy_identities(old.clone(), [EntityIdentity::of(graph.id)])
        .unwrap();
    let mut bindings = plan.reference_bindings().unwrap();
    assert!(matches!(
        plan.copy_dsp_graph(graph.id, &bindings),
        Err(CopyReferenceError::MissingBinding(_))
    ));
    let map = map_in(graph);
    bindings.bind(map, map).unwrap();
    assert_eq!(
        map_in(plan.copy_dsp_graph(graph.id, &bindings).unwrap().graph()),
        map
    );
}

#[test]
fn ordered_graph_bundles_preserve_authored_order_and_validate_as_explicit_replacements() {
    for role in [
        DspGraphRole::Channel,
        DspGraphRole::Master,
        DspGraphRole::Return,
    ] {
        let (mut candidate, assets) = fixture();
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let (graph, order) = match role {
            DspGraphRole::Channel => {
                let channel = &mut candidate.instruments[0].channel;
                (&mut channel.inserts, &mut channel.insert_order)
            }
            DspGraphRole::Master => (
                &mut candidate.master.effects,
                &mut candidate.master.effect_order,
            ),
            DspGraphRole::Return => {
                let bus = &mut candidate.returns[0];
                (&mut bus.effects, &mut bus.effect_order)
            }
            DspGraphRole::Patch => unreachable!(),
        };
        graph.nodes.push(amplifier(&mut batch));
        *order = graph.nodes.iter().rev().map(|node| node.id).collect();
        let source_graph = graph.id;
        let source_order = order.clone();
        candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
        let mut registry = registry();
        let mut owner = open(&mut registry, 7, candidate, assets);
        let snapshot = owner.snapshot();
        let plan = owner
            .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(source_graph)])
            .unwrap();
        let copied = plan
            .copy_dsp_graph(source_graph, &plan.reference_bindings().unwrap())
            .unwrap();
        assert_eq!(copied.role(), role);
        assert_eq!(
            copied.order().unwrap(),
            source_order
                .iter()
                .map(|id| mapped(&plan, *id))
                .collect::<Vec<_>>()
        );
        let (graph, order) = copied.into_parts();
        let order = order.unwrap();
        let expected_order = order.clone();
        let new_id = graph.id;
        let mut candidate = snapshot.document().candidate();
        candidate.allocation = plan.candidate_allocation().clone();
        match role {
            DspGraphRole::Channel => {
                candidate.instruments[0].channel.inserts = graph;
                candidate.instruments[0].channel.insert_order = order;
            }
            DspGraphRole::Master => {
                candidate.master.effects = graph;
                candidate.master.effect_order = order;
            }
            DspGraphRole::Return => {
                candidate.returns[0].effects = graph;
                candidate.returns[0].effect_order = order;
            }
            DspGraphRole::Patch => unreachable!(),
        }
        plan.check_destination(&owner).unwrap();
        let prepared = owner
            .prepare(
                snapshot.revision().expected(),
                candidate,
                snapshot.assets().clone(),
            )
            .unwrap();
        let publication = owner.commit(prepared).unwrap();
        assert_eq!(publication.effect(), SnapshotEffect::Published);
        let published = publication.snapshot().document().data();
        let published_order = match role {
            DspGraphRole::Channel => &published.instruments[0].channel.insert_order,
            DspGraphRole::Master => &published.master.effect_order,
            DspGraphRole::Return => &published.returns[0].effect_order,
            DspGraphRole::Patch => unreachable!(),
        };
        assert_eq!(published_order, &expected_order);
        publication
            .snapshot()
            .document()
            .identity_table()
            .unwrap()
            .require(new_id)
            .unwrap();
        assert!(matches!(
            plan.check_destination(&owner),
            Err(CopyIdentityError::DestinationNotCurrent)
        ));
    }
}

#[test]
fn wrong_graph_role_partial_selection_and_empty_output_remain_explicit() {
    let (candidate, assets) = note_grid_fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 9, candidate, assets);
    let snapshot = owner.snapshot();
    let note_graph = snapshot.document().data().note_graphs[0].id;
    let plan = owner
        .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(note_graph)])
        .unwrap();
    assert!(
        matches!(plan.copy_dsp_graph(note_graph,&plan.reference_bindings().unwrap()),Err(CopyReferenceError::NotDspGraph(found)) if found==note_graph)
    );
    let patch = &snapshot.document().data().instruments[0].patch.graph;
    let partial = owner
        .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(patch.nodes[0].id)])
        .unwrap();
    assert!(matches!(
        partial.copy_dsp_graph(patch.id, &partial.reference_bindings().unwrap()),
        Err(CopyReferenceError::Plan(CopyIdentityError::External(_)))
    ));
    let (mut candidate, assets) = fixture();
    candidate.master.effects.nodes.clear();
    candidate.master.effects.edges.clear();
    candidate.master.effects.output = None;
    candidate.master.effect_order.clear();
    let empty = open(&mut registry, 10, candidate, assets);
    let snapshot = empty.snapshot();
    let graph = snapshot.document().data().master.effects.id;
    let plan = empty
        .plan_copy_identities(snapshot, [EntityIdentity::of(graph)])
        .unwrap();
    let copied = plan
        .copy_dsp_graph(graph, &plan.reference_bindings().unwrap())
        .unwrap();
    assert!(copied.graph().nodes.is_empty());
    assert!(copied.graph().output.is_none());
    assert_eq!(copied.order(), Some([].as_slice()));
}
#[test]
fn selected_sample_map_uses_owned_mapping_before_in_document_retention() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 11, candidate, assets);
    let snapshot = owner.snapshot();
    let graph = &snapshot.document().data().instruments[0].patch.graph;
    let map = map_in(graph);
    let plan = owner
        .plan_copy_identities(
            snapshot.clone(),
            [EntityIdentity::of(graph.id), EntityIdentity::of(map)],
        )
        .unwrap();
    let mut bindings = plan.reference_bindings().unwrap();
    assert!(matches!(
        bindings.bind(map, map),
        Err(CopyReferenceError::OwnedBinding(_))
    ));
    let copied = plan.copy_dsp_graph(graph.id, &bindings).unwrap();
    assert_eq!(map_in(copied.graph()), mapped(&plan, map));
    assert_ne!(map_in(copied.graph()), map);
    // The map/zone materializer is still required before this DTO can be
    // admitted in a whole copied candidate; no existing map is a fallback.
    assert!(owner.is_current(&snapshot));
}

#[test]
fn replacement_with_unrewritten_incoming_references_refuses_whole_candidate() {
    use perty_project::authoring::revision::RevisionError;
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 12, candidate, assets);
    let snapshot = owner.snapshot();
    let graph = snapshot.document().data().instruments[0].patch.graph.id;
    let plan = owner
        .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(graph)])
        .unwrap();
    let copied = plan
        .copy_dsp_graph(graph, &plan.reference_bindings().unwrap())
        .unwrap();
    let (copied, order) = copied.into_parts();
    assert!(order.is_none());
    let mut candidate = snapshot.document().candidate();
    candidate.instruments[0].patch.graph = copied;
    candidate.allocation = plan.candidate_allocation().clone();
    match owner.prepare(
        snapshot.revision().expected(),
        candidate,
        snapshot.assets().clone(),
    ) {
        Err(RevisionError::Document(error)) => assert!(matches!(
            *error,
            DocumentError::Reference {
                error: IdentityTableError::Missing(_),
                ..
            }
        )),
        result => {
            panic!("unrewritten incoming graph/node reference was not refused: {result:?}")
        }
    }
    assert!(owner.is_current(&snapshot));
}
#[test]
fn complex_ordered_copy_publishes_edges_sampler_and_fresh_script_history_owner() {
    use perty_project::scripts::{ScriptDefinition, ScriptParameterHistory};
    let (mut candidate, assets, script_node) = saved_script_fixture();
    // Author a channel fixture with no incoming references to the graph being
    // replaced. These are source fixture choices, not copy-time data removal.
    let channel = &mut candidate.instruments[0];
    std::mem::swap(&mut channel.patch.graph, &mut channel.channel.inserts);
    channel.channel.insert_order = channel
        .channel
        .inserts
        .nodes
        .iter()
        .rev()
        .map(|node| node.id)
        .collect();
    candidate.editor.layouts.clear();
    candidate.automation.clear();
    for track in &mut candidate.tracks {
        if let Track::Automation(track) = track {
            track.target = None;
            track.automation.clear();
        }
    }
    let mut registry = registry();
    let mut owner = open(&mut registry, 13, candidate, assets);
    let source = owner.snapshot();
    let original = &source.document().data().instruments[0].channel.inserts;
    assert!(!original.edges.is_empty());
    let original_map = map_in(original);
    let old_script = match &original
        .nodes
        .iter()
        .find(|node| node.id == script_node)
        .unwrap()
        .definition
    {
        NodeDefinition::Script(script) => script.clone(),
        _ => panic!("missing Script fixture"),
    };
    let plan = owner
        .plan_copy_identities(source.clone(), [EntityIdentity::of(original.id)])
        .unwrap();
    let copied_node = mapped(&plan, script_node);
    let copied_state = mapped(&plan, old_script.state());
    let copied = plan
        .copy_dsp_graph(original.id, &plan.reference_bindings().unwrap())
        .unwrap();
    assert_eq!(copied.role(), DspGraphRole::Channel);
    let new_graph = copied.graph().id;
    assert_eq!(new_graph, mapped(&plan, original.id));
    assert_ne!(new_graph, original.id);
    let expected_order = copied.order().unwrap().to_vec();
    assert_eq!(
        copied.order().unwrap(),
        source.document().data().instruments[0]
            .channel
            .insert_order
            .iter()
            .map(|node| mapped(&plan, *node))
            .collect::<Vec<_>>()
    );
    let (graph, order) = copied.into_parts();
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.instruments[0].channel.inserts = graph;
    candidate.instruments[0].channel.insert_order = order.unwrap();
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap();
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot();
    let graph = &current.document().data().instruments[0].channel.inserts;
    assert_eq!(graph.id, new_graph);
    assert_eq!(
        current.document().data().instruments[0]
            .channel
            .insert_order,
        expected_order
    );
    assert_eq!(graph.edges[0].id, mapped(&plan, original.edges[0].id));
    assert_ne!(graph.edges[0].id, original.edges[0].id);
    assert_eq!(
        graph.edges[0].from.node,
        mapped(&plan, original.edges[0].from.node)
    );
    assert_eq!(
        graph.edges[0].to.node,
        mapped(&plan, original.edges[0].to.node)
    );
    assert_eq!(map_in(graph), original_map);
    let table = current.document().identity_table().unwrap();
    table
        .require_owner(
            copied_node,
            EntityOwner::Entity(EntityIdentity::of(new_graph)),
        )
        .unwrap();
    table
        .require_owner(
            copied_state,
            EntityOwner::Entity(EntityIdentity::of(copied_node)),
        )
        .unwrap();
    assert!(matches!(
        table.require(script_node),
        Err(IdentityTableError::Missing(_))
    ));
    assert!(matches!(
        table.require(original.id),
        Err(IdentityTableError::Missing(_))
    ));
    assert!(matches!(
        table.require(old_script.state()),
        Err(IdentityTableError::Missing(_))
    ));
    let copied_script = match &graph
        .nodes
        .iter()
        .find(|node| node.id == copied_node)
        .unwrap()
        .definition
    {
        NodeDefinition::Script(script) => script,
        _ => panic!("missing copied Script"),
    };
    assert_eq!(copied_script.state(), copied_state);
    assert_eq!(copied_script.domain(), old_script.domain());
    assert_eq!(copied_script.source(), old_script.source());
    assert_eq!(
        copied_script.parameter_state(),
        old_script.parameter_state()
    );
    // A fresh node must receive its own retained floor during publication.
    // Restoring an empty history under that new node cannot rewind it.
    let mut restored = current.document().candidate();
    let node = restored.instruments[0]
        .channel
        .inserts
        .nodes
        .iter_mut()
        .find(|node| node.id == copied_node)
        .unwrap();
    node.definition = NodeDefinition::Script(ScriptDefinition::new(
        old_script.domain(),
        old_script.source().clone(),
        copied_state,
        perty_project::script_parameters::ScriptParameterState::new(
            ScriptParameterHistory::empty(),
            Vec::new(),
        )
        .unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    ));
    let prepared = owner
        .prepare(
            current.revision().expected(),
            restored,
            current.assets().clone(),
        )
        .unwrap();
    let unchanged = owner.commit(prepared).unwrap();
    assert_eq!(unchanged.effect(), SnapshotEffect::Unchanged);
    assert_eq!(unchanged.snapshot().revision(), current.revision());
}

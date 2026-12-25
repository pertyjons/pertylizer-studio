//! Normal-dependency witnesses for one mixed voice/effect editor surface.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, AllocationBatch,
        copy::{
            CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyLimits, CopyModelError,
            EditorProjectIntentCopy,
        },
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
        },
    },
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    editor::{EditorLayoutScope, GraphLayout},
    graph::{GraphNode, NodeDefinition},
    identity::{EditorLayoutId, GroupId, InstrumentId, NodeId, PersistentId},
    identity_table::EntityIdentity,
};
use serde_json::json;
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn fixture() -> (ProjectDocument, CanonicalAssets) {
    let (base, assets) = super::asset_boundaries::fixture();
    let mut candidate = base.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let amp = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
        .unwrap()
        .definition
        .clone();
    let delay = candidate
        .master
        .effects
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Delay(_)))
        .unwrap()
        .definition
        .clone();
    let instance = &mut candidate.instruments[0];
    let voice: NodeId = mint(&mut batch);
    let effect: NodeId = mint(&mut batch);
    instance.patch.graph.nodes.push(GraphNode {
        id: voice,
        description: "Voice amp".into(),
        definition: amp,
    });
    instance.channel.inserts.nodes.push(GraphNode {
        id: effect,
        description: "Channel delay".into(),
        definition: delay,
    });
    instance.channel.insert_order.push(effect);
    candidate
        .editor
        .layouts
        .retain(|layout| layout.scope.graph() != Some(instance.patch.graph.id));
    let surface: GraphLayout = serde_json::from_value(json!({
        "version":2,"id":mint::<EditorLayoutId>(&mut batch),"scope":{"kind":"instrument","instrument":instance.id},
        "nodes":[{"node":effect,"position":{"x":17.0,"y":-29.0}},{"node":voice,"position":{"x":-100.0,"y":300.0}}],
        "groups":[{"id":mint::<GroupId>(&mut batch),"name":"One mixed group\u{0} Ω","color":[1,2,3,128],"position":{"x":-19.0,"y":41.0},"collapsed":true,
            "members":[effect,voice],"inputs":[{"label":"Delay left","node":effect,"port":"in_l"},{"label":"Amp CV","node":voice,"port":"cv"}],"outputs":[{"label":"Amp output","node":voice,"port":"out"},{"label":"Delay right","node":effect,"port":"out_r"}]}],
        "viewport":{"origin":{"x":-123.0,"y":456.0},"zoom":0.75}
    })).unwrap();
    candidate.editor.layouts.push(surface);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate.validate(&assets).unwrap(), assets)
}
fn surface(data: &ProjectCandidate) -> &GraphLayout {
    data.editor
        .layouts
        .iter()
        .find(|layout| matches!(layout.scope, EditorLayoutScope::Instrument { .. }))
        .unwrap()
}
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(16))
}
fn open(registry: &mut OpenInstanceRegistry) -> DocumentRevisionOwner {
    let (document, assets) = fixture();
    registry
        .open_with(document.candidate(), assets, |bytes| {
            bytes.fill(1);
            Ok(())
        })
        .unwrap()
}
fn limits() -> CopyLimits {
    CopyLimits {
        selected_entities: CopyEntityCount::new(10000),
        binding_choices: CopyChoiceCount::new(10000),
        captured_document_bytes: CopyByteCount::new(10_000_000),
        prepared_document_bytes: CopyByteCount::new(10_000_000),
        referenced_asset_bytes: CopyByteCount::new(10_000_000),
    }
}
#[test]
fn mixed_surface_roundtrip_preserves_one_group_and_all_presentation_intent() {
    let (document, assets) = fixture();
    let bytes = serde_json::to_vec(&document).unwrap();
    let loaded: ProjectCandidate = serde_json::from_slice(&bytes).unwrap();
    let loaded = loaded.validate(&assets).unwrap();
    assert_eq!(document, loaded);
    let layout = surface(loaded.data());
    assert_eq!(layout.groups.len(), 1);
    assert_eq!(layout.groups[0].members.len(), 2);
    assert_eq!(layout.nodes.len(), 2);
    assert_ne!(layout.groups[0].members[0], layout.groups[0].members[1]);
    assert_eq!(serde_json::to_vec(&loaded).unwrap(), bytes);
}
#[test]
fn instrument_scope_refuses_foreign_graphs_in_positions_members_and_exposed_ports() {
    let (document, assets) = fixture();
    let foreign = [
        document.data().master.effects.nodes[0].id,
        document.data().instruments[1].patch.graph.nodes[0].id,
    ];
    for node in foreign {
        for field in ["position", "member", "exposed"] {
            let mut candidate = document.candidate();
            let layout = candidate
                .editor
                .layouts
                .iter_mut()
                .find(|layout| matches!(layout.scope, EditorLayoutScope::Instrument { .. }))
                .unwrap();
            match field {
                "position" => layout.nodes[0].node = node,
                "member" => layout.groups[0].members[0] = node,
                _ => layout.groups[0].inputs[0].node = node,
            }
            assert!(
                matches!(
                    candidate.validate(&assets),
                    Err(DocumentError::EditorNodeScope { .. })
                ),
                "{field}"
            );
        }
    }
}
#[test]
fn scope_graph_coverage_is_unique_across_graph_and_instrument_layouts() {
    let (document, assets) = fixture();
    for graph in [
        document.data().instruments[0].patch.graph.id,
        document.data().instruments[0].channel.inserts.id,
    ] {
        let mut candidate = document.candidate();
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let mut layout = surface(&candidate).clone();
        layout.id = mint(&mut batch);
        layout.scope = EditorLayoutScope::Graph { graph };
        layout.nodes.clear();
        layout.groups.clear();
        candidate.editor.layouts.push(layout);
        candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
        assert!(
            matches!(candidate.validate(&assets),Err(DocumentError::DuplicateGraphLayout(id)) if id==graph)
        );
    }
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let mut layout = surface(&candidate).clone();
    layout.id = mint(&mut batch);
    layout.nodes.clear();
    layout.groups.clear();
    candidate.editor.layouts.push(layout);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        candidate.validate(&assets),
        Err(DocumentError::DuplicateGraphLayout(_))
    ));
}
#[test]
fn required_version_and_closed_scope_refuse_old_or_ambiguous_input() {
    let (document, _) = fixture();
    let layout = surface(document.data());
    let wire = serde_json::to_value(layout).unwrap();
    for field in ["version", "scope", "viewport"] {
        let mut value = wire.clone();
        value.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<GraphLayout>(value).is_err(),
            "{field}"
        );
    }
    for version in [
        json!(0),
        json!(1),
        json!(3),
        json!(null),
        json!(2.0),
        json!("2"),
    ] {
        let mut value = wire.clone();
        value["version"] = version;
        assert!(serde_json::from_value::<GraphLayout>(value).is_err());
    }
    let mut old = wire.clone();
    old.as_object_mut().unwrap().remove("version");
    old.as_object_mut().unwrap().remove("scope");
    old["graph"] = json!(document.data().instruments[0].patch.graph.id);
    assert!(serde_json::from_value::<GraphLayout>(old).is_err());
    for scope in [
        json!({"kind":"instrument","instrument":document.data().instruments[0].id,"graph":document.data().instruments[0].patch.graph.id}),
        json!({"kind":"graphs","graphs":[]}),
        json!({"kind":"instrument"}),
        json!({"kind":"graph"}),
        json!(null),
    ] {
        let mut value = wire.clone();
        value["scope"] = scope;
        assert!(serde_json::from_value::<GraphLayout>(value).is_err());
    }
    let bytes = serde_json::to_string(layout).unwrap();
    let duplicate = bytes.replacen("\"version\":2", "\"version\":2,\"version\":2", 1);
    assert!(serde_json::from_str::<GraphLayout>(&duplicate).is_err());
}
#[test]
fn complete_instrument_copy_keeps_one_fresh_mixed_group_and_owned_scope() {
    let mut registry = registry();
    let mut owner = open(&mut registry);
    let source = owner.snapshot();
    let original = surface(source.document().data());
    let instrument = source.document().data().instruments[0].id;
    let plan = owner
        .plan_instrument_copy(source.clone(), instrument)
        .unwrap();
    let map_node = |id| plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap();
    let copied = plan
        .copy_instrument(instrument, &plan.model_bindings().unwrap())
        .unwrap();
    assert_eq!(copied.layouts().len(), 1);
    let layout = &copied.layouts()[0];
    assert_eq!(
        layout.scope,
        EditorLayoutScope::Instrument {
            instrument: copied.instrument().id
        }
    );
    assert_ne!(layout.id, original.id);
    assert_eq!(layout.groups.len(), 1);
    let group = &layout.groups[0];
    let old = &original.groups[0];
    assert_ne!(group.id, old.id);
    assert_eq!(group.name, old.name);
    assert_eq!(group.color, old.color);
    assert_eq!(group.position, old.position);
    assert_eq!(group.collapsed, old.collapsed);
    assert_eq!(layout.viewport, original.viewport);
    assert_eq!(
        group.members,
        old.members
            .iter()
            .copied()
            .map(map_node)
            .collect::<Vec<_>>()
    );
    for (new, old) in group
        .inputs
        .iter()
        .chain(&group.outputs)
        .zip(old.inputs.iter().chain(&old.outputs))
    {
        assert_eq!(new.node, map_node(old.node));
        assert_eq!(new.label, old.label);
        assert_eq!(new.port, old.port);
    }
    for old in &original.nodes {
        assert_eq!(
            layout
                .nodes
                .iter()
                .find(|new| new.node == map_node(old.node))
                .unwrap()
                .position,
            old.position
        );
    }
    let (instance, layouts) = copied.into_parts();
    let mut candidate = source.document().candidate();
    candidate.allocation = plan.candidate_allocation().clone();
    candidate.instruments.push(instance);
    candidate.editor.layouts.extend(layouts);
    plan.check_destination(&owner).unwrap();
    let prepared = owner
        .prepare(
            source.revision().expected(),
            candidate,
            source.assets().clone(),
        )
        .unwrap();
    let published = owner.commit(prepared).unwrap();
    assert_eq!(published.effect(), SnapshotEffect::Published);
    assert_eq!(surface(source.document().data()), original);
    assert_eq!(
        source.document().data().instruments.len() + 1,
        published.snapshot().document().data().instruments.len()
    );
}
#[test]
fn partial_graph_or_layout_selection_refuses_without_allocating_in_live_owner() {
    let mut registry = registry();
    let owner = open(&mut registry);
    let source = owner.snapshot();
    let layout = surface(source.document().data());
    let instrument = &source.document().data().instruments[0];
    let before = serde_json::to_vec(source.document()).unwrap();
    for graph in [instrument.patch.graph.id, instrument.channel.inserts.id] {
        for selected in [
            vec![EntityIdentity::of(graph)],
            vec![EntityIdentity::of(graph), EntityIdentity::of(layout.id)],
            vec![EntityIdentity::of(layout.id)],
        ] {
            let plan = owner
                .plan_copy_identities(source.clone(), selected)
                .unwrap();
            let bindings = plan.model_bindings().unwrap();
            assert!(matches!(
                plan.copy_editor(&bindings, EditorProjectIntentCopy::KeepDestination),
                Err(CopyModelError::LayoutNotSelected(_)
                    | CopyModelError::EditorInstrumentNotSelected { .. })
            ));
            assert_eq!(
                serde_json::to_vec(owner.snapshot().document()).unwrap(),
                before
            );
            assert_eq!(owner.snapshot().revision(), source.revision());
        }
    }
}
#[test]
fn independent_document_copy_remaps_mixed_scope_and_members_to_one_new_namespace() {
    let mut registry = registry();
    let owner = open(&mut registry);
    let source = owner.snapshot();
    let old = surface(source.document().data());
    let copy = registry
        .copy_independent_with(
            source.clone(),
            &[],
            limits(),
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
    let snapshot = copy.snapshot();
    let new = surface(snapshot.document().data());
    assert_ne!(new.id, old.id);
    assert_ne!(new.groups[0].id, old.groups[0].id);
    assert_ne!(
        snapshot.document().data().allocation.namespace(),
        source.document().data().allocation.namespace()
    );
    assert_eq!(new.groups.len(), 1);
    assert_eq!(new.viewport, old.viewport);
    assert_eq!(new.groups[0].name, old.groups[0].name);
    let EditorLayoutScope::Instrument { instrument } = new.scope else {
        panic!("instrument scope")
    };
    let instance = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|instance| instance.id == instrument)
        .unwrap();
    for node in &new.groups[0].members {
        assert!(!old.groups[0].members.contains(node));
        assert!(
            instance
                .patch
                .graph
                .nodes
                .iter()
                .chain(&instance.channel.inserts.nodes)
                .any(|candidate| candidate.id == *node)
        );
    }
    let roundtrip: ProjectCandidate =
        serde_json::from_slice(&serde_json::to_vec(snapshot.document()).unwrap()).unwrap();
    assert_eq!(
        roundtrip.validate(snapshot.assets()).unwrap(),
        *snapshot.document()
    );
}
#[test]
fn source_collection_order_does_not_change_instrument_scope_ownership() {
    let (document, assets) = fixture();
    let mut candidate = document.candidate();
    candidate.instruments.reverse();
    for instance in &mut candidate.instruments {
        instance.patch.graph.nodes.reverse();
        instance.channel.inserts.nodes.reverse();
    }
    candidate.editor.layouts.reverse();
    assert!(candidate.validate(&assets).is_ok());
}
#[test]
fn scope_instrument_identity_must_exist_as_an_instrument() {
    let (document, assets) = fixture();
    let mut candidate = document.candidate();
    let wrong: InstrumentId = serde_json::from_value(json!(candidate.master.id)).unwrap();
    let layout = candidate
        .editor
        .layouts
        .iter_mut()
        .find(|layout| matches!(layout.scope, EditorLayoutScope::Instrument { .. }))
        .unwrap();
    layout.scope = EditorLayoutScope::Instrument { instrument: wrong };
    assert!(
        matches!(candidate.validate(&assets),Err(DocumentError::EditorInstrumentMissing(id)) if id==wrong)
    );
}

//! Normal-dependency witnesses for one mixed voice/effect editor surface.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{AllocationAuthority, AllocationBatch},
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    editor::{EditorLayoutScope, GraphLayout},
    graph::{GraphNode, NodeDefinition},
    identity::{EditorLayoutId, GroupId, InstrumentId, NodeId, PersistentId},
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
        .nodes()
        .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
        .unwrap()
        .definition
        .clone();
    let delay = candidate
        .master
        .effects
        .nodes()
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
    instance
        .channel
        .inserts
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: effect,
                description: "Channel delay".into(),
                definition: delay,
            },
            bypassed: false,
        });
    candidate
        .editor
        .layouts
        .retain(|layout| layout.scope.graph() != Some(instance.patch.graph.id));
    let surface: GraphLayout = serde_json::from_value(json!({
        "id":mint::<EditorLayoutId>(&mut batch),"scope":{"kind":"instrument","instrument":instance.id},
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
        document.data().master.effects.effects[0].node.id,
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
fn closed_scope_refuses_legacy_version_or_ambiguous_input() {
    let (document, _) = fixture();
    let layout = surface(document.data());
    let wire = serde_json::to_value(layout).unwrap();
    for field in ["scope", "viewport"] {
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
        json!(2),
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
    let duplicate = bytes.replacen("\"id\":", "\"id\":\"1\",\"id\":", 1);
    assert!(serde_json::from_str::<GraphLayout>(&duplicate).is_err());
}
#[test]
fn source_collection_order_does_not_change_instrument_scope_ownership() {
    let (document, assets) = fixture();
    let mut candidate = document.candidate();
    candidate.instruments.reverse();
    for instance in &mut candidate.instruments {
        instance.patch.graph.nodes.reverse();
        instance.channel.inserts.effects.reverse();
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

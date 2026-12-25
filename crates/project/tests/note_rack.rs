#[path = "support/note_rack_fixture.rs"]
mod note_rack_fixture;

use perty_project::{
    assets::CanonicalAssets,
    authoring::{note_rack::*, revision::*},
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    identity::{AllocationError, GraphId, NodeId, NoteId, PatternId},
    identity_table::{EntityIdentity, EntityOwner},
    note_grid::*,
    note_sources::NoteSourceCount,
    note_transforms::{NoteMaterialCount, NoteTransformLimits, NoteTransformWork},
    occurrence::{PlacementPass, TransportPass},
    values::ProjectColor,
};
use serde_json::{Value, json};

fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(8))
}
fn open(registry: &mut OpenInstanceRegistry, token: u8) -> DocumentRevisionOwner {
    let (candidate, assets) = note_rack_fixture::fixture();
    open_candidate(registry, token, candidate, assets)
}
fn open_candidate(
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
fn limits(nodes: u32, edges: u32) -> NoteGridAnalysisLimits {
    NoteGridAnalysisLimits {
        nodes: nodes.try_into().unwrap(),
        edges: edges.try_into().unwrap(),
    }
}
fn config(value: Value) -> NoteGridConfig {
    serde_json::from_str(&value.to_string()).unwrap()
}
fn chord() -> NoteGridConfig {
    config(json!({"chord":{"selection":"all","intervals":[1],"strum":0,"direction":"up"}}))
}
fn quantize() -> NoteGridConfig {
    config(json!({"scale_quantize":{"root":0,"mask":1}}))
}
fn draft(configs: Vec<NoteGridConfig>) -> NoteRackDraft {
    NoteRackDraft {
        name: "Same display name".into(),
        description: "Saved ordered rack".into(),
        color: Some(ProjectColor::new([32, 64, 128, 255])),
        stages: configs
            .into_iter()
            .enumerate()
            .map(|(index, config)| NoteRackStage {
                description: format!("Stage {index}"),
                config,
            })
            .collect(),
    }
}
fn pattern(document: &ProjectDocument) -> PatternId {
    document.data().patterns[0].id
}
fn rack(document: &ProjectDocument) -> &NoteGrid {
    let id = document.data().patterns[0].note_graph.unwrap();
    document
        .data()
        .note_graphs
        .iter()
        .find(|graph| graph.id == id)
        .unwrap()
}
fn state_unchanged(owner: &DocumentRevisionOwner, before: &ProjectSnapshot) {
    assert!(owner.is_current(before));
    assert_eq!(owner.snapshot().document(), before.document());
}
fn prepare(
    owner: &DocumentRevisionOwner,
    request: NoteRackDraft,
) -> Result<PreparedDocumentSnapshot, NoteRackError> {
    let captured = owner.snapshot();
    owner.prepare_pattern_note_rack(
        captured.revision().expected(),
        pattern(captured.document()),
        request,
        limits(128, 128),
    )
}

#[test]
fn one_publication_owns_the_complete_rack_binding_and_allocation() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 1);
    let before = owner.snapshot();
    let input = draft(vec![chord(), quantize()]);
    let prepared = prepare(&owner, input.clone()).unwrap();
    state_unchanged(&owner, &before);
    let graph = rack(prepared.candidate());
    assert_eq!(graph.name, input.name);
    assert_eq!(graph.description, input.description);
    assert_eq!(graph.color, input.color);
    let analysis = prepared
        .candidate()
        .analyze_note_graph(graph.id, limits(128, 128))
        .unwrap();
    assert_eq!(analysis.seeded_input(), NoteGridSeedInput::Required);
    assert_eq!(analysis.stream_spine().len(), 2);
    for (id, stage) in analysis.stream_spine().iter().zip(&input.stages) {
        let node = graph.nodes.iter().find(|node| node.id == *id).unwrap();
        assert_eq!(node.config, stage.config);
        assert_eq!(node.description, stage.description);
    }
    assert_eq!(
        graph.output,
        NoteGridOutput::Node(analysis.stream_spine()[1])
    );
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].from, analysis.stream_spine()[0]);
    assert_eq!(graph.edges[0].to, analysis.stream_spine()[1]);
    assert_eq!(graph.edges[0].signal, NoteSignal::Notes);
    assert_eq!(graph.edges[0].input, NoteInput::Notes);
    let table = prepared.candidate().identity_table().unwrap();
    table
        .require_owner(graph.id, EntityOwner::Document)
        .unwrap();
    let graph_owner = EntityOwner::Entity(EntityIdentity::of(graph.id));
    for node in &graph.nodes {
        table.require_owner(node.id, graph_owner).unwrap();
    }
    for edge in &graph.edges {
        table.require_owner(edge.id, graph_owner).unwrap();
    }
    assert_eq!(
        prepared.candidate().data().allocation.high_water().as_u64(),
        before.document().data().allocation.high_water().as_u64() + 4
    );
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
    assert_ne!(owner.snapshot().revision(), before.revision());
}

#[test]
fn empty_rack_is_a_named_source_graph() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 1);
    let prepared = prepare(&owner, draft(vec![])).unwrap();
    let graph = rack(prepared.candidate());
    assert!(graph.nodes.is_empty() && graph.edges.is_empty());
    assert_eq!(graph.output, NoteGridOutput::Source);
    assert_eq!(graph.name, "Same display name");
    assert!(
        prepared
            .candidate()
            .analyze_note_graph(graph.id, limits(1, 1))
            .unwrap()
            .stream_spine()
            .is_empty()
    );
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
}

#[test]
fn all_four_kinds_and_large_authored_racks_are_preserved_without_truncation() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 1);
    let arp = config(
        json!({"arpeggiator":{"mode":"custom","rate":{"ticks":0},"octaves":4,
        "gate":0.75,"swing":0.25,"velocity":"ramp_down","latch":true,"legato":true,
        "continuous_phase":true,"custom":(0..80).collect::<Vec<_>>()}}),
    );
    let humanize =
        config(json!({"humanize":{"velocity":0.25,"gate":0.5,"seed":"18446744073709551615"}}));
    let mut stages = vec![chord(), quantize(), arp, humanize];
    stages.extend((0..44).map(|_| quantize()));
    let input = draft(stages);
    let prepared = prepare(&owner, input.clone()).unwrap();
    let graph = rack(prepared.candidate());
    let order = prepared
        .candidate()
        .analyze_note_graph(graph.id, limits(128, 128))
        .unwrap();
    assert_eq!(graph.nodes.len(), 48);
    assert_eq!(graph.edges.len(), 47);
    for (id, stage) in order.stream_spine().iter().zip(input.stages) {
        let node = graph.nodes.iter().find(|n| n.id == *id).unwrap();
        assert_eq!(node.config, stage.config);
        assert_eq!(node.description, stage.description);
    }
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
}

fn unsupported() -> Vec<NoteGridConfig> {
    [json!({"euclidean":{"steps":8,"pulses":3,"rotation":0,"step_length":120,"pitch":60,"velocity":0.75}}),
     json!({"probability_gate":{"probability":0.5,"seed":"1"}}),
     json!({"note_lfo":{"shape":"sine","period":960,"phase":0.0,"depth":0.5}}),
     json!({"step_lfo":{"steps":[0.0,1.0],"step_length":120}}),
     json!({"envelope":{"attack":120,"decay":240,"peak":1.0,"trigger":"source_onset"}}),
     json!({"script":{"source":"emit 60"}}),
     json!({"delay":{"version":2,"delay":120,"repeats":2,"feedback":0.5}}),
     json!({"ratchet":{"step_length":120,"count":2,"decay":0.5}})].into_iter().map(config).collect()
}
#[test]
fn unsupported_stages_and_both_capacities_refuse_without_partial_state() {
    let mut registry = registry();
    let owner = open(&mut registry, 1);
    let before = owner.snapshot();
    for stage in unsupported() {
        assert!(
            matches!(prepare(&owner,draft(vec![chord(),stage,quantize()])),Err(NoteRackError::UnsupportedProcessor { position }) if position.get()==1)
        );
        state_unchanged(&owner, &before);
    }
    for capacity in [limits(2, 16), limits(16, 1)] {
        assert!(matches!(
            owner.prepare_pattern_note_rack(
                before.revision().expected(),
                pattern(before.document()),
                draft(vec![chord(); 3]),
                capacity
            ),
            Err(NoteRackError::Analysis(NoteGridAnalysisError::Capacity))
        ));
        state_unchanged(&owner, &before);
    }
}

#[test]
fn missing_pattern_existing_binding_and_invalid_span_refuse_atomically() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 1);
    let before = owner.snapshot();
    assert!(matches!(
        owner.prepare_pattern_note_rack(
            before.revision().expected(),
            PatternId::try_from(99).unwrap(),
            draft(vec![chord()]),
            limits(128, 128)
        ),
        Err(NoteRackError::MissingPattern(_))
    ));
    state_unchanged(&owner, &before);
    let invalid = config(
        json!({"chord":{"selection":"all","intervals":[0,1,2],"strum":u64::MAX,"direction":"up"}}),
    );
    let error = prepare(&owner, draft(vec![invalid])).unwrap_err();
    assert!(
        matches!(error,NoteRackError::Revision(error) if matches!(*error,RevisionError::Document(ref error) if matches!(**error,DocumentError::NoteGrid(_))))
    );
    state_unchanged(&owner, &before);
    let first = prepare(&owner, draft(vec![chord()])).unwrap();
    assert_eq!(
        owner.commit(first).unwrap().effect(),
        SnapshotEffect::Published
    );
    let bound = owner.snapshot();
    assert!(
        matches!(prepare(&owner,draft(vec![quantize()])),Err(NoteRackError::ExistingGraph { pattern: id,graph }) if id==pattern(bound.document())&&graph==rack(bound.document()).id)
    );
    state_unchanged(&owner, &bound);
}

#[test]
fn allocation_exhaustion_after_partial_build_leaves_the_owner_unchanged() {
    let (mut candidate, assets) = note_rack_fixture::fixture();
    let mut allocation = serde_json::to_value(&candidate.allocation).unwrap();
    allocation["high_water"] = json!((u64::MAX - 2).to_string());
    candidate.allocation = serde_json::from_value(allocation).unwrap();
    let mut registry = registry();
    let owner = open_candidate(&mut registry, 1, candidate, assets);
    let before = owner.snapshot();
    assert!(matches!(
        prepare(&owner, draft(vec![chord(), quantize()])),
        Err(NoteRackError::Allocation(AllocationError::Exhausted))
    ));
    state_unchanged(&owner, &before);
    let retry = prepare(&owner, draft(vec![])).unwrap();
    assert_eq!(rack(retry.candidate()).id.as_u64(), u64::MAX - 1);
    state_unchanged(&owner, &before);
}

#[test]
fn competing_preparations_and_foreign_bases_cannot_publish_or_reuse_committed_ids() {
    let mut registry = registry();
    let mut owner = open(&mut registry, 1);
    let other = open(&mut registry, 2);
    let before = owner.snapshot();
    assert!(
        matches!(owner.prepare_pattern_note_rack(other.snapshot().revision().expected(),pattern(before.document()),draft(vec![chord()]),limits(128,128)),Err(NoteRackError::Revision(error)) if matches!(*error,RevisionError::ForeignInstance { .. }))
    );
    state_unchanged(&owner, &before);
    let foreign = prepare(&other, draft(vec![chord()])).unwrap();
    assert!(matches!(
        owner.commit(foreign),
        Err(RevisionError::ForeignPreparation)
    ));
    let a = prepare(&owner, draft(vec![chord()])).unwrap();
    let b = prepare(&owner, draft(vec![quantize()])).unwrap();
    let committed_graph = rack(a.candidate()).id;
    assert_eq!(owner.commit(a).unwrap().effect(), SnapshotEffect::Published);
    let current = owner.snapshot();
    assert!(matches!(
        owner.commit(b),
        Err(RevisionError::StaleRevision { .. })
    ));
    state_unchanged(&owner, &current);
    assert!(
        matches!(owner.prepare_pattern_note_rack(before.revision().expected(),pattern(before.document()),draft(vec![chord()]),limits(128,128)),Err(NoteRackError::Revision(error)) if matches!(*error,RevisionError::StaleRevision { .. }))
    );
    // Restore content predating the entire graph, including its lower saved
    // allocation mark. The owner must retain the committed identity floor.
    let candidate = before.document().candidate();
    let unbind = owner
        .prepare(
            current.revision().expected(),
            candidate,
            current.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        owner.commit(unbind).unwrap().effect(),
        SnapshotEffect::Published
    );
    let next = prepare(&owner, draft(vec![quantize()])).unwrap();
    assert!(rack(next.candidate()).id > committed_graph);
    assert!(
        next.candidate()
            .data()
            .note_graphs
            .iter()
            .all(|graph| graph.id != committed_graph)
    );
}

#[test]
fn a_selected_nonfirst_pattern_preserves_all_other_root_and_note_graph_intent() {
    let (mut candidate, assets) = note_rack_fixture::fixture();
    let old_graph = GraphId::try_from(99).unwrap();
    candidate.note_graphs.push(NoteGrid {
        id: old_graph,
        name: "Existing source".into(),
        description: "Retained graph".into(),
        color: None,
        nodes: vec![],
        edges: vec![],
        output: NoteGridOutput::Source,
    });
    candidate.patterns[0].note_graph = Some(old_graph);
    candidate.patterns[0].notes[0].note_graph = Some(old_graph);
    let mut selected = candidate.patterns[0].clone();
    selected.id = PatternId::try_from(90).unwrap();
    selected.notes[0].id = NoteId::try_from(91).unwrap();
    selected.note_order = vec![selected.notes[0].id];
    selected.note_graph = None;
    let selected_id = selected.id;
    candidate.patterns.push(selected);
    let mut allocation = serde_json::to_value(&candidate.allocation).unwrap();
    allocation["high_water"] = json!("100");
    candidate.allocation = serde_json::from_value(allocation).unwrap();
    let mut registry = registry();
    let owner = open_candidate(&mut registry, 1, candidate, assets);
    let before = owner.snapshot();
    let prepared = owner
        .prepare_pattern_note_rack(
            before.revision().expected(),
            selected_id,
            draft(vec![chord()]),
            limits(128, 128),
        )
        .unwrap();
    state_unchanged(&owner, &before);
    let mut restored = prepared.candidate().candidate();
    let selected = restored
        .patterns
        .iter_mut()
        .find(|pattern| pattern.id == selected_id)
        .unwrap();
    let fresh = selected.note_graph.unwrap();
    assert_ne!(fresh, old_graph);
    assert_eq!(selected.notes[0].note_graph, Some(old_graph));
    selected.note_graph = None;
    restored.note_graphs.retain(|graph| graph.id != fresh);
    restored.allocation = before.document().data().allocation.clone();
    assert_eq!(restored, before.document().candidate());
}

fn prepared_pitches(document: &ProjectDocument) -> Vec<u8> {
    let prepared = document
        .prepare_note_transforms(
            document.data().placements[0].id(),
            PlacementPass::new(0),
            TransportPass::new(0),
            NoteTransformLimits {
                graph: limits(128, 128),
                sources: NoteSourceCount::new(128),
                material: NoteMaterialCount::new(128),
                work: NoteTransformWork::new(4096),
            },
        )
        .unwrap();
    prepared
        .notes()
        .iter()
        .map(|note| note.pitch().as_u8())
        .collect()
}
#[test]
fn reloaded_graph_order_drives_native_preparation_independent_of_node_ids_and_storage_order() {
    let mut registry = registry();
    let owner = open(&mut registry, 1);
    let first = prepare(&owner, draft(vec![chord(), quantize()])).unwrap();
    assert_eq!(prepared_pitches(first.candidate()), vec![60]);
    let second = prepare(&owner, draft(vec![quantize(), chord()])).unwrap();
    assert_eq!(prepared_pitches(second.candidate()), vec![61]);
    let mut candidate = first.candidate().candidate();
    let graph = &mut candidate.note_graphs[0];
    let ids: Vec<_> = graph.nodes.iter().map(|node| node.id).collect();
    let remap = |id: NodeId| {
        if id == ids[0] {
            ids[1]
        } else {
            assert_eq!(id, ids[1]);
            ids[0]
        }
    };
    for node in &mut graph.nodes {
        node.id = remap(node.id);
    }
    for edge in &mut graph.edges {
        edge.from = remap(edge.from);
        edge.to = remap(edge.to);
    }
    if let NoteGridOutput::Node(node) = graph.output {
        graph.output = NoteGridOutput::Node(remap(node));
    }
    graph.nodes.reverse();
    let saved = serde_json::to_vec(&candidate).unwrap();
    let restored: ProjectCandidate = serde_json::from_slice(&saved).unwrap();
    let restored = restored.validate(owner.snapshot().assets()).unwrap();
    let graph = rack(&restored);
    let analysis = restored
        .analyze_note_graph(graph.id, limits(128, 128))
        .unwrap();
    assert!(analysis.stream_spine()[0] > analysis.stream_spine()[1]);
    assert_eq!(prepared_pitches(&restored), vec![60]);
    assert_eq!(
        serde_json::from_slice::<ProjectCandidate>(&serde_json::to_vec(&restored).unwrap())
            .unwrap()
            .validate(owner.snapshot().assets())
            .unwrap(),
        restored
    );
}

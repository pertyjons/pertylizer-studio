//! Actual metadata helpers against frozen first-encounter/cache semantics.
use super::*;
use crate::{
    authoring::AllocationAuthority,
    canonical_test_fixture as fixture,
    note_grid::{NoteGrid, NoteGridEdge, NoteGridNode, NoteGridOutput, NoteInput, NoteSignal},
    values::PortKey,
};
fn limits() -> NoteTransformLimits {
    NoteTransformLimits {
        graph: NoteGridAnalysisLimits {
            nodes: 32.try_into().unwrap(),
            edges: 64.try_into().unwrap(),
        },
        sources: NoteSourceCount::new(1000),
        material: NoteMaterialCount::new(4096),
        work: NoteTransformWork::new(1_000_000),
    }
}
fn setup() -> (
    crate::document::ProjectCandidate,
    crate::assets::CanonicalAssets,
    PlacementId,
) {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = batch.allocate().unwrap();
    let configs = [
        r#"{"step_lfo":{"steps":[0.0,1.0,0.25],"step_length":120}}"#,
        r#"{"probability_gate":{"probability":0.5,"seed":"13"}}"#,
        r#"{"delay":{"version":2,"delay":120,"repeats":3,"feedback":0.5}}"#,
    ];
    let nodes: Vec<_> = configs
        .into_iter()
        .map(|text| NoteGridNode {
            id: batch.allocate().unwrap(),
            description: String::new(),
            config: serde_json::from_str(text).unwrap(),
        })
        .collect();
    let edges = vec![
        NoteGridEdge {
            id: batch.allocate().unwrap(),
            from: nodes[0].id,
            to: nodes[1].id,
            signal: NoteSignal::Value,
            input: NoteInput::Control(PortKey::try_from("threshold".to_owned()).unwrap()),
        },
        NoteGridEdge {
            id: batch.allocate().unwrap(),
            from: nodes[1].id,
            to: nodes[2].id,
            signal: NoteSignal::Notes,
            input: NoteInput::Notes,
        },
    ];
    let output = NoteGridOutput::Node(nodes[2].id);
    data.note_graphs.push(NoteGrid {
        id: graph,
        name: String::new(),
        description: String::new(),
        color: None,
        nodes,
        edges,
        output,
    });
    data.patterns[0].note_graph = Some(graph);
    data.patterns[0].notes[0].note_graph = Some(graph);
    let mut second = data.patterns[0].notes[0].clone();
    second.id = batch.allocate().unwrap();
    data.patterns[0].note_order.push(second.id);
    data.patterns[0].notes.push(second);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    (data, assets, placement)
}
fn capability() -> ProgramCapabilities<'static> {
    ProgramCapabilities {
        seeded: true,
        generation: true,
        arpeggiation: true,
        scripts: None,
    }
}

fn distinct_graphs() -> (
    crate::document::ProjectCandidate,
    crate::assets::CanonicalAssets,
    PlacementId,
) {
    let (mut data, assets, placement) = setup();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let template = data.note_graphs[0].clone();
    for _ in 0..2 {
        let mut graph = template.clone();
        graph.id = batch.allocate().unwrap();
        let mut map = std::collections::BTreeMap::new();
        for node in &mut graph.nodes {
            let old = node.id;
            node.id = batch.allocate().unwrap();
            map.insert(old, node.id);
        }
        for edge in &mut graph.edges {
            edge.id = batch.allocate().unwrap();
            edge.from = map[&edge.from];
            edge.to = map[&edge.to];
        }
        if let NoteGridOutput::Node(node) = &mut graph.output {
            *node = map[node];
        }
        data.note_graphs.push(graph);
    }
    // First encounter is largest graph ID, then smallest, then middle. Key
    // iteration must still sort IDs, without reordering actual preparation.
    data.patterns[0].note_graph = Some(data.note_graphs[2].id);
    data.patterns[0].notes[0].note_graph = Some(data.note_graphs[0].id);
    data.patterns[0].notes[1].note_graph = Some(data.note_graphs[1].id);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (data, assets, placement)
}
#[test]
fn complete_distinct_graph_metadata_allocation_sum_matches_quote_separately_from_sources_and_analysis()
 {
    let (data, assets, placement) = distinct_graphs();
    let doc = data.validate(&assets).unwrap();
    let cap = limits();
    let quote = doc.note_preparation_storage_quote(placement, cap).unwrap();
    let source_bytes = doc
        .note_source_storage_quote(placement, cap.sources)
        .unwrap()
        .peak_backing_bytes()
        .as_u64();
    let graph_bytes = doc
        .data()
        .note_graphs
        .iter()
        .map(|g| {
            doc.note_graph_storage_quote(g.id, cap.graph)
                .unwrap()
                .peak_backing_bytes()
                .as_u64()
        })
        .sum::<u64>();
    let mut prepared = None;
    let generation = allocation_counter::measure(|| {
        prepared = Some(
            doc.prepare_generation_inputs(
                NotePipelineTarget::Placement(placement),
                PlacementPass::new(0),
                TransportPass::new(0),
                cap,
            )
            .unwrap(),
        );
    });
    let (sources, controls, _) = prepared.unwrap();
    let mut programs = None;
    let program_count = allocation_counter::measure(|| {
        programs = Some(
            doc.prepare_program_cache(
                &doc.data().patterns[0],
                true,
                quote.cache_entries(),
                cap.graph,
                Some(&controls),
                capability(),
            )
            .unwrap(),
        );
    });
    let mut onsets = None;
    let onset_count = allocation_counter::measure(|| {
        onsets = Some(prepare_raw_onsets(&sources, true).unwrap());
    });
    // Each distinct graph is analyzed three times during source/control
    // preparation and once during program construction. Those owners and the
    // source body's owners are separately quoted and measured elsewhere.
    assert_eq!(
        generation.bytes_total + program_count.bytes_total + onset_count.bytes_total
            - source_bytes
            - 4 * graph_bytes,
        quote.backing_bytes().as_u64()
    );
    assert_eq!(programs.unwrap().keys().count(), 3);
    assert_eq!(controls.keys().count(), 3);
    assert_eq!(onsets.unwrap().len(), 2);
}
#[test]
fn selected_note_backing_is_exact_sorted_idempotent_and_refuses_growth() {
    let (data, _, _) = setup();
    let ids = data.patterns[0]
        .notes
        .iter()
        .map(|n| n.id)
        .collect::<Vec<_>>();
    let mut selected = None;
    let counted = allocation_counter::measure(|| {
        selected = Some(SelectedNoteIds::prepare(NoteSourceCount::new(2)).unwrap());
    });
    assert_eq!(
        counted.bytes_total,
        SelectedNoteIds::required_heap(NoteSourceCount::new(2))
            .unwrap()
            .as_u64()
    );
    let mut selected = selected.unwrap();
    let counted = allocation_counter::measure(|| {
        selected.insert(ids[1]).unwrap();
        selected.insert(ids[0]).unwrap();
        selected.insert(ids[1]).unwrap();
        assert!(selected.contains(&ids[0]));
        assert!(selected.contains(&ids[1]));
    });
    assert_eq!(counted.count_total, 0);
    assert_eq!(selected.iter().copied().collect::<Vec<_>>(), ids);
    let mut empty = SelectedNoteIds::prepare(NoteSourceCount::new(0)).unwrap();
    assert_eq!(
        empty.insert(ids[0]),
        Err(NoteSourceError::StorageCapacity("selected seeds"))
    );
}

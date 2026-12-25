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
fn control_snapshot<'a>(
    cache: &ControlCache<'a>,
) -> Vec<(GraphId, Vec<(NodeId, ControlSource<'a>)>)> {
    cache
        .iter()
        .map(|(graph, control)| (*graph, control.iter().copied().collect()))
        .collect()
}
fn old_snapshot<'a>(
    cache: &std::collections::BTreeMap<
        GraphId,
        std::collections::BTreeMap<NodeId, ControlSource<'a>>,
    >,
) -> Vec<(GraphId, Vec<(NodeId, ControlSource<'a>)>)> {
    cache
        .iter()
        .map(|(graph, control)| (*graph, control.iter().map(|(k, v)| (*k, *v)).collect()))
        .collect()
}
fn capability() -> ProgramCapabilities<'static> {
    ProgramCapabilities {
        seeded: true,
        generation: true,
        arpeggiation: true,
        scripts: None,
    }
}
fn compare(doc: &ProjectDocument, placement: PlacementId, cap: NoteTransformLimits) {
    let mut quote = None;
    let counted = allocation_counter::measure(|| {
        quote = Some(doc.note_preparation_storage_quote(placement, cap));
    });
    assert_eq!(counted.count_total, 0);
    let actual = doc.prepare_generation_inputs(
        NotePipelineTarget::Placement(placement),
        PlacementPass::new(2),
        TransportPass::new(3),
        cap,
    );
    let old = original::generation(
        doc,
        placement,
        PlacementPass::new(2),
        TransportPass::new(3),
        cap,
    );
    match (actual, old) {
        (Ok((sources, controls, tempo)), Ok((old_sources, old_controls, old_tempo))) => {
            assert_eq!(sources, old_sources);
            assert_eq!(tempo, old_tempo);
            assert_eq!(control_snapshot(&controls), old_snapshot(&old_controls));
            let quote = quote.unwrap().unwrap();
            let pattern = &doc.data().patterns[0];
            let requires = pattern.note_graph.is_none_or(|graph| {
                doc.analyze_note_graph(graph, cap.graph)
                    .unwrap()
                    .seeded_input()
                    == NoteGridSeedInput::Required
            });
            let mut programs = None;
            let counted = allocation_counter::measure(|| {
                programs = Some(doc.prepare_program_cache(
                    pattern,
                    requires,
                    quote.cache_entries(),
                    cap.graph,
                    Some(&controls),
                    capability(),
                ));
            });
            let programs = programs.unwrap();
            let expected = original::program_cache(
                doc,
                pattern,
                requires,
                cap.graph,
                Some(&old_controls),
                capability(),
            );
            match (programs, expected) {
                (Ok(programs), Ok(expected)) => {
                    let mut graph_bytes = 0_u64;
                    let mut expected_metadata =
                        FixedMap::<GraphId, Program<'_>>::required_heap(quote.cache_entries())
                            .unwrap()
                            .as_u64();
                    assert_eq!(
                        programs.keys().copied().collect::<Vec<_>>(),
                        expected.keys().copied().collect::<Vec<_>>()
                    );
                    for (graph, expected) in expected {
                        let program = programs.get(&graph).unwrap();
                        assert_eq!(program.stages, expected.stages);
                        assert_eq!(program.generator, expected.generator);
                        assert_eq!(program.requires_seeded, expected.requires_seeded);
                        assert_eq!(program.scripts.is_some(), expected.scripts.is_some());
                        assert_eq!(
                            program.controls.iter().copied().collect::<Vec<_>>(),
                            expected.controls.into_iter().collect::<Vec<_>>()
                        );
                        graph_bytes += doc
                            .note_graph_storage_quote(graph, cap.graph)
                            .unwrap()
                            .peak_backing_bytes()
                            .as_u64();
                        expected_metadata += u64::try_from(
                            std::alloc::Layout::array::<(NodeId, &NoteGridConfig)>(
                                program.stages.capacity(),
                            )
                            .unwrap()
                            .size(),
                        )
                        .unwrap()
                            + program.controls.backing_bytes().unwrap().as_u64();
                    }
                    assert_eq!(counted.bytes_total, graph_bytes + expected_metadata);
                    let controls_bytes = controls.backing_bytes().unwrap().as_u64()
                        + controls
                            .iter()
                            .map(|(_, graph)| graph.backing_bytes().unwrap().as_u64())
                            .sum::<u64>();
                    assert!(expected_metadata + controls_bytes <= quote.backing_bytes().as_u64());
                }
                (Err(actual), Err(expected)) => {
                    assert_eq!(actual, expected);
                    assert_eq!(counted.bytes_current, 0);
                }
                _ => panic!("mismatching program cache outcomes"),
            }
        }
        (Err(actual), Err(expected)) => assert_eq!(actual, expected),
        _ => panic!("mismatching generation outcomes"),
    }
}
#[test]
fn metadata_shared_graph_roles_scalar_values_stages_and_quotes_match_original() {
    let (base, assets, placement) = setup();
    let doc = base.clone().validate(&assets).unwrap();
    compare(&doc, placement, limits());
    let (_, controls, _) = doc
        .prepare_generation_inputs(
            NotePipelineTarget::Placement(placement),
            PlacementPass::new(0),
            TransportPass::new(0),
            limits(),
        )
        .unwrap();
    let old = original::generation(
        &doc,
        placement,
        PlacementPass::new(0),
        TransportPass::new(0),
        limits(),
    )
    .unwrap()
    .1;
    for (graph, table) in controls.iter() {
        for (node, source) in table.iter() {
            for tick in [-240, 0, 119, 120, 241] {
                assert_eq!(
                    source.sample(LocalNoteTick::new(tick), &[LocalNoteTick::new(0)]),
                    old[graph][node].sample(LocalNoteTick::new(tick), &[LocalNoteTick::new(0)])
                );
            }
        }
    }
    let mut reversed = doc.candidate();
    reversed.patterns[0].notes.reverse();
    reversed.patterns[0].note_order.reverse();
    reversed.note_graphs[0].nodes.reverse();
    reversed.note_graphs[0].edges.reverse();
    compare(&reversed.validate(&assets).unwrap(), placement, limits());
    let mut small = limits();
    small.sources = NoteSourceCount::new(1);
    compare(&doc, placement, small);
    let mut small = limits();
    small.graph.nodes = 1.try_into().unwrap();
    compare(&doc, placement, small);
}
#[test]
fn unused_oversized_note_graphs_and_inactive_unsupported_metadata_stay_unused() {
    let (mut data, assets, placement) = setup();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = batch.allocate().unwrap();
    let node = batch.allocate().unwrap();
    data.note_graphs.push(NoteGrid {id:graph,name:String::new(),description:String::new(),color:None,nodes:vec![NoteGridNode {id:node,description:String::new(),config:serde_json::from_str(r#"{"euclidean":{"steps":8,"pulses":3,"rotation":1,"step_length":120,"pitch":65,"velocity":0.7}}"#).unwrap()}],edges:Vec::new(),output:NoteGridOutput::Node(node)});
    data.patterns[0].note_graph = Some(graph);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let doc = data.validate(&assets).unwrap();
    let mut cap = limits();
    cap.graph.nodes = 1.try_into().unwrap();
    compare(&doc, placement, cap);
    let (mut data, assets, placement) = setup();
    data.note_graphs[0].nodes[0].config = serde_json::from_value(
        serde_json::json!({"step_lfo":{"steps":vec![0.5;65],"step_length":120}}),
    )
    .unwrap();
    compare(&data.validate(&assets).unwrap(), placement, limits());
    let (mut data, assets, placement) = setup();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    data.note_graphs[0].nodes.push(NoteGridNode {
        id: batch.allocate().unwrap(),
        description: String::new(),
        config: serde_json::from_str(r#"{"script":{"source":"uncompiled inactive source"}}"#)
            .unwrap(),
    });
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    compare(&data.validate(&assets).unwrap(), placement, limits());
}
#[test]
fn absent_graphs_and_empty_patterns_keep_zero_source_selection_and_cache_semantics() {
    let (mut data, assets, placement) = setup();
    data.patterns[0].note_graph = None;
    for note in &mut data.patterns[0].notes {
        note.note_graph = None;
    }
    let doc = data.clone().validate(&assets).unwrap();
    compare(&doc, placement, limits());
    data.patterns[0].notes.clear();
    data.patterns[0].note_order.clear();
    compare(&data.validate(&assets).unwrap(), placement, limits());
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
    compare(&doc, placement, cap);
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
fn first_encounter_diagnostics_tempo_inventory_and_inactive_stages_match_original() {
    let (mut data, assets, placement) = distinct_graphs();
    for graph in &mut data.note_graphs {
        graph.nodes[0].config = serde_json::from_value(
            serde_json::json!({"step_lfo":{"steps":vec![0.5;65],"step_length":120}}),
        )
        .unwrap();
    }
    compare(&data.validate(&assets).unwrap(), placement, limits());
    let (mut staged, staged_assets, staged_placement) = distinct_graphs();
    for graph in &mut staged.note_graphs {
        graph.nodes[2].config =
            serde_json::from_str(r#"{"script":{"source":"out.pitch = 65"}}"#).unwrap();
    }
    compare(
        &staged.validate(&staged_assets).unwrap(),
        staged_placement,
        limits(),
    );
    let (mut data, assets, placement) = setup();
    data.note_graphs[0].nodes[2].config=serde_json::from_str(r#"{"arpeggiator":{"mode":"custom","rate":{"milli_hertz":4000},"octaves":1,"gate":0.75,"swing":0.2,"velocity":"as_played","latch":false,"legato":false,"continuous_phase":false,"custom":[0,7]}}"#).unwrap();
    let doc = data.validate(&assets).unwrap();
    compare(&doc, placement, limits());
    assert!(
        doc.prepare_generation_inputs(
            NotePipelineTarget::Placement(placement),
            PlacementPass::new(0),
            TransportPass::new(0),
            limits()
        )
        .unwrap()
        .2
    );
    let (mut data, assets, placement) = setup();
    data.note_graphs[0].nodes[2].config =
        serde_json::from_str(r#"{"script":{"source":"out.pitch = 65"}}"#).unwrap();
    compare(&data.validate(&assets).unwrap(), placement, limits());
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

//! Order independence and exact backing-allocation witnesses.
use super::super::{NoteGridEdge, NoteGridNode};
use super::*;
use crate::{
    authoring::{AllocationAuthority, AllocationBatch},
    identity::{AllocationState, ProjectNamespace},
    values::PortKey,
};
fn batch() -> AllocationBatch {
    AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([73; 16]))).begin()
}
fn node(batch: &mut AllocationBatch, kind: usize) -> NoteGridNode {
    let config = match kind {
        0 => r#"{"script":{"source":"out.pitch = 60"}}"#,
        1 => r#"{"delay":{"version":2,"delay":120,"repeats":3,"feedback":0.5}}"#,
        2 => {
            r#"{"euclidean":{"steps":8,"pulses":3,"rotation":1,"step_length":240,"pitch":65,"velocity":0.6}}"#
        }
        3 => r#"{"envelope":{"attack":0,"decay":120,"peak":1.0,"trigger":"source_onset"}}"#,
        4 => r#"{"envelope":{"attack":0,"decay":120,"peak":1.0,"trigger":"stream_onset"}}"#,
        5 => r#"{"step_lfo":{"steps":[1.0,0.5],"step_length":120}}"#,
        _ => r#"{"probability_gate":{"probability":0.5,"seed":"13"}}"#,
    };
    NoteGridNode {
        id: batch.allocate().unwrap(),
        description: String::new(),
        config: serde_json::from_str(config).unwrap(),
    }
}
fn graph(kinds: &[usize]) -> (NoteGrid, AllocationBatch) {
    let mut batch = batch();
    let id = batch.allocate().unwrap();
    let nodes = kinds.iter().map(|kind| node(&mut batch, *kind)).collect();
    (
        NoteGrid {
            id,
            name: String::new(),
            description: String::new(),
            color: None,
            nodes,
            edges: Vec::new(),
            output: NoteGridOutput::Source,
        },
        batch,
    )
}
fn edge(
    graph: &mut NoteGrid,
    batch: &mut AllocationBatch,
    from: usize,
    to: usize,
    input: Option<&str>,
) {
    graph.edges.push(NoteGridEdge {
        id: batch.allocate().unwrap(),
        from: graph.nodes[from].id,
        to: graph.nodes[to].id,
        signal: if input.is_some() {
            NoteSignal::Value
        } else {
            NoteSignal::Notes
        },
        input: input.map_or(NoteInput::Notes, |name| {
            NoteInput::Control(PortKey::try_from(name.to_owned()).unwrap())
        }),
    });
}
fn limits() -> NoteGridAnalysisLimits {
    NoteGridAnalysisLimits {
        nodes: 128.try_into().unwrap(),
        edges: 1024.try_into().unwrap(),
    }
}
/// Storage order carries no meaning, so reversing it must not change the outcome.
fn check_order(graph: &NoteGrid) {
    let mut reversed = graph.clone();
    reversed.nodes.reverse();
    reversed.edges.reverse();
    // A graph with several faults may name another of them first.
    assert_eq!(
        analyze(graph, limits()).ok(),
        analyze(&reversed, limits()).ok(),
        "graph {graph:?}"
    );
}
fn measured(graph: &NoteGrid) -> NoteGridAnalysis {
    let mut quote = None;
    let count = allocation_counter::measure(|| {
        quote = Some(NoteGridStorageQuote::for_graph(graph, limits()).unwrap());
    });
    assert_eq!(count.count_total, 0);
    let quote = quote.unwrap();
    let mut result = None;
    let allocations = allocation_counter::measure(|| {
        result = Some(analyze(graph, limits()).unwrap());
    });
    assert_eq!(allocations.bytes_total, quote.peak_backing_bytes().as_u64());
    assert_eq!(allocations.bytes_max, quote.peak_backing_bytes().as_u64());
    let result = result.unwrap();
    assert_eq!(
        u64::try_from(allocations.bytes_current).unwrap(),
        result.backing_bytes().unwrap().as_u64()
    );
    assert_eq!(
        result.backing_bytes().unwrap(),
        quote.retained_backing_bytes()
    );
    result
}
fn refused_within_quote(graph: &NoteGrid, expected: NoteGridAnalysisError) {
    let quote = NoteGridStorageQuote::for_graph(graph, limits()).unwrap();
    let allocation = allocation_counter::measure(|| {
        assert_eq!(analyze(graph, limits()), Err(expected));
    });
    assert_eq!(allocation.bytes_total, quote.peak_backing_bytes().as_u64());
    assert_eq!(allocation.bytes_max, quote.peak_backing_bytes().as_u64());
    assert_eq!(allocation.bytes_current, 0);
    assert_eq!(allocation.count_current, 0);
}
#[test]
fn three_node_graphs_do_not_depend_on_storage_order() {
    let pairs = [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)];
    for a in 0..7 {
        for b in 0..7 {
            for c in 0..7 {
                for mask in 0..64 {
                    let (mut g, mut batch) = graph(&[a, b, c]);
                    for (bit, (from, to)) in pairs.iter().copied().enumerate() {
                        if mask & (1 << bit) != 0 {
                            let input = if g.nodes[from].config.value_output() {
                                Some(if (mask + from) % 2 == 0 {
                                    "in1"
                                } else {
                                    "threshold"
                                })
                            } else {
                                None
                            };
                            edge(&mut g, &mut batch, from, to, input);
                        }
                    }
                    check_order(&g);
                    g.output = NoteGridOutput::Node(g.nodes[2].id);
                    check_order(&g);
                }
            }
        }
    }
}
#[test]
fn inactive_final_stream_reader_moves_after_terminal_without_joining_active_closure() {
    // Reader has a smaller stable ID than the terminal, but a virtual edge
    // orders it after the terminal. No drawn edge makes it active.
    let (mut g, _) = graph(&[4, 0]);
    g.output = NoteGridOutput::Node(g.nodes[1].id);
    let result = measured(&g);
    check_order(&g);
    assert_eq!(result.processing_order(), [g.nodes[1].id, g.nodes[0].id]);
    assert_eq!(result.active_nodes(), [g.nodes[1].id]);
    assert_eq!(
        result.native_external_reads(),
        [NoteGridRead {
            node: g.nodes[1].id,
            source: NoteGridReadSource::SeededNotes
        }]
    );
    g.output = NoteGridOutput::Source;
    let result = measured(&g);
    check_order(&g);
    assert_eq!(result.processing_order(), [g.nodes[0].id, g.nodes[1].id]);
    assert!(result.active_nodes().is_empty());
    assert!(result.native_external_reads().is_empty());
}
#[test]
fn parallel_control_inputs_and_shared_ancestors_keep_multiplicity_and_pending_bound() {
    let (mut g, mut batch) = graph(&[5, 0, 0, 0]);
    edge(&mut g, &mut batch, 0, 1, Some("in1"));
    edge(&mut g, &mut batch, 0, 1, Some("in2"));
    edge(&mut g, &mut batch, 0, 2, Some("in1"));
    edge(&mut g, &mut batch, 1, 2, None);
    edge(&mut g, &mut batch, 2, 3, None);
    g.output = NoteGridOutput::Node(g.nodes[3].id);
    let result = measured(&g);
    check_order(&g);
    assert_eq!(result.active_nodes().len(), 4);
    let expected = result.clone();
    g.nodes.reverse();
    g.edges.reverse();
    assert_eq!(measured(&g), expected);
    check_order(&g);
}
#[test]
fn exact_graph_backings_cover_empty_disconnected_generator_and_read_inventory_variants() {
    let (empty, _) = graph(&[]);
    drop(measured(&empty));
    check_order(&empty);
    let (mut g, _) = graph(&[0, 1, 2, 3, 4, 5, 6]);
    drop(measured(&g));
    check_order(&g);
    g.output = NoteGridOutput::Node(g.nodes[2].id);
    let result = measured(&g);
    check_order(&g);
    assert_eq!(result.seeded_input(), NoteGridSeedInput::Unused);
    for config in [
        r#"{"arpeggiator":{"mode":"custom","rate":{"ticks":40},"octaves":2,"gate":0.75,"swing":0.2,"velocity":"ramp_up","latch":true,"legato":true,"continuous_phase":true,"custom":[0,7,12]}}"#,
        r#"{"arpeggiator":{"mode":"custom","rate":{"milli_hertz":4000},"octaves":2,"gate":0.75,"swing":0.2,"velocity":"ramp_up","latch":true,"legato":true,"continuous_phase":true,"custom":[0,7,12]}}"#,
        r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":10,"direction":"up"}}"#,
    ] {
        g.nodes[0].config = serde_json::from_str(config).unwrap();
        drop(measured(&g));
        check_order(&g);
    }
}
#[test]
fn caps_refuse_without_allocation_and_cycle_output_and_writer_errors_remain() {
    let (mut g, mut batch) = graph(&[0, 0, 0]);
    edge(&mut g, &mut batch, 0, 1, None);
    edge(&mut g, &mut batch, 1, 2, None);
    edge(&mut g, &mut batch, 2, 0, None);
    check_order(&g);
    refused_within_quote(&g, NoteGridAnalysisError::Cycle);
    let cap = NoteGridAnalysisLimits {
        nodes: 2.try_into().unwrap(),
        edges: 1024.try_into().unwrap(),
    };
    let allocations = allocation_counter::measure(|| {
        assert_eq!(analyze(&g, cap), Err(NoteGridAnalysisError::Capacity));
        assert_eq!(
            NoteGridStorageQuote::for_graph(&g, cap),
            Err(NoteGridAnalysisError::Capacity)
        );
    });
    assert_eq!(allocations.count_total, 0);
    g.output = NoteGridOutput::Node(g.nodes[1].id);
    check_order(&g);
    assert_eq!(
        analyze(&g, limits()),
        Err(NoteGridAnalysisError::OutputConsumed(g.nodes[1].id))
    );
    let (mut g, mut batch) = graph(&[4, 0]);
    edge(&mut g, &mut batch, 0, 1, Some("in1"));
    g.output = NoteGridOutput::Node(g.nodes[1].id);
    check_order(&g);
    refused_within_quote(&g, NoteGridAnalysisError::Cycle);
}

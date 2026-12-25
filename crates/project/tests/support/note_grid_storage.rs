//! Public document wrapper bounds and canonical diagnostic-order adversaries.
use super::*;
use perty_project::note_grid::{
    NoteGridAnalysisError, NoteGridEdge, NoteGridOutput, NoteInput, NoteSignal,
};

#[test]
fn pattern_graph_quote_covers_used_unused_and_absent_graph_seeds_without_copying_input() {
    let (candidate, assets) = note_grid_fixture();
    for mode in 0..3 {
        let mut data = candidate.clone();
        match mode {
            0 => {}
            1 => data.note_graphs[0].output = NoteGridOutput::Node(data.note_graphs[0].nodes[4].id),
            _ => data.patterns[0].note_graph = None,
        }
        let document = data.validate(&assets).unwrap();
        let pattern = document.data().patterns[0].id;
        let mut quote = None;
        let quotation = allocation_counter::measure(|| {
            quote = Some(
                document
                    .pattern_note_graph_storage_quote(pattern, note_grid_limits())
                    .unwrap(),
            );
        });
        assert_eq!(quotation.count_total, 0);
        let quote = quote.unwrap();
        let mut result = None;
        let allocations = allocation_counter::measure(|| {
            result = Some(
                document
                    .analyze_pattern_note_graph(pattern, note_grid_limits())
                    .unwrap(),
            );
        });
        let result = result.unwrap();
        assert!(allocations.bytes_total <= quote.peak_backing_bytes().as_u64());
        assert!(allocations.bytes_max <= quote.peak_backing_bytes().as_u64());
        assert_eq!(
            u64::try_from(allocations.bytes_current).unwrap(),
            result.backing_bytes().unwrap().as_u64()
        );
        assert!(result.backing_bytes().unwrap() <= quote.retained_backing_bytes());
        if mode == 1 {
            assert!(result.seeded_sources().is_empty());
        } else {
            assert_eq!(
                result.seeded_sources().len(),
                document.data().patterns[0].notes.len()
            );
            assert_eq!(
                result.backing_bytes().unwrap(),
                quote.retained_backing_bytes()
            );
        }
        let mut reversed = document.candidate();
        reversed.note_graphs[0].nodes.reverse();
        reversed.note_graphs[0].edges.reverse();
        reversed.patterns[0].notes.reverse();
        let reversed = reversed.validate(&assets).unwrap();
        assert_eq!(
            reversed
                .pattern_note_graph_storage_quote(pattern, note_grid_limits())
                .unwrap(),
            quote
        );
        assert_eq!(
            reversed
                .analyze_pattern_note_graph(pattern, note_grid_limits())
                .unwrap(),
            result
        );
    }
}

#[test]
fn public_graph_and_pattern_caps_refuse_before_construction_allocates() {
    let (candidate, assets) = note_grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    let graph = document.data().note_graphs[0].id;
    let pattern = document.data().patterns[0].id;
    for limited in [
        perty_project::note_grid::NoteGridAnalysisLimits {
            nodes: 1.try_into().unwrap(),
            ..note_grid_limits()
        },
        perty_project::note_grid::NoteGridAnalysisLimits {
            edges: 1.try_into().unwrap(),
            ..note_grid_limits()
        },
    ] {
        let observed = allocation_counter::measure(|| {
            assert_eq!(
                document.note_graph_storage_quote(graph, limited),
                Err(NoteGridAnalysisError::Capacity)
            );
            assert_eq!(
                document.pattern_note_graph_storage_quote(pattern, limited),
                Err(NoteGridAnalysisError::Capacity)
            );
            assert_eq!(
                document.analyze_note_graph(graph, limited),
                Err(NoteGridAnalysisError::Capacity)
            );
            assert_eq!(
                document.analyze_pattern_note_graph(pattern, limited),
                Err(NoteGridAnalysisError::Capacity)
            );
        });
        assert_eq!(observed.count_total, 0);
    }
    let mut quote = None;
    let mut result = None;
    let counting = allocation_counter::measure(|| {
        quote = Some(
            document
                .note_graph_storage_quote(graph, note_grid_limits())
                .unwrap(),
        );
    });
    assert_eq!(counting.count_total, 0);
    let quote = quote.unwrap();
    let build = allocation_counter::measure(|| {
        result = Some(
            document
                .analyze_note_graph(graph, note_grid_limits())
                .unwrap(),
        );
    });
    assert_eq!(build.bytes_total, quote.peak_backing_bytes().as_u64());
    assert_eq!(build.bytes_max, quote.peak_backing_bytes().as_u64());
    assert_eq!(
        result.unwrap().backing_bytes().unwrap(),
        quote.retained_backing_bytes()
    );
}

#[test]
fn changing_edge_ids_changes_error_precedence_at_the_original_validation_point() {
    let (mut candidate, assets) = note_grid_fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = &mut candidate.note_graphs[0];
    graph.edges.clear();
    graph.output = NoteGridOutput::Source;
    let branch = graph.nodes[0].id;
    let value = graph.nodes[6].id;
    for (from, to) in [(0, 1), (0, 2), (6, 2)] {
        graph.edges.push(NoteGridEdge {
            id: mint(&mut batch),
            from: graph.nodes[from].id,
            to: graph.nodes[to].id,
            signal: NoteSignal::Notes,
            input: NoteInput::Notes,
        });
    }
    let graph_id = graph.id;
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let first = candidate.clone().validate(&assets).unwrap();
    assert_eq!(
        first.analyze_note_graph(graph_id, note_grid_limits()),
        Err(NoteGridAnalysisError::StreamFanOut(branch))
    );
    let graph = &mut candidate.note_graphs[0];
    let second = graph.edges[1].id;
    graph.edges[1].id = graph.edges[2].id;
    graph.edges[2].id = second;
    let second = candidate.validate(&assets).unwrap();
    assert_eq!(
        second.analyze_note_graph(graph_id, note_grid_limits()),
        Err(NoteGridAnalysisError::Port(value))
    );
}

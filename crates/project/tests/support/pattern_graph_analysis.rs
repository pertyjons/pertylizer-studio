//! Pattern graph analysis, its limits and canonical diagnostic-order adversaries.
use super::*;
use perty_project::note_grid::{
    NoteGridAnalysisError, NoteGridEdge, NoteGridOutput, NoteInput, NoteSignal,
};

#[test]
fn pattern_analysis_lists_the_seeds_a_graph_uses() {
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
        let result = document
            .analyze_pattern_note_graph(pattern, note_grid_limits())
            .unwrap();
        if mode == 1 {
            assert!(result.seeded_sources().is_empty());
        } else {
            assert_eq!(
                result.seeded_sources().len(),
                document.data().patterns[0].notes.len()
            );
        }
        let mut reversed = document.candidate();
        reversed.note_graphs[0].nodes.reverse();
        reversed.note_graphs[0].edges.reverse();
        reversed.patterns[0].notes.reverse();
        let reversed = reversed.validate(&assets).unwrap();
        assert_eq!(
            reversed
                .analyze_pattern_note_graph(pattern, note_grid_limits())
                .unwrap(),
            result
        );
    }
}

#[test]
fn graph_and_pattern_analysis_refuse_more_than_their_limits() {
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
        assert_eq!(
            document.analyze_note_graph(graph, limited),
            Err(NoteGridAnalysisError::Capacity)
        );
        assert_eq!(
            document.analyze_pattern_note_graph(pattern, limited),
            Err(NoteGridAnalysisError::Capacity)
        );
    }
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

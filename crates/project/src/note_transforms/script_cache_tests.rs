use super::*;

use crate::{
    authoring::AllocationAuthority,
    canonical_test_fixture as fixture,
    note_grid::{NoteGrid, NoteGridEdge, NoteGridNode, NoteGridOutput, NoteInput, NoteSignal},
    values::PortKey,
};
fn setup(
    specs: &[(&[&str], Option<&str>)],
    control_steps: usize,
) -> (ProjectDocument, Vec<GraphId>, GraphId, PlacementId) {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut ids = Vec::new();
    for (sources, inactive) in specs {
        let graph = batch.allocate().unwrap();
        ids.push(graph);
        let mut nodes: Vec<_> = sources
            .iter()
            .map(|source| NoteGridNode {
                id: batch.allocate().unwrap(),
                description: String::new(),
                config: NoteGridConfig::Script {
                    source: (*source).to_owned(),
                },
            })
            .collect();
        let mut edges: Vec<_> = nodes
            .windows(2)
            .map(|pair| NoteGridEdge {
                id: batch.allocate().unwrap(),
                from: pair[0].id,
                to: pair[1].id,
                signal: NoteSignal::Notes,
                input: NoteInput::Notes,
            })
            .collect();
        let output = nodes
            .last()
            .map_or(NoteGridOutput::Source, |n| NoteGridOutput::Node(n.id));
        if control_steps > 0 && !nodes.is_empty() {
            let control=NoteGridNode{id:batch.allocate().unwrap(),description:String::new(),config:serde_json::from_value(serde_json::json!({"step_lfo":{"steps":vec![0.5;control_steps],"step_length":120}})).unwrap()};
            for node in &nodes {
                edges.push(NoteGridEdge {
                    id: batch.allocate().unwrap(),
                    from: control.id,
                    to: node.id,
                    signal: NoteSignal::Value,
                    input: NoteInput::Control(PortKey::try_from("in1".to_owned()).unwrap()),
                });
            }
            nodes.push(control);
        }
        if let Some(source) = inactive {
            nodes.push(NoteGridNode {
                id: batch.allocate().unwrap(),
                description: String::new(),
                config: NoteGridConfig::Script {
                    source: (*source).to_owned(),
                },
            });
        }
        data.note_graphs.push(NoteGrid {
            id: graph,
            name: String::new(),
            description: String::new(),
            color: None,
            nodes,
            edges,
            output,
        });
    }
    data.patterns[0].note_graph = ids.first().copied();
    data.patterns[0].notes[0].note_graph = ids.first().copied();
    let missing = batch.allocate().unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    (data.validate(&assets).unwrap(), ids, missing, placement)
}
fn limits() -> NoteTransformLimits {
    material_tests::limits()
}
#[test]
fn an_import_with_a_bad_missing_or_oversized_graph_is_refused() {
    let oversized = " ".repeat(4097);
    let (doc, ids, missing, _) = setup(
        &[
            (&["arr a = [0,1]\nout.pitch = a[99]"], Some(&oversized)),
            (&["out.vel = missing"], Some("@")),
        ],
        0,
    );
    for graphs in [
        ids.clone(),
        vec![ids[1], ids[0]],
        vec![ids[0], ids[0]],
        vec![ids[1], missing],
        vec![missing, ids[1]],
        Vec::new(),
    ] {
        for nodes in [1, 32] {
            let mut cap = limits();
            cap.graph.nodes = nodes.try_into().unwrap();
            let checked = doc.check_imported_note_graph_sources(
                || graphs.iter().copied(),
                cap.graph,
                cap.work,
            );
            // The second graph does not compile, and the third is missing.
            assert_eq!(
                checked.is_ok(),
                graphs.iter().all(|graph| *graph == ids[0]) && (nodes == 32 || graphs.is_empty())
            );
        }
    }
}

#[test]
fn inactive_source_output_and_bad_topology_preserve_inventory_and_first_error() {
    let oversized = " ".repeat(4097);
    let (doc, ids, _, _) = setup(&[(&[], Some(&oversized))], 0);
    let actual = doc
        .check_imported_note_graph_sources(|| ids.iter().copied(), limits().graph, limits().work)
        .unwrap();
    assert!(actual.diagnostics.is_empty());
    assert_eq!(actual.inactive_scripts.len(), 1);
    let (doc, ids, _, _) = setup(
        &[
            (&["out.vel = missing"], None),
            (&["out.vel = 1", "out.vel = 1"], None),
        ],
        0,
    );
    let mut data = doc.candidate();
    let graph = data
        .note_graphs
        .iter_mut()
        .find(|g| g.id == ids[1])
        .unwrap();
    // Reuse the existing edge ID: change its writer into a self-cycle.
    graph.edges[0].from = graph.edges[0].to;
    let assets = fixture::fixture().1;
    let doc = data.validate(&assets).unwrap();
    for graphs in [ids.clone(), vec![ids[1], ids[0]]] {
        let actual = doc.check_imported_note_graph_sources(
            || graphs.iter().copied(),
            limits().graph,
            limits().work,
        );
        assert!(actual.is_err());
    }
}

//! Binds a chain of note nodes to the first pattern of a project.
use perty_project::{authoring::AllocationAuthority, document::ProjectCandidate, note_grid::*};

pub fn bind(candidate: &mut ProjectCandidate, configs: Vec<NoteGridConfig>) {
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let mut graph = NoteGrid {
        id: batch.allocate().unwrap(),
        name: "Rack".into(),
        description: String::new(),
        color: None,
        nodes: Vec::new(),
        edges: Vec::new(),
        output: NoteGridOutput::Source,
    };
    for config in configs {
        let id = batch.allocate().unwrap();
        if let NoteGridOutput::Node(from) = graph.output {
            graph.edges.push(NoteGridEdge {
                id: batch.allocate().unwrap(),
                from,
                to: id,
                signal: NoteSignal::Notes,
                input: NoteInput::Notes,
            });
        }
        graph.nodes.push(NoteGridNode {
            id,
            description: String::new(),
            config,
        });
        graph.output = NoteGridOutput::Node(id);
    }
    candidate.patterns[0].note_graph = Some(graph.id);
    candidate.note_graphs.push(graph);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
}

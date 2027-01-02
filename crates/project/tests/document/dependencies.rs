//! Native note source dependencies.
use super::*;

#[test]
fn native_dependencies_describe_incoming_strum_and_arp_streams_without_global_pitch_views() {
    use perty_project::note_grid::*;
    let (document, _, _) = transform_fixture(vec![
        transform_config(
            r#"{"chord":{"selection":"all","intervals":[0,7],"strum":3,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
        ),
        arp_config("up", json!({"ticks":10})),
    ]);
    let graph = &document.data().note_graphs[0];
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert_eq!(
        analysis.active_nodes(),
        &[graph.nodes[0].id, graph.nodes[1].id]
    );
    assert_eq!(
        analysis.native_external_reads(),
        &[NoteGridRead {
            node: graph.nodes[0].id,
            source: NoteGridReadSource::SeededNotes
        }]
    );
    for node in [graph.nodes[0].id, graph.nodes[1].id] {
        for source in [
            NoteGridReadSource::RawNotes,
            NoteGridReadSource::UpstreamPitchView,
        ] {
            assert!(
                analysis
                    .external_reads()
                    .contains(&NoteGridRead { node, source })
            );
        }
    }
}

#[test]
fn native_dependency_source_passthrough_has_no_synthetic_active_node() {
    use perty_project::note_grid::*;
    let (document, _, _) = transform_fixture(vec![]);
    let graph = &document.data().note_graphs[0];
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert_eq!(analysis.seeded_input(), NoteGridSeedInput::Required);
    assert!(analysis.active_nodes().is_empty());
    assert!(analysis.native_external_reads().is_empty());
    assert!(!analysis.processing_order().is_empty());
    assert!(!analysis.external_reads().is_empty());
}

#[test]
fn native_generator_to_arp_dependencies_do_not_require_raw_or_seeded_notes() {
    use perty_project::note_grid::*;
    let (document, _, placement) = empty_generator_fixture(vec![
        euclidean(1, 1, 0, 10),
        arp_config("up", json!({"ticks":10})),
    ]);
    let graph = &document.data().note_graphs[0];
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert_eq!(analysis.seeded_input(), NoteGridSeedInput::Unused);
    assert_eq!(
        analysis.active_nodes(),
        &[graph.nodes[0].id, graph.nodes[1].id]
    );
    assert!(analysis.native_external_reads().is_empty());
    let generated = arpeggiate(&document, placement, 0, 30).unwrap();
    assert_eq!(generated.notes().len(), 3);
    assert!(generated.sources().raw().is_empty());
}

#[test]
fn native_dependency_closure_includes_connected_envelope_control_but_not_inactive_views() {
    use perty_project::note_grid::*;
    let (document, _, placement) = controlled_fixture(
        vec![pass_all_gate()],
        NoteGridConfig::Envelope {
            attack: TickSpan::new(0),
            decay: TickSpan::new(100),
            peak: UnitValue::MAX,
            trigger: EnvelopeTrigger::SourceOnset,
        },
        NoteSignal::Value,
    );
    let graph = &document.data().note_graphs[0];
    let target = graph.nodes[0].id;
    let scalar = graph.nodes[11].id;
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert_eq!(analysis.stream_spine(), &[target]);
    assert_eq!(analysis.active_nodes(), &[scalar, target]);
    assert_eq!(
        analysis.native_external_reads(),
        &[
            NoteGridRead {
                node: scalar,
                source: NoteGridReadSource::RawNotes
            },
            NoteGridRead {
                node: target,
                source: NoteGridReadSource::SeededNotes
            }
        ]
    );
    assert!(
        analysis
            .external_reads()
            .iter()
            .any(|read| read.node == graph.nodes[8].id
                && read.source == NoteGridReadSource::RawNotes)
    );
    assert!(!analysis.active_nodes().contains(&graph.nodes[8].id));
    assert!(!controlled(&document, placement).unwrap().notes().is_empty());
}

#[test]
fn native_dependency_tempo_selection_ignores_inactive_physical_arp_and_requires_active_clock() {
    use perty_project::{
        note_generation::GeneratorWindow, note_grid::*,
        note_transforms::ScriptedNoteTransformError, occurrence::*,
    };
    let (document, assets, placement) = transform_fixture(vec![script_config("out.vel = 1")]);
    let mut candidate = document.candidate();
    candidate.note_graphs[0].nodes[2].config = arp_config("up", json!({"milli_hertz":u32::MAX}));
    let document = candidate.validate(&assets).unwrap();
    let graph = &document.data().note_graphs[0];
    let tempo = NoteGridRead {
        node: graph.nodes[2].id,
        source: NoteGridReadSource::Tempo,
    };
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert!(analysis.external_reads().contains(&tempo));
    assert!(!analysis.native_external_reads().contains(&tempo));
    let prepare = |document: &ProjectDocument| {
        document.prepare_scripted_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(40)).unwrap(),
            transform_limits(),
            NoteClockSegmentCount::new(0),
        )
    };
    assert!(prepare(&document).is_ok());
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = &mut candidate.note_graphs[0];
    graph.edges.push(NoteGridEdge {
        id: mint(&mut batch),
        from: graph.nodes[0].id,
        to: graph.nodes[2].id,
        signal: NoteSignal::Notes,
        input: NoteInput::Notes,
    });
    graph.output = NoteGridOutput::Node(graph.nodes[2].id);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let active = candidate.validate(&assets).unwrap();
    let analysis = active
        .analyze_note_graph(active.data().note_graphs[0].id, note_grid_limits())
        .unwrap();
    assert!(analysis.native_external_reads().contains(&tempo));
    assert!(matches!(
        prepare(&active),
        Err(ScriptedNoteTransformError::Clock(
            PlacementNoteClockError::Clock(NoteClockError::Capacity { .. })
        ))
    ));
}

#[test]
fn native_generator_raw_control_context_is_retained_without_seeded_expansion() {
    use perty_project::note_grid::*;
    let (document, assets, placement) = controlled_fixture(
        vec![euclidean(1, 1, 0, 10), pass_all_gate()],
        NoteGridConfig::Envelope {
            attack: TickSpan::new(0),
            decay: TickSpan::new(100),
            peak: UnitValue::MAX,
            trigger: EnvelopeTrigger::SourceOnset,
        },
        NoteSignal::Value,
    );
    let mut candidate = document.candidate();
    let mut ornament = source_ornament();
    ornament.count = OrnamentHitCount::new(u32::MAX);
    candidate.patterns[0].notes[0].ornament = Some(ornament);
    let document = candidate.validate(&assets).unwrap();
    let graph = &document.data().note_graphs[0];
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert_eq!(analysis.seeded_input(), NoteGridSeedInput::Unused);
    assert_eq!(
        analysis.native_external_reads(),
        &[NoteGridRead {
            node: graph.nodes[11].id,
            source: NoteGridReadSource::RawNotes
        }]
    );
    let result = arpeggiate(&document, placement, 0, 30).unwrap();
    assert_eq!(result.sources().raw().len(), 2);
    assert!(result.sources().ornamented().is_empty());
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.onset().get())
            .collect::<Vec<_>>(),
        [10, 20]
    );
    assert_eq!(result.probability_rejections().get(), 1);
}

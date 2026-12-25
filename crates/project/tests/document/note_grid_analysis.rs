//! Note Grid dependencies, ambiguity and diagnostics.
use super::*;

#[test]
fn note_nodes_cannot_enter_dsp_automation_or_source_placement_bindings() {
    let (candidate, assets) = note_grid_fixture();
    let node = candidate.note_graphs[0].nodes[0].id;
    let mut invalid = candidate.clone();
    invalid.automation[0].target.owner = TargetOwner::Node(node);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::NodeRole { .. })
    ));
    let mut invalid = candidate.clone();
    let Track::Automation(track) = &mut invalid.tracks[2] else {
        panic!()
    };
    track.target = Some(TargetOwner::Node(node));
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::NodeRole { .. })
    ));
    let (mut placement, assets) = timeline_fixture();
    // Add the valid note graph with fresh globally allocated IDs by using the
    // same candidate authority, rather than copying colliding fixture ordinals.
    let authority = AllocationAuthority::open(placement.allocation.clone());
    let mut batch = authority.begin();
    let mut graph = candidate.note_graphs[0].clone();
    graph.id = mint(&mut batch);
    graph.nodes.truncate(1);
    graph.nodes[0].id = mint(&mut batch);
    graph.edges.clear();
    graph.output = perty_project::note_grid::NoteGridOutput::Node(graph.nodes[0].id);
    let perty_project::timeline::Placement::Pattern(p) = &mut placement.placements[0] else {
        panic!()
    };
    p.node_bindings[0].node = Some(graph.nodes[0].id);
    placement.note_graphs.push(graph);
    placement.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert!(matches!(
        placement.validate(&assets),
        Err(DocumentError::NodeRole { .. })
    ));
}

#[test]
fn note_grid_editor_layouts_enforce_graph_owner_in_both_directions() {
    let (candidate, assets) = note_grid_fixture();
    let mut invalid = candidate.clone();
    invalid.editor.layouts[1].nodes[0].node = invalid.instruments[0].patch.graph.nodes[0].id;
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
    let mut invalid = candidate;
    invalid.editor.layouts[0].nodes[0].node = invalid.note_graphs[0].nodes[0].id;
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
}

#[test]
fn note_grid_source_dependencies_distinguish_seeded_events_and_raw_views() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    let pattern = &document.data().patterns[0];
    let bound = document
        .analyze_pattern_note_graph(pattern.id, note_grid_limits())
        .unwrap();
    assert_eq!(bound.pattern(), pattern.id);
    assert_eq!(
        bound.graph().unwrap().seeded_input(),
        NoteGridSeedInput::Required
    );
    assert!(
        bound
            .graph()
            .unwrap()
            .external_reads()
            .contains(&NoteGridRead {
                node: document.data().note_graphs[0].nodes[0].id,
                source: NoteGridReadSource::SeededNotes
            })
    );
    assert_eq!(bound.seeded_sources().len(), pattern.notes.len());
    assert!(
        bound
            .seeded_sources()
            .iter()
            .any(|source| source.note_graph == pattern.note_graph)
    );
    assert!(
        pattern
            .notes
            .iter()
            .all(|note| note.start.as_u64() >= pattern.length.as_u64())
    );
    // A generator head ignores the seeded stream, while retaining all authored
    // per-note links in the project. Analysis never evaluates their programs.
    let mut generated = document.candidate();
    generated.note_graphs[0].output = NoteGridOutput::Node(generated.note_graphs[0].nodes[4].id);
    let generated = generated.validate(&assets).unwrap();
    let bound = generated
        .analyze_pattern_note_graph(pattern.id, note_grid_limits())
        .unwrap();
    assert_eq!(
        bound.graph().unwrap().seeded_input(),
        NoteGridSeedInput::Unused
    );
    assert!(bound.seeded_sources().is_empty());
    assert_eq!(generated.data().patterns[0].notes, pattern.notes);
}

#[test]
fn tempo_reads_follow_arp_rate_and_intrinsic_aliases_preserve_saved_values() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    let graph = &document.data().note_graphs[0];
    let tempo_read = NoteGridRead {
        node: graph.nodes[2].id,
        source: NoteGridReadSource::Tempo,
    };
    assert!(
        !document
            .analyze_note_graph(graph.id, note_grid_limits())
            .unwrap()
            .external_reads()
            .contains(&tempo_read)
    );
    let mut changed = document.candidate();
    let NoteGridConfig::Arpeggiator(arp) = &mut changed.note_graphs[0].nodes[2].config else {
        panic!()
    };
    arp.rate = ArpRate::MilliHertz(ArpMilliHertz::new(0));
    let changed = changed.validate(&assets).unwrap();
    assert!(
        changed
            .analyze_note_graph(graph.id, note_grid_limits())
            .unwrap()
            .external_reads()
            .contains(&tempo_read)
    );
    for text in [r#"{"ticks":0}"#, r#"{"milli_hertz":0}"#] {
        let rate: ArpRate = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&rate).unwrap(), text);
    }
    let pulses = EuclideanPulseCount::new(20);
    assert_eq!(
        pulses
            .effective_for_steps(EuclideanStepCount::new(16))
            .get(),
        16
    );
    assert_eq!(pulses.get(), 20);
    assert_eq!(
        pulses.effective_for_steps(EuclideanStepCount::new(0)).get(),
        0
    );
}

#[test]
fn all_note_graph_port_ambiguities_have_explicit_analysis_refusals() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    for case in 0..5 {
        let mut invalid = document.candidate();
        let graph = &mut invalid.note_graphs[0];
        let expected = match case {
            0 => {
                graph.edges[0].from = graph.nodes[1].id;
                NoteGridAnalysisError::StreamFanOut(graph.nodes[1].id)
            }
            1 => {
                graph.edges[0].from = graph.nodes[4].id;
                graph.edges[0].to = graph.nodes[2].id;
                NoteGridAnalysisError::InputWriter(graph.nodes[2].id)
            }
            2 => {
                graph.edges[0].input = NoteInput::Control(port("in1"));
                NoteGridAnalysisError::Port(graph.edges[0].to)
            }
            3 => {
                graph.output = NoteGridOutput::Node(graph.nodes[6].id);
                NoteGridAnalysisError::Port(graph.nodes[6].id)
            }
            _ => {
                graph.output = NoteGridOutput::Node(graph.nodes[1].id);
                NoteGridAnalysisError::OutputConsumed(graph.nodes[1].id)
            }
        };
        let id = graph.id;
        let invalid = invalid.validate(&assets).unwrap();
        assert_eq!(
            invalid.analyze_note_graph(id, note_grid_limits()),
            Err(expected),
            "case {case}"
        );
    }
}

#[test]
fn note_grid_range_and_span_diagnostics_identify_node_and_rejected_value() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let mut invalid = candidate.clone();
    let graph = &mut invalid.note_graphs[0];
    let node = graph.nodes[11].id;
    let NoteGridConfig::Ratchet {
        step_length, count, ..
    } = &mut graph.nodes[11].config
    else {
        panic!()
    };
    *step_length = TickSpan::new(u64::MAX);
    *count = RatchetCount::new(3);
    let Err(DocumentError::NoteGrid(NoteGridDataError::Node {
        node: failed,
        cause,
    })) = invalid.validate(&assets)
    else {
        panic!()
    };
    assert_eq!(failed, node);
    assert_eq!(*cause, NoteGridDataError::Span);
    let encoded = serde_json::to_string(&candidate).unwrap();
    let invalid = encoded.replace(r#""delay":7680"#, r#""delay":4294967296"#);
    // Match the exact original JSON field, without any f64 intermediate.
    assert_ne!(invalid, encoded);
    let error = serde_json::from_str::<ProjectCandidate>(&invalid)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(&candidate.note_graphs[0].nodes[10].id.to_string()),
        "{error}"
    );
    assert!(error.contains("4294967296"), "{error}");
    assert!(error.contains("u32"), "{error}");
}

#[test]
fn project_note_node_decode_preserves_the_original_out_of_range_decimal() {
    let (candidate, _) = note_grid_fixture();
    let encoded = serde_json::to_string(&candidate).unwrap();
    let invalid = encoded.replacen(
        r#""probability":0.5"#,
        r#""probability":1.000000000000000000001"#,
        1,
    );
    assert_ne!(invalid, encoded);
    let error = serde_json::from_str::<ProjectCandidate>(&invalid)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(&format!(
            "note node {}",
            candidate.note_graphs[0].nodes[5].id
        )),
        "{error}"
    );
}

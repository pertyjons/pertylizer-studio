//! Saved Note Grid storage and ownership.
use super::*;

pub(super) fn note_grid_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = fixture();
    add_note_grid_fixture(candidate, assets)
}
pub(super) fn add_note_grid_fixture(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    use perty_project::note_grid::*;
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let id = mint(&mut batch);
    let configurations = [
        r#"{"scale_quantize":{"root":0,"mask":4095}}"#,
        r#"{"chord":{"selection":"all","intervals":[0,4,7],"strum":0,"direction":"up","mode":"chromatic","root":0,"mask":2741,"inversion":0,"out_of_range":"clamp"}}"#,
        r#"{"arpeggiator":{"mode":"custom","rate":{"ticks":40},"octaves":2,"gate":0.75,"swing":0.2,"velocity":"ramp_up","latch":true,"legato":true,"continuous_phase":true,"custom":[0,7,12]}}"#,
        r#"{"humanize":{"velocity":0.1,"gate":0.2,"seed":"18446744073709551615"}}"#,
        r#"{"euclidean":{"steps":16,"pulses":4,"rotation":2,"step_length":240,"pitch":60,"velocity":0.7}}"#,
        r#"{"probability_gate":{"probability":0.5,"seed":"123"}}"#,
        r#"{"note_lfo":{"shape":"triangle","period":960,"phase":0.25,"depth":0.8}}"#,
        r#"{"step_lfo":{"steps":[1.0,0.2,0.5],"step_length":120}}"#,
        r#"{"envelope":{"attack":0,"decay":480,"peak":0.9,"trigger":"source_onset"}}"#,
        r#"{"script":{"source":"This is deliberately not compiled at document validation."}}"#,
        r#"{"delay":{"delay":7680,"repeats":16,"feedback":0.5}}"#,
        r#"{"ratchet":{"step_length":120,"count":32,"decay":0.5}}"#,
    ];
    let nodes: Vec<_> = configurations
        .iter()
        .map(|text| NoteGridNode {
            id: mint(&mut batch),
            description: "Authored explanation".into(),
            config: serde_json::from_str(text).unwrap(),
        })
        .collect();
    let mut edges = vec![];
    // Explicit chain plus three modulation sources; the unused Euclidean node
    // remains data, rather than being selected as a second stream by ID order.
    let chain = [0, 1, 2, 3, 5, 9, 10, 11];
    for pair in chain.windows(2) {
        edges.push(NoteGridEdge {
            id: mint(&mut batch),
            from: nodes[pair[0]].id,
            to: nodes[pair[1]].id,
            signal: NoteSignal::Notes,
            input: NoteInput::Notes,
        });
    }
    for (source, destination, signal, input) in [
        (6, 5, NoteSignal::Value, "threshold"),
        (7, 9, NoteSignal::Gate, "in1"),
        (8, 9, NoteSignal::Value, "in4"),
    ] {
        edges.push(NoteGridEdge {
            id: mint(&mut batch),
            from: nodes[source].id,
            to: nodes[destination].id,
            signal,
            input: NoteInput::Control(port(input)),
        });
    }
    let output = NoteGridOutput::Node(nodes[11].id);
    candidate.editor.layouts.push(GraphLayout {
        id: mint(&mut batch),
        scope: perty_project::editor::EditorLayoutScope::Graph { graph: id },
        nodes: vec![NodeLayout {
            node: nodes[0].id,
            position: position(42.0),
        }],
        groups: vec![],
        viewport: None,
    });
    candidate.note_graphs = vec![NoteGrid {
        id,
        name: "All retained configurations".into(),
        description: "No runtime objects".into(),
        color: Some(color()),
        nodes,
        edges,
        output,
    }];
    candidate.patterns[0].note_graph = Some(id);
    candidate.patterns[0].notes[0].note_graph = Some(id);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}

pub(super) fn note_grid_limits() -> perty_project::note_grid::NoteGridAnalysisLimits {
    perty_project::note_grid::NoteGridAnalysisLimits {
        nodes: 32.try_into().unwrap(),
        edges: 128.try_into().unwrap(),
    }
}

#[test]
fn saved_note_grid_round_trip_preserves_configs_refs_and_explicit_terminal() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let mut reordered = candidate.clone();
    reordered.note_graphs[0].nodes.reverse();
    reordered.note_graphs[0].edges.reverse();
    let document = candidate.validate(&assets).unwrap();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(document, reordered);
    let graph = &document.data().note_graphs[0];
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert_eq!(
        analysis,
        reordered
            .analyze_note_graph(graph.id, note_grid_limits())
            .unwrap()
    );
    assert_eq!(analysis.graph(), graph.id);
    assert_eq!(analysis.processing_order().len(), 12);
    assert_eq!(analysis.stream_spine().len(), 8);
    assert!(!analysis.stream_spine().contains(&graph.nodes[4].id));
    assert_eq!(analysis.stream_spine().last(), Some(&graph.nodes[11].id));
    let encoded = serde_json::to_string(&document).unwrap();
    let restored: ProjectCandidate = serde_json::from_str(&encoded).unwrap();
    assert_eq!(restored.validate(&assets).unwrap(), document);
    assert!(
        matches!(graph.nodes[11].config, NoteGridConfig::Ratchet { count, .. } if count.get() == 32)
    );
    // More than the renderer's old 16 subdivisions remains authored intent.
    // Topology analysis does not expand or admit it as a runtime source.
    let mut pass = document.candidate();
    pass.note_graphs[0].output = NoteGridOutput::Source;
    let pass = pass.validate(&assets).unwrap();
    assert!(
        pass.analyze_note_graph(graph.id, note_grid_limits())
            .unwrap()
            .stream_spine()
            .is_empty()
    );
    assert_eq!(pass.data().note_graphs[0].nodes.len(), 12);
}

#[test]
fn note_graph_role_and_owned_endpoint_references_are_not_satisfied_by_dsp_graphs() {
    let (candidate, assets) = note_grid_fixture();
    let mut invalid = candidate.clone();
    invalid.patterns[0].note_graph = Some(invalid.instruments[0].patch.graph.id);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
    let mut invalid = candidate.clone();
    invalid.patterns[0].notes[0].note_graph = Some(invalid.instruments[0].channel.inserts.id);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
    let mut invalid = candidate.clone();
    invalid.note_graphs[0].edges[0].from = invalid.instruments[0].patch.graph.nodes[0].id;
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::Reference {
            error: IdentityTableError::OwnerMismatch { .. },
            ..
        })
    ));
    let value = serde_json::to_value(candidate).unwrap();
    let mut paths = vec![];
    numeric_string_paths(&value, "", &mut paths);
    // Processor seeds are numeric strings but not entity references.
    paths.retain(|path| !path.ends_with("/seed"));
    for path in paths
        .into_iter()
        .filter(|path| path.starts_with("/note_graphs/") || path.ends_with("/note_graph"))
    {
        let mut invalid = value.clone();
        *invalid.pointer_mut(&path).unwrap() = json!(u64::MAX.to_string());
        let invalid: ProjectCandidate = serde_json::from_value(invalid).unwrap();
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::Reference {
                    error: IdentityTableError::Missing(_),
                    ..
                })
            ),
            "{path}"
        );
    }
}

#[test]
fn cyclic_and_ambiguous_note_grids_remain_editable_but_analysis_refuses() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut cyclic = document.candidate();
    let graph = &mut cyclic.note_graphs[0];
    let authority = AllocationAuthority::open(cyclic.allocation.clone());
    let mut batch = authority.begin();
    graph.edges.push(NoteGridEdge {
        id: mint(&mut batch),
        from: graph.nodes[11].id,
        to: graph.nodes[0].id,
        signal: NoteSignal::Notes,
        input: NoteInput::Notes,
    });
    cyclic.note_graphs[0].output = NoteGridOutput::Source;
    cyclic.allocation = batch.candidate_snapshot(&authority).unwrap();
    let cyclic = cyclic.validate(&assets).unwrap();
    assert_eq!(
        cyclic.analyze_note_graph(cyclic.data().note_graphs[0].id, note_grid_limits()),
        Err(NoteGridAnalysisError::Cycle)
    );
    let mut invalid_port = document.candidate();
    invalid_port.note_graphs[0].edges[0].from = invalid_port.note_graphs[0].nodes[6].id;
    let invalid_port = invalid_port.validate(&assets).unwrap();
    assert!(matches!(
        invalid_port.analyze_note_graph(invalid_port.data().note_graphs[0].id, note_grid_limits()),
        Err(NoteGridAnalysisError::Port(_))
    ));
    let mut two_writers = document.candidate();
    let graph = &mut two_writers.note_graphs[0];
    graph.edges[8].to = graph.nodes[5].id;
    graph.edges[8].input = NoteInput::Control(port("threshold"));
    let two_writers = two_writers.validate(&assets).unwrap();
    assert!(matches!(
        two_writers.analyze_note_graph(two_writers.data().note_graphs[0].id, note_grid_limits()),
        Err(NoteGridAnalysisError::InputWriter(_))
    ));
    let graph = &document.data().note_graphs[0];
    assert_eq!(
        document.analyze_note_graph(
            graph.id,
            NoteGridAnalysisLimits {
                nodes: 1.try_into().unwrap(),
                edges: 128.try_into().unwrap()
            }
        ),
        Err(NoteGridAnalysisError::Capacity)
    );
    assert_eq!(
        document.analyze_note_graph(
            document.data().instruments[0].patch.graph.id,
            note_grid_limits()
        ),
        Err(NoteGridAnalysisError::NotNoteGraph(
            document.data().instruments[0].patch.graph.id
        ))
    );
}

#[test]
fn implicit_final_stream_reads_participate_in_cycle_analysis() {
    use perty_project::note_grid::*;
    let (mut candidate, assets) = note_grid_fixture();
    let NoteGridConfig::Envelope { trigger, .. } = &mut candidate.note_graphs[0].nodes[8].config
    else {
        panic!()
    };
    *trigger = EnvelopeTrigger::StreamOnset;
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        document.analyze_note_graph(document.data().note_graphs[0].id, note_grid_limits()),
        Err(NoteGridAnalysisError::Cycle)
    );
    let (candidate, assets) = note_grid_fixture();
    let document = candidate.validate(&assets).unwrap();
    let graph = &document.data().note_graphs[0];
    let analysis = document
        .analyze_note_graph(graph.id, note_grid_limits())
        .unwrap();
    assert!(analysis.external_reads().contains(&NoteGridRead {
        node: graph.nodes[2].id,
        source: NoteGridReadSource::UpstreamPitchView
    }));
    assert!(analysis.external_reads().contains(&NoteGridRead {
        node: graph.nodes[8].id,
        source: NoteGridReadSource::RawNotes
    }));
}

#[test]
fn saved_note_grid_objects_are_closed_and_do_not_buffer_normalized_decimals() {
    use perty_project::note_grid::*;
    let (candidate, _) = note_grid_fixture();
    let complete = serde_json::to_value(&candidate).unwrap();
    let mut paths = vec![];
    object_paths(&complete["note_graphs"], "/note_graphs", &mut paths);
    for path in paths {
        for field in complete.pointer(&path).unwrap().as_object().unwrap().keys() {
            let mut missing = complete.clone();
            missing
                .pointer_mut(&path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<ProjectCandidate>(missing).is_err(),
                "missing {path}/{field}"
            );
        }
        let mut unknown = complete.clone();
        unknown
            .pointer_mut(&path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), json!(1));
        assert!(
            serde_json::from_value::<ProjectCandidate>(unknown).is_err(),
            "unknown {path}"
        );
    }
    for raw in [
        r#"{"probability_gate":{"probability":1.000000000000000000001,"seed":"1"}}"#,
        r#"{"humanize":{"velocity":-1e-999,"gate":0,"seed":"1"}}"#,
        r#"{"arpeggiator":{"mode":"up","rate":"quarter","octaves":1,"gate":1.000000000000000000001,"swing":0,"velocity":"as_played","latch":false,"legato":false,"continuous_phase":false,"custom":[]}}"#,
    ] {
        assert!(
            serde_json::from_str::<NoteGridConfig>(raw).is_err(),
            "{raw}"
        );
    }
    assert!(serde_json::from_str::<PitchClass>("12").is_err());
    assert!(serde_json::from_str::<ScaleMask>("4096").is_err());
    assert!(serde_json::from_str::<ArpOctaves>("0").is_err());
    assert!(serde_json::from_str::<DelayTicks>("7681").is_err());
    assert!(serde_json::from_str::<DelayRepeats>("17").is_err());
    for invalid in ["1", r#""01""#, r#""-1""#] {
        assert!(serde_json::from_str::<NoteRandomSeed>(invalid).is_err());
    }
    assert_eq!(
        serde_json::from_str::<NoteRandomSeed>(r#""18446744073709551615""#)
            .unwrap()
            .as_u64(),
        u64::MAX
    );
}

#[test]
fn note_grid_payload_spans_are_checked_and_capacity_limits_never_truncate_storage() {
    use perty_project::note_grid::*;
    let (candidate, assets) = note_grid_fixture();
    let mut overflow = candidate.clone();
    let NoteGridConfig::Envelope { attack, .. } = &mut overflow.note_graphs[0].nodes[8].config
    else {
        panic!()
    };
    *attack = TickSpan::new(u64::MAX);
    let node = overflow.note_graphs[0].nodes[8].id;
    let Err(DocumentError::NoteGrid(NoteGridDataError::Node {
        node: failed,
        cause,
    })) = overflow.validate(&assets)
    else {
        panic!()
    };
    assert_eq!(failed, node);
    assert_eq!(*cause, NoteGridDataError::Span);
    let mut wide = candidate;
    let NoteGridConfig::Chord { intervals, .. } = &mut wide.note_graphs[0].nodes[1].config else {
        panic!()
    };
    *intervals = vec![ChromaticInterval::new(0); 9];
    let NoteGridConfig::Arpeggiator(arp) = &mut wide.note_graphs[0].nodes[2].config else {
        panic!()
    };
    arp.custom = vec![ChromaticInterval::new(7); 17];
    let wide = wide.validate(&assets).unwrap();
    let NodeGridCounts { chord, arp } = node_grid_counts(&wide.data().note_graphs[0]);
    assert_eq!((chord, arp), (9, 17));
    let snapshot = serde_json::to_string(&wide).unwrap();
    let admitted = ProjectDocument::decode_json(
        &snapshot,
        &assets,
        perty_project::json::CanonicalJsonLimits {
            bytes: perty_project::json::CanonicalJsonBytes::new(snapshot.len()),
            depth: perty_project::json::CanonicalJsonDepth::MAX,
        },
    )
    .unwrap();
    assert_eq!(admitted, wide);
    let restored = serde_json::from_str::<ProjectCandidate>(&snapshot)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(restored, wide);
}

struct NodeGridCounts {
    chord: usize,
    arp: usize,
}
fn node_grid_counts(graph: &perty_project::note_grid::NoteGrid) -> NodeGridCounts {
    use perty_project::note_grid::NoteGridConfig;
    let NoteGridConfig::Chord { intervals, .. } = &graph.nodes[1].config else {
        panic!()
    };
    let NoteGridConfig::Arpeggiator(arp) = &graph.nodes[2].config else {
        panic!()
    };
    NodeGridCounts {
        chord: intervals.len(),
        arp: arp.custom.len(),
    }
}

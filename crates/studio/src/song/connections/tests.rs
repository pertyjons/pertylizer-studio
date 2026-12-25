use super::*;
use perty_project::authoring::operations::HistoryDirection;

fn song() -> Result<Song, Error> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects/Oxygene Dreams (80s Techno).ptz.zip");
    Song::open_native(&path)
}

fn hybrid(song: &Song) -> Result<GraphDefinition, Error> {
    let snapshot = song.core.snapshot();
    let instrument = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.name == "Hybrid Resonator")
        .ok_or("Missing instrument")?;
    Ok(instrument.patch.graph.clone())
}

fn cable(
    graph: &GraphDefinition,
    source: u64,
    target: u64,
    port: &str,
) -> Result<GraphConnection, Error> {
    Ok(GraphConnection {
        graph: graph.id,
        from: GraphEndpoint {
            node: source.try_into()?,
            port: "out".to_owned().try_into()?,
        },
        to: GraphEndpoint {
            node: target.try_into()?,
            port: port.to_owned().try_into()?,
        },
    })
}

#[test]
fn mixer_reconnections_are_offered_by_endpoint_and_survive_history() -> Result<(), Error> {
    for number in [580, 581] {
        let mut song = song()?;
        let original = hybrid(&song)?;
        let edge = original
            .edges
            .iter()
            .find(|e| e.id.as_u64() == number)
            .ok_or("edge")?;
        let proposed = GraphConnection {
            graph: original.id,
            from: edge.from.clone(),
            to: edge.to.clone(),
        };
        song.apply(ProjectOperation::Graph(GraphEdit::Disconnect {
            graph: original.id,
            edge: edge.id,
        }))?;
        let disconnected = hybrid(&song)?;
        let choices = Connections::new(&disconnected)?.choices()?;
        assert!(choices.contains(&proposed));
        for choice in &choices {
            check_cable(&disconnected, choice)?;
        }
        assert_eq!(song.cable_hint(&proposed), Ok("Release to connect"));
        song.connect(proposed)?;
        let connected = hybrid(&song)?;
        assert!(
            connected
                .edges
                .iter()
                .any(|e| e.from == edge.from && e.to == edge.to && e.id != edge.id)
        );
        for (direction, expected) in [
            (HistoryDirection::Undo, disconnected),
            (HistoryDirection::Redo, connected),
        ] {
            song.core
                .change_history(song.core.snapshot().revision().expected(), direction)?;
            assert_eq!(hybrid(&song)?, expected);
        }
    }
    Ok(())
}

#[test]
fn incompatible_cables_never_write_a_route_or_mutate_the_graph() -> Result<(), Error> {
    let mut song = song()?;
    let graph = hybrid(&song)?;
    let choices = Connections::new(&graph)?.choices()?;
    let before = song.core.snapshot();
    for proposal in [
        cable(&graph, 553, 563, "in3")?,
        cable(&graph, 560, 562, "in4")?,
        cable(&graph, 560, 561, "pan_cv")?,
        cable(&graph, 564, 557, "cutoff_cv")?,
        cable(&graph, 563, 557, "cutoff_cv")?,
    ] {
        assert!(!choices.contains(&proposal));
        assert!(song.cable_hint(&proposal).is_err());
        assert!(song.connect(proposal).is_err());
        assert_eq!(before.revision(), song.core.snapshot().revision());
        assert_eq!(hybrid(&song)?, graph);
    }
    let level = cable(&graph, 560, 555, "level_cv")?;
    assert!(choices.contains(&level));
    song.connect(level.clone())?;
    let updated = hybrid(&song)?;
    assert_eq!(updated.nodes, graph.nodes);
    assert!(
        updated
            .edges
            .iter()
            .any(|e| e.from == level.from && e.to == level.to)
    );
    Ok(())
}

#[test]
fn feedback_does_not_preserve_a_control_mixer() -> Result<(), Error> {
    let graph = hybrid(&song()?)?;
    let feedback = cable(&graph, 563, 563, "in3")?;
    let native = VoiceCables::new(&graph);
    assert!(native.drives_control(feedback.from.node));
    assert!(!native.compatible(&feedback.from, &feedback.to));
    Ok(())
}

#[test]
fn first_mixer_input_must_keep_downstream_cables_valid() -> Result<(), Error> {
    let mut graph = hybrid(&song()?)?;
    graph.edges.retain(|e| e.to.node.as_u64() != 562);
    let control = cable(&graph, 560, 562, "in1")?;
    assert!(check_cable(&graph, &control).is_err());
    graph.edges.retain(|e| e.from.node.as_u64() != 562);
    check_cable(&graph, &control)?;
    Ok(())
}

#[test]
fn reconnect_saved_voice_cables() -> Result<(), Error> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/examples/native-projects");
    for file in std::fs::read_dir(dir)? {
        let path = file?.path();
        if path.extension().and_then(|v| v.to_str()) != Some("zip") {
            continue;
        }
        let song = Song::open_native(&path)?;
        let snapshot = song.core.snapshot();
        for instrument in &snapshot.document().data().instruments {
            let graph = &instrument.patch.graph;
            for edge in &graph.edges {
                let mut candidate = graph.clone();
                candidate.edges.retain(|e| e.id != edge.id);
                let proposal = GraphConnection {
                    graph: graph.id,
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                };
                let result = check_cable(&candidate, &proposal);
                let script = graph.nodes.iter().any(|node| {
                    (node.id == edge.from.node || node.id == edge.to.node)
                        && matches!(
                            node.definition,
                            perty_project::graph::NodeDefinition::Script(_)
                        )
                });
                if script {
                    assert_eq!(song.cable_hint(&proposal), Err(SCRIPT_PORTS_UNVERIFIED));
                    assert_eq!(result, Err(SCRIPT_PORTS_UNVERIFIED));
                } else if let Err(reason) = result {
                    let occupied = candidate.edges.iter().any(|e| e.to == edge.to);
                    assert!(
                        occupied && reason.contains("Audio input already connected"),
                        "{} {proposal:?} {reason}",
                        instrument.name
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn oscillator_dual_inputs_accept_both_domains_in_either_order() -> Result<(), Error> {
    for port in ["fm", "pm", "pwm", "cross_mod"] {
        for sources in [[560, 555], [555, 560]] {
            let mut song = song()?;
            for source in sources {
                let graph = hybrid(&song)?;
                let proposal = cable(&graph, source, 553, port)?;
                assert!(Connections::new(&graph)?.choices()?.contains(&proposal));
                song.connect(proposal)?;
            }
            let graph = hybrid(&song)?;
            assert!(check_cable(&graph, &cable(&graph, 556, 553, port)?).is_err());
        }
    }
    Ok(())
}

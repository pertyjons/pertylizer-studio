use super::*;
use perty_project::{authoring::operations::HistoryDirection, graph::NodeDefinition};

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
fn a_control_mixer_can_hear_itself() -> Result<(), Error> {
    let mut graph = hybrid(&song()?)?;
    let feedback = cable(&graph, 563, 563, "in3")?;
    check_cable(&graph, &feedback)?;
    let first = graph.edges.first().ok_or("cable")?.clone();
    graph.edges.push(perty_project::graph::GraphEdge {
        id: 999_999_u64.try_into()?,
        from: feedback.from,
        to: feedback.to,
    });
    // The mixer still carries control, so the other cables stay possible.
    graph.edges.retain(|edge| edge.id != first.id);
    let again = GraphConnection {
        graph: graph.id,
        from: first.from,
        to: first.to,
    };
    check_cable(&graph, &again)?;
    Ok(())
}

/// A new Script has every socket of its kind, and each of them takes a cable.
#[test]
fn the_sockets_of_a_script_take_cables() -> Result<(), Error> {
    let definition = |domain: &str| -> Result<NodeDefinition, Error> {
        Ok(serde_json::from_value(serde_json::json!({"script": {
            "version": 2, "domain": domain, "source": "out = 0", "state": "999990",
            "parameter_state": {"history": {"next": "0", "entries": []}, "values": []},
            "bindings": {"rows": []},
        }}))?)
    };
    // 553 is an oscillator, 560 an envelope and 557 a filter.
    for (domain, accepted, refused) in [
        (
            "control",
            vec![
                (560, "out", 999, "in1"),
                (560, "out", 999, "in4"),
                (999, "out", 557, "cutoff_cv"),
                (999, "out1", 557, "cutoff_cv"),
                (999, "out4", 557, "cutoff_cv"),
                (999, "out2", 999, "in2"),
            ],
            vec![(553, "out", 999, "in1"), (999, "out", 557, "in")],
        ),
        (
            "audio_mono",
            vec![(553, "out", 999, "in"), (999, "out", 557, "in")],
            vec![(560, "out", 999, "in"), (553, "out", 999, "in_l")],
        ),
        (
            "audio_stereo",
            vec![
                (553, "out", 999, "in"),
                (553, "out", 999, "in_l"),
                (999, "out", 999, "in"),
                (999, "out_r", 999, "in_r"),
                (999, "out_l", 557, "in"),
            ],
            // Nothing loses a channel by accident.
            vec![(999, "out", 557, "in"), (999, "out", 999, "in_r")],
        ),
    ] {
        let mut graph = hybrid(&song()?)?;
        graph.nodes.push(perty_project::graph::GraphNode {
            id: 999_u64.try_into()?,
            definition: definition(domain)?,
            description: String::new(),
        });
        let check = |(from, output, to, input): (u64, &str, u64, &str)| {
            let mut proposal = cable(&graph, from, to, input)?;
            proposal.from.port = output.to_owned().try_into()?;
            Ok::<_, Error>(check_cable(&graph, &proposal))
        };
        for cable in accepted {
            assert_eq!(check(cable)?, Ok(()), "{domain} {cable:?}");
        }
        for cable in refused {
            assert!(check(cable)?.is_err(), "{domain} {cable:?}");
        }
    }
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
        let snapshot = Song::open_native(&path)?.core.snapshot();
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
                assert_eq!(
                    check_cable(&candidate, &proposal),
                    Ok(()),
                    "{} {proposal:?}",
                    instrument.name
                );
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
            check_cable(&graph, &cable(&graph, 556, 553, port)?)?;
        }
    }
    Ok(())
}

use super::*;

fn edge(id: u64, from: (u64, &str), to: (u64, &str)) -> Result<GraphEdge, Error> {
    Ok(serde_json::from_value(serde_json::json!({
        "id": id.to_string(),
        "from": {"node": from.0.to_string(), "port": from.1},
        "to": {"node": to.0.to_string(), "port": to.1},
    }))?)
}

/// An undeclared output feeding an undeclared input and a control input
/// carries control on both cables, in either edge order.
#[test]
fn retained_socket_signals_do_not_depend_on_edge_order() -> Result<(), Error> {
    let node = |id: u64| -> Result<NodeId, Error> {
        Ok(serde_json::from_value(serde_json::json!(id.to_string()))?)
    };
    let mut sockets = BTreeMap::new();
    sockets.insert(
        node(1)?,
        module::ModuleType::lookup("filter".into()).sockets()?,
    );
    sockets.insert(
        node(2)?,
        module::ModuleType::lookup("amplifier".into()).sockets()?,
    );
    let unknown = edge(10, (1, "mystery"), (2, "unknown"))?;
    let control = edge(11, (1, "mystery"), (2, "cv"))?;
    let forward = signals(&sockets, &[&unknown, &control]);
    let backward = signals(&sockets, &[&control, &unknown]);
    assert_eq!(forward, [Signal::Control, Signal::Control]);
    assert_eq!(backward, forward);
    // Conflicting neighbours fall back to audio.
    let audio = edge(12, (1, "mystery"), (2, "in"))?;
    assert_eq!(
        signals(&sockets, &[&unknown, &control, &audio])[0],
        Signal::Audio
    );
    Ok(())
}

#[test]
fn hybrid_resonator_mixer_sockets_and_cables_follow_the_graph() -> Result<(), Error> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects/Oxygene Dreams (80s Techno).ptz.zip");
    let song = Song::open_native(&path)?;
    let snapshot = song.core.snapshot();
    let instrument = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.name == "Hybrid Resonator")
        .ok_or("Missing Hybrid Resonator")?;
    let mut voice = instrument.patch.graph.clone();
    for _ in 0..2 {
        let names = PatchNames::for_patch(&voice, [])?;
        let mut sockets = BTreeMap::new();
        for node in &voice.nodes {
            sockets.insert(
                node.id,
                names.kind(node.id).ok_or("Missing module")?.sockets()?,
            );
        }
        for (id, expected, label) in [
            (580, Signal::Audio, "Audio output"),
            (581, Signal::Control, "Control output"),
        ] {
            let cable = voice
                .edges
                .iter()
                .find(|e| e.id.as_u64() == id)
                .ok_or("Missing cable")?;
            assert_eq!(signals(&sockets, &[cable]), [expected]);
            let kind = names.kind(cable.from.node).ok_or("Missing mixer")?;
            assert!(
                kind.ports
                    .iter()
                    .all(|p| p.signal == expected && p.domain == expected.id())
            );
            let ports = &sockets[&cable.from.node];
            assert_eq!(ports.len(), 9);
            assert!(ports.iter().all(|s| s.port.signal == expected));
            let out = ports
                .iter()
                .find(|s| s.name == "out")
                .ok_or("Missing outlet")?;
            assert!(out.shown(1).help.contains(label));
            let mixer = voice
                .nodes
                .iter()
                .find(|n| n.id == cable.from.node)
                .ok_or("Missing source")?;
            assert_eq!(
                probes::can_branch(out.port, &mixer.definition, &voice, &cable.from),
                expected == Signal::Audio
            );
        }
        voice.edges.reverse();
        voice.nodes.reverse();
    }
    // A disconnected mixer and one with conflicting inputs both retain
    // the catalog presentation. Neither can prove a control signal.
    let mixer = NodeId::try_from(563)?;
    let incoming = voice.edges.clone();
    voice.edges.retain(|e| e.to.node != mixer);
    let fallback = |voice: &perty_project::graph::GraphDefinition| -> Result<(), Error> {
        let names = PatchNames::for_patch(voice, [])?;
        let kind = names.kind(mixer).ok_or("Missing mixer")?;
        assert!(
            kind.sockets()?
                .iter()
                .all(|s| s.port.signal == Signal::Audio)
        );
        Ok(())
    };
    fallback(&voice)?;
    voice.edges = incoming;
    voice.edges.push(edge(999, (562, "out"), (563, "in3"))?);
    fallback(&voice)?;
    Ok(())
}

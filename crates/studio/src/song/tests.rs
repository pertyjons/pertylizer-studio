use super::*;
use perty_project::graph::NodeDefinition;

/// Dropped controls are swept as the list grows, and live ones stay.
#[test]
fn followers_stay_proportional_to_live_controls() -> Result<(), Error> {
    let node: NodeId = serde_json::from_value(serde_json::json!("1"))?;
    let kept: FieldSync = Rc::new(|_| Ok(()));
    let mut followers = Followers::default();
    let follower = |sync: &FieldSync| Follower {
        node,
        path: "/rate".into(),
        sync: Rc::downgrade(sync),
    };
    followers.push(follower(&kept));
    for _ in 0..10_000 {
        let dropped: FieldSync = Rc::new(|_| Ok(()));
        followers.push(follower(&dropped));
    }
    assert!(followers.list.len() <= 129, "{}", followers.list.len());
    assert!(followers.list.iter().any(|f| f.sync.strong_count() > 0));
    Ok(())
}
#[test]
fn connection_preflight_preserves_revision_and_edges_on_failure() -> Result<(), Error> {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../project/tests/fixtures/studio_connection.json"
    ))?;
    for case in fixture["cases"].as_array().ok_or("missing cases")? {
        let mut project = fixture["project"].clone();
        let nodes = project["instruments"][0]["patch"]["graph"]["nodes"]
            .as_array_mut()
            .ok_or("nodes")?;
        let source = nodes
            .iter_mut()
            .find(|n| n["id"] == case["from"]["node"])
            .ok_or("source")?;
        if let Some(definition) = case.get("source_definition") {
            source["definition"] = definition.clone();
        }
        let mut song = Song::connection_lab()?;
        song.core =
            crate::document::open_core(serde_json::from_value(project)?, Default::default())?;
        let initial = song.core.snapshot();
        let cable = GraphConnection {
            graph: serde_json::from_value(case["graph"].clone())?,
            from: serde_json::from_value(case["from"].clone())?,
            to: serde_json::from_value(case["to"].clone())?,
        };
        if case["outcome"] == "rendered" {
            song.connect(cable)?;
        } else {
            let error = song.connect(cable).unwrap_err().to_string();
            assert!(
                match case["outcome"].as_str() {
                    Some("unsupported") => error.contains("Unsupported"),
                    Some("unverified") => error.contains("Unverified"),
                    _ => false,
                },
                "{error}"
            );
            assert_eq!(initial.revision(), song.core.snapshot().revision());
            assert_eq!(
                initial.document().data(),
                song.core.snapshot().document().data()
            );
        }
    }
    Ok(())
}
#[test]
fn an_existing_return_path_prevents_an_audio_cycle() -> Result<(), Error> {
    let song = Song::connection_lab()?;
    let snapshot = song.core.snapshot();
    let mut graph = snapshot.document().data().instruments[0]
        .patch
        .graph
        .clone();
    let proposal = song.case.as_ref().ok_or("reference cable")?.cable.clone();
    // Preserve an imported edge with an unfamiliar port on the return path.
    // It still participates in reachability when adding a new cable.
    let edge = graph.edges.first_mut().ok_or("fixture edge")?;
    edge.from = proposal.to.clone();
    edge.to = proposal.from.clone();
    assert_eq!(
        check_cable(&graph, &proposal),
        Err("This cable would create a cycle")
    );
    Ok(())
}
#[test]
fn history_rolls_over_and_editing_after_undo_discards_redo() -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    let (_, node, _) = song
        .parameter_nodes()?
        .into_iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    for i in 0..36 {
        let revision = song.core.snapshot().revision();
        song.write_field_json(
            revision.expected(),
            node,
            "/attack",
            if i % 2 == 0 { "1.25" } else { "2.25" },
        )?;
    }
    assert_eq!(song.core.history_len()?, 32);
    let revision = song.core.snapshot().revision();
    restore(&mut song, revision)?;
    assert!(!song.can_redo()?);
    assert_eq!(song.read_field(node, "/attack")?["native_value"], 1.25);
    let revision = song.core.snapshot().revision();
    song.write_field_json(revision.expected(), node, "/attack", "3.25")?;
    assert_eq!(
        song.core.history_position()?.get(),
        song.core.history_len()?
    );
    assert_eq!(song.read_field(node, "/attack")?["native_value"], 3.25);
    Ok(())
}

#[test]
fn native_edits_reload_exactly_and_stale_or_invalid_writes_do_not_publish() -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    let (_, node, _) = song
        .parameter_nodes()?
        .into_iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    let first = song.core.snapshot().revision().expected();
    let sibling = song.read_field(node, "/release")?;
    song.write_field_json(first, node, "/attack", "12.5")?;
    assert_eq!(song.read_field(node, "/attack")?["native_value"], 12.5);
    assert_eq!(song.read_field(node, "/release")?, sibling);
    let revision = song.core.snapshot().revision().expected();
    assert!(song.write_field_json(first, node, "/attack", "3").is_err());
    for (key, value) in [("/attack", "-1"), ("/unknown", "0"), ("/attack", "null")] {
        assert!(song.write_field_json(revision, node, key, value).is_err());
        assert_eq!(song.core.snapshot().revision().expected(), revision);
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("envelope.ptz.zip");
    assert!(matches!(song.save_native(&path)?, SaveOutcome::Durable));
    let mut reopened = Song::open_native(&path)?;
    assert_eq!(
        song.core.snapshot().document(),
        reopened.core.snapshot().document()
    );
    assert!(
        reopened
            .write_field_json(revision, node, "/attack", "0.125")
            .is_err()
    );
    reopened.write_field_json(
        reopened.core.snapshot().revision().expected(),
        node,
        "/attack",
        "0.125",
    )?;
    assert!(matches!(reopened.save_native(&path)?, SaveOutcome::Durable));
    assert_eq!(
        Song::open_native(&path)?.read_field(node, "/attack")?["native_value"],
        0.125
    );
    assert!(
        song.save_native(&path).is_err(),
        "earlier publisher overwrote new content"
    );
    // The save dialog has asked before it names an existing file.
    let existing = dir.path().join("existing.ptz.zip");
    std::fs::write(&existing, b"existing file")?;
    assert!(matches!(
        reopened.save_native(&existing)?,
        SaveOutcome::Durable
    ));
    Song::open_native(&existing)?;
    Ok(())
}

#[test]
fn studio_history_reaches_the_manual_marker_and_invalidates_pending_close() -> Result<(), Error> {
    use perty_project::authoring::operations::HistoryDirection;
    let mut song = Song::connection_lab()?;
    let source = song.core.snapshot();
    let node = source.document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Envelope(_)))
        .ok_or("Envelope")?
        .id;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("history.ptz.zip");
    assert!(matches!(song.save_native(&path)?, SaveOutcome::Durable));
    let close = song.core.close_intent()?;
    song.write_field_json(source.revision().expected(), node, "/attack", "12.5")?;
    assert!(song.has_unsaved_changes()?);
    assert!(close.finish().is_err());
    let edited = song.core.snapshot();
    song.core
        .change_history(edited.revision().expected(), HistoryDirection::Undo)?;
    assert!(!song.has_unsaved_changes()?);
    assert_eq!(song.core.snapshot().document(), source.document());
    song.core.change_history(
        song.core.snapshot().revision().expected(),
        HistoryDirection::Redo,
    )?;
    assert!(song.has_unsaved_changes()?);
    assert_eq!(song.core.snapshot().document(), edited.document());
    Ok(())
}

#[test]
fn hosted_script_updates_its_declared_field_without_losing_siblings() -> Result<(), Error> {
    use perty_project::{
        authoring::save::prepare_fresh_project_root, identity::ProjectNamespace, mod_grid::*,
        mod_matrix::*, script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState, scripts::*, values::ParameterKey,
    };
    let mut root = prepare_fresh_project_root(ProjectNamespace::from_bytes(*b"Studio Test Grid"))?;
    let graph = root.allocation.allocate()?;
    let parent = root.allocation.allocate()?;
    let child = root.allocation.allocate()?;
    let state = root.allocation.allocate()?;
    let keys = ["depth", "frequency"]
        .map(|s| ParameterKey::try_from(s.to_owned()))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    let parameters = ScriptParameterState::empty().reserve(keys)?;
    let script = ScriptDefinition::new(
        ScriptDomain::Control,
        "param depth = 0.5 [0, 1]\nparam frequency = 7 [0, 20]\nout = depth * frequency"
            .to_owned()
            .into(),
        state,
        parameters,
        ScriptBindingTable::empty(),
    );
    let mut hosted = Some(ControlScriptNode::new(child, String::new(), script)?);
    let mut slots = Vec::new();
    for n in (0..16).rev() {
        slots.push(ModMatrixSlot {
            position: n.try_into()?,
            amount: 0.0.try_into()?,
            enabled: false,
            source: None,
            destination: None,
            script: if n == 14 { hosted.take() } else { None },
        });
    }
    let matrix =
        ModMatrixDefinition::new(perty_core::modulation::ModMatrixGridSize::Grid1x1, slots)?;
    root.candidate.mod_grids.push(
        ModGridCandidate {
            version: ModGridVersion,
            id: graph,
            name: "Hosted control".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: vec![],
            edges: vec![],
            nodes: vec![ModGridNode {
                id: parent,
                description: String::new(),
                config: ModGridConfig::Module {
                    definition: Box::new(NodeDefinition::ModMatrix(Box::new(matrix))),
                    seed: None,
                },
            }],
        }
        .try_into()?,
    );
    root.candidate.allocation = root.allocation.candidate_snapshot(&root.authority)?;
    let mut song = Song {
        bindings: Default::default(),
        revision: None,
        history_warning: None,
        dial_preview: None,
        rejected: None,
        followers: Default::default(),
        note_drafts: Default::default(),
        script_draft: Default::default(),

        case: None,
        core: crate::document::open_core(root.candidate, Default::default())?,
    };
    assert!(
        song.parameter_nodes()?
            .iter()
            .any(|(g, n, kind)| *g == graph && *n == child && kind == "script")
    );
    let fields = song.parameters(child)?;
    let depth = fields[0]["path"].as_str().ok_or("depth path")?;
    let frequency = fields[1]["path"].as_str().ok_or("frequency path")?;
    assert_eq!(song.read_field(child, depth)?["stored_value"], Value::Null);
    song.write_field_json(
        song.core.snapshot().revision().expected(),
        child,
        frequency,
        "12",
    )?;
    song.write_field_json(
        song.core.snapshot().revision().expected(),
        child,
        depth,
        "0.75",
    )?;
    song.write_field_json(
        song.core.snapshot().revision().expected(),
        parent,
        "/slots/14/amount",
        "-0.5",
    )?;
    assert_eq!(song.read_field(child, frequency)?["native_value"], 12.0);
    assert_eq!(song.read_field(child, depth)?["stored_value"], 0.75);
    assert_eq!(
        song.read_field(parent, "/slots/14/amount")?["native_value"],
        -0.5
    );
    let snapshot = song.core.snapshot();
    assert!(
        song.write_field_json(snapshot.revision().expected(), child, depth, "1.1")
            .is_err()
    );
    assert!(
        song.write_field_json(
            snapshot.revision().expected(),
            parent,
            "/slots/14/script",
            "null"
        )
        .is_err()
    );
    assert_eq!(snapshot.revision(), song.core.snapshot().revision());

    let grid = crate::views::grid::Grid::find(snapshot.document().data(), graph)
        .ok_or("missing matrix graph")?;
    let (_, source) = grid
        .nodes()
        .into_iter()
        .find(|(id, _)| *id == parent)
        .ok_or("missing matrix")?;
    let reset = crate::views::module::ModuleSpec::grid(parent, source)?
        .resets()
        .into_iter()
        .find(|item| item.node == child && item.path == depth)
        .ok_or("missing hosted depth reset")?;
    song.write_fields_json(
        snapshot.revision().expected(),
        reset.node,
        &[(reset.path, reset.token)],
    )?;
    assert_eq!(song.read_field(child, depth)?["native_value"], 0.5);
    assert_eq!(song.read_field(child, frequency)?["native_value"], 12.0);
    assert_eq!(
        song.read_field(parent, "/slots/14/amount")?["native_value"],
        -0.5
    );
    Ok(())
}
#[test]
fn stockholm_graphs() -> Result<(), Error> {
    let song = Song::open()?;
    let snapshot = song.core.snapshot();
    let instruments = &snapshot.document().data().instruments;
    assert_eq!(instruments.len(), 8);
    let bass = instruments
        .iter()
        .find(|i| i.name == "Carpenter Pulse Bass")
        .ok_or("bass")?;
    let graph = &bass.patch.graph;
    assert_eq!((graph.nodes.len(), graph.edges.len()), (8, 8));
    let (filter, config) = graph
        .nodes
        .iter()
        .find_map(|n| match &n.definition {
            perty_project::graph::NodeDefinition::Filter(f) => Some((n.id, f)),
            _ => None,
        })
        .ok_or("filter")?;
    assert_eq!(config.cutoff.as_hertz().as_f32(), 700.0);
    let sources: Vec<_> = graph
        .edges
        .iter()
        .filter(|e| e.to.node == filter && e.to.port.as_str() == "cutoff_cv")
        .filter_map(|e| graph.nodes.iter().find(|n| n.id == e.from.node))
        .collect();
    assert_eq!(sources.len(), 2);
    assert!(sources.iter().any(|n| matches!(
        n.definition,
        perty_project::graph::NodeDefinition::Envelope(_)
    )));
    assert!(
        sources
            .iter()
            .any(|n| matches!(n.definition, perty_project::graph::NodeDefinition::Lfo(_)))
    );
    Ok(())
}

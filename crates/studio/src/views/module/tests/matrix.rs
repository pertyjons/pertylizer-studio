use super::*;

/// A slot reads any output of its graph or a voice macro and modulates any
/// continuous field of another node there; the owned-patch path plays only
/// a cable-free LFO into a filter's cutoff or an oscillator's pitch.
#[test]
fn a_matrix_offers_its_graphs_outputs_and_continuous_fields() -> Result<(), Error> {
    let (song, node) = matrix_document()?;
    let mounted = mount_in_graph(&song, &node)?;
    let snapshot = song.borrow().core.snapshot();
    let graph = &snapshot.document().data().instruments[0].patch.graph;
    let names = crate::views::patch::PatchNames::new(&graph.nodes)?;
    let scope = super::super::Scope {
        graph,
        names: &names,
        show: None,
        edit: None,
    };
    let mut fields = fields("mod_matrix", &configuration("mod_matrix")?)?;
    super::super::routes::Choices::new(&scope, node.id)?.apply(&mut fields, &scope);
    let options = |key: &str| -> Result<Vec<String>, Error> {
        let field = fields.iter().find(|f| f.key() == key).ok_or("field")?;
        match &field.kind {
            Kind::Choice { options, .. } => {
                Ok(options.iter().map(|o| field.shown(&o.value)).collect())
            }
            _ => Err("not a choice".into()),
        }
    };
    let sources = options("slots/0/source")?;
    for wanted in [
        "None",
        "Macros › Velocity",
        "Macros › Mod wheel",
        "LFO 1 › Out",
        "Envelope 1 › Out",
    ] {
        assert!(sources.iter().any(|s| s == wanted), "{wanted}: {sources:?}");
    }
    assert!(!sources.iter().any(|s| s.starts_with("Mod matrix")));
    let destinations = options("slots/0/destination")?;
    for wanted in [
        "Filter 1 › Cutoff",
        "Oscillator 1 › Pitch",
        "Oscillator 1 › Detune",
        "LFO 1 › Modulation rate",
    ] {
        assert!(
            destinations.iter().any(|s| s == wanted),
            "{wanted}: {destinations:?}"
        );
    }
    // Choices, switches and nested fields are not modulation targets.
    for absent in ["Filter 1 › Mode", "Oscillator 1 › Waveform"] {
        assert!(!destinations.iter().any(|s| s == absent), "{absent}");
    }
    drop(mounted);
    Ok(())
}

/// A route's From dropdown lists None, then the macros and every module of
/// the graph under their own headings, each option named within its group.
/// Choosing one writes the field, and the closed dropdown names its group.
#[test]
fn a_route_picker_groups_choices_by_module() -> Result<(), Error> {
    let (song, node) = matrix_document()?;
    let mut mounted = mount_in_graph(&song, &node)?;
    let route = mounted
        .ui
        .find_descendant(&mounted.root, "route-0")?
        .ok_or("route")?;
    let source = mounted
        .ui
        .find_descendant(&route, "source")?
        .ok_or("source")?;
    let select = mounted
        .ui
        .find_descendant(&source, "selector")?
        .ok_or("selector")?;
    let mut d = Driver::new(&mut mounted.ui);
    let control = d
        .exposed_part(&select, "control")
        .map_err(|e| e.to_string())?;
    let options = d
        .exposed_part(&select, "options")
        .map_err(|e| e.to_string())?;
    assert_eq!(chosen(&mut d, &control)?, "None");
    d.click(&control).map_err(|e| e.to_string())?;
    let items = d.semantics(&options).map_err(|e| e.to_string())?.items;
    let named = |index: usize| {
        items.get(index).map(|item| {
            (
                item.group.clone().unwrap_or_default(),
                item.name.clone().unwrap_or_default(),
            )
        })
    };
    assert_eq!(named(0), Some((String::new(), "None".into())));
    assert_eq!(named(1), Some(("Macros".into(), "Velocity".into())));
    assert!(
        !items
            .iter()
            .any(|item| item.name.as_deref().is_some_and(|n| n.contains(" · ")))
    );
    let out = items
        .iter()
        .position(|item| {
            item.group.as_deref() == Some("LFO 1") && item.name.as_deref() == Some("Out")
        })
        .ok_or("LFO 1 › Out")?;
    // The keyboard passes over the headings, one option per step.
    for _ in 0..out {
        d.key(KeyCode::ArrowDown).map_err(|e| e.to_string())?;
    }
    d.key(KeyCode::Enter).map_err(|e| e.to_string())?;
    d.settle().map_err(|e| e.to_string())?;
    let written = song.borrow().core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| n.id == node.id)
        .map(|n| serde_json::to_value(&n.definition))
        .transpose()?
        .ok_or("matrix")?;
    assert_eq!(
        written["mod_matrix"]["slots"][0]["source"],
        json!({"signal": {"node": "60", "port": "out"}})
    );
    let mut d = Driver::new(&mut mounted.ui);
    assert_eq!(chosen(&mut d, &control)?, "LFO 1 › Out");
    Ok(())
}

/// A new matrix shows one route to fill. Choosing both ends shows the next,
/// the status follows the owned-patch limits, and Remove clears the slot in
/// one edit, which hides the extra route again.
#[test]
fn routes_appear_as_they_are_filled_and_remove_in_one_edit() -> Result<(), Error> {
    let (song, node) = matrix_document()?;
    let mut mounted = mount_in_graph(&song, &node)?;
    assert_eq!(mounted.routes(), [0]);
    assert_eq!(mounted.route_text(0, "heading")?, "New route");
    assert_eq!(mounted.route_text(0, "status")?, "");

    let lfo = r#"{"signal":{"node":"60","port":"out"}}"#;
    let envelope = r#"{"signal":{"node":"44","port":"out"}}"#;
    let oscillator = r#"{"signal":{"node":"42","port":"out"}}"#;
    let cutoff = r#"{"node":"43","parameter":{"native":"cutoff"}}"#;
    route_write(&song, &node, &[("/slots/0/source", lfo)])?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.routes(), [0, 1]);
    assert_eq!(mounted.route_text(0, "heading")?, "Route 1");
    assert_eq!(mounted.route_text(0, "status")?, "Choose a destination");

    route_write(&song, &node, &[("/slots/0/destination", cutoff)])?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.route_text(0, "status")?, "Zero amount");
    route_write(&song, &node, &[("/slots/0/amount", "-0.25")])?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.route_text(0, "status")?, "Playable");
    // Under Stage 8, an audio oscillator output is still not a control
    // modulation source, whereas an envelope control output is playable.
    route_write(&song, &node, &[("/slots/0/source", oscillator)])?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.route_text(0, "status")?, "Source not played");
    route_write(&song, &node, &[("/slots/0/source", envelope)])?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.route_text(0, "status")?, "Playable");
    route_write(&song, &node, &[("/slots/0/enabled", "false")])?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.route_text(0, "status")?, "Off");

    // The tree's rows edit the same fields: their lists name the choices.
    let tree = mounted
        .ui
        .find_descendant(&mounted.root, "tree")?
        .ok_or("tree")?;
    let row = mounted
        .ui
        .find_descendant(&tree, "slots-0-source")?
        .ok_or("tree row")?;
    let select = mounted.ui.find_descendant(&row, "select")?.ok_or("list")?;
    assert_eq!(
        chosen(&mut Driver::new(&mut mounted.ui), &select)?,
        "Envelope 1 › Out"
    );

    let before = revision(&song);
    let route = mounted
        .ui
        .find_descendant(&mounted.root, "route-0")?
        .ok_or("route")?;
    let remove = mounted
        .ui
        .find_descendant(&route, "button")?
        .ok_or("remove")?;
    let mut driver = Driver::new(&mut mounted.ui);
    driver.click(&remove).map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    assert_eq!(revision(&song), before + 1);
    for (path, value) in [
        ("/slots/0/source", Value::Null),
        ("/slots/0/destination", Value::Null),
        ("/slots/0/amount", json!(0.0)),
        ("/slots/0/enabled", json!(true)),
    ] {
        assert_eq!(read_back(&song, &node, path)?, value, "{path}");
    }
    assert_eq!(mounted.routes(), [0]);
    assert_eq!(mounted.route_text(0, "heading")?, "New route");
    Ok(())
}

/// A source the graph does not offer, such as another node's parameter, is
/// kept and named instead of being replaced.
#[test]
fn a_source_the_graph_does_not_offer_is_kept_and_named() -> Result<(), Error> {
    let (song, node) = matrix_document()?;
    let kept = r#"{"parameter":{"address":{"node":"43","parameter":{"native":"resonance"}},"layer":"base"}}"#;
    route_write(&song, &node, &[("/slots/2/source", kept)])?;
    // A card is built from the document as it is when the card is made.
    let node = song.borrow().core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| n.id == node.id)
        .ok_or("matrix")?
        .clone();
    let mut mounted = mount_in_graph(&song, &node)?;
    // The first free slot is the new route; the slot between stays hidden.
    assert_eq!(mounted.routes(), [0, 2]);
    assert_eq!(mounted.route_text(2, "status")?, "Choose a destination");
    let tree = mounted
        .ui
        .find_descendant(&mounted.root, "tree")?
        .ok_or("tree")?;
    let row = mounted
        .ui
        .find_descendant(&tree, "slots-2-source")?
        .ok_or("tree row")?;
    let select = mounted.ui.find_descendant(&row, "select")?.ok_or("list")?;
    assert_eq!(
        chosen(&mut Driver::new(&mut mounted.ui), &select)?,
        "Filter 1 · resonance (Base value)"
    );
    assert!(read_back(&song, &node, "/slots/2/source")?.is_object());
    Ok(())
}

/// Under Stage 8, a route plays from control signals (including cabled LFOs),
/// macros, or physical parameter layers into any supported parameter on an
/// active node, and refuses audio sources or destinations outside the active
/// component.
#[test]
fn route_status_follows_cables_at_both_ends() -> Result<(), Error> {
    let lfo = r#"{"signal":{"node":"60","port":"out"}}"#;
    let mod_wheel = r#"{"macro":"mod_wheel"}"#;
    let cutoff = r#"{"node":"43","parameter":{"native":"cutoff"}}"#;
    let resonance = r#"{"node":"43","parameter":{"native":"resonance"}}"#;
    let status = |song: Rc<RefCell<Song>>,
                  node: GraphNode,
                  source: &str,
                  destination: &str|
     -> Result<String, Error> {
        let mut mounted = mount_in_graph(&song, &node)?;
        route_write(
            &song,
            &node,
            &[
                ("/slots/0/source", source),
                ("/slots/0/destination", destination),
                ("/slots/0/amount", "0.5"),
            ],
        )?;
        Driver::new(&mut mounted.ui)
            .settle()
            .map_err(|e| e.to_string())?;
        mounted.route_text(0, "status")
    };
    let (song, node) = matrix_document()?;
    assert_eq!(status(song, node, lfo, cutoff)?, "Playable");

    // Stage 8 executes cabled LFOs (including Envelope -> LFO rate_cv) and
    // macros into Filter resonance.
    let (song, node) = matrix_document_with(|graph| {
        graph["edges"]
            .as_array_mut()
            .ok_or("edges")?
            .push(json!({"id": "90",
            "from": {"node": "44", "port": "out"}, "to": {"node": "60", "port": "rate_cv"}}));
        Ok(())
    })?;
    assert_eq!(status(song, node, lfo, cutoff)?, "Playable");

    let (song, node) = matrix_document()?;
    assert_eq!(status(song, node, mod_wheel, resonance)?, "Playable");

    let (song, node) = matrix_document_with(|graph| {
        let edges = graph["edges"].as_array_mut().ok_or("edges")?;
        edges.retain(|e| e["from"]["node"] != "43" && e["to"]["node"] != "43");
        Ok(())
    })?;
    assert_eq!(status(song, node, lfo, cutoff)?, "Destination not played");
    Ok(())
}

/// The matrix card with two routes and the next free slot.
#[test]
#[ignore = "writes an image to STUDIO_SHEET"]
fn contact_sheet_matrix() -> Result<(), Error> {
    let directory = std::env::var("STUDIO_SHEET")?;
    let (song, node) = routed_matrix()?;
    let graph = song.borrow().core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .clone();
    let names = crate::views::patch::PatchNames::new(&graph.nodes)?;
    let scope = super::super::Scope {
        graph: &graph,
        names: &names,
        show: None,
        edit: None,
    };
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(700., 1400., 1.)?)?;
    if std::env::var_os("STUDIO_LIGHT").is_some() {
        ui.theme().set_mode(pert_ui::ThemeMode::Light)?;
    }
    let mut live = Live::default();
    let shown = panel(
        &mut ui,
        &song,
        crate::views::module::ModuleSpec::read(&node)?,
        "Mod matrix 1",
        Links::default(),
        Some(&scope),
        &mut live,
    )?;
    mount_frame(&mut ui, "mod_matrix", "Mod matrix 1", shown.content)?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    ui.set_capture_support(true);
    let pending = ui.request_capture(CaptureRequest::new(CaptureTarget::window(
        &ui.primary_window(),
    )));
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    CpuRenderer::new().serve_captures(&mut ui);
    let capture = pending
        .try_reply()
        .map_err(|e| e.to_string())?
        .value
        .map_err(|e| e.to_string())?;
    std::fs::write(
        format!("{directory}/mod_matrix-routes.png"),
        capture.image.encode_png(),
    )?;
    Ok(())
}

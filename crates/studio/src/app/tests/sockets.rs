use super::*;

#[test]
fn cutoff_links_trace_the_incoming_edges_independently_of_value_editing() -> TestResult {
    let song = crate::song::Song::open().map_err(|e| e as Box<dyn std::error::Error>)?;
    let snapshot = song.core.snapshot();
    let bass = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.name == "Carpenter Pulse Bass")
        .ok_or("bass")?;
    let filter = bass
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| {
            matches!(
                n.definition,
                perty_project::graph::NodeDefinition::Filter(_)
            )
        })
        .ok_or("filter")?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let views = ui.find_descendant(&root, "canvas")?.ok_or("canvases")?;
    let canvas = ui
        .find_descendant(&views, &format!("instrument-{}", bass.id.as_u64()))?
        .ok_or("bass canvas")?;
    let module = format!("node-{}", filter.id.as_u64());
    let frame = ui.find(&canvas, &[&module])?.ok_or("filter frame")?;
    let readout = within(&ui, &frame, "cutoff", "value")?.ok_or("cutoff")?;
    let badge = within(&ui, &frame, "cutoff", "port-links")?.ok_or("link count")?;
    let dial = within(&ui, &frame, "cutoff", "knob")?.ok_or("cutoff knob")?;
    let reference = within(&ui, &frame, "resonance", "knob")?.ok_or("resonance knob")?;
    assert_eq!(
        ui.bounds(&dial)?.map(|r| r.width()),
        ui.bounds(&reference)?.map(|r| r.width())
    );
    let trace = |ui: &Runtime, count: &str, selected: &str| -> TestResult {
        let info = ui
            .inspect()
            .components
            .into_iter()
            .find(|c| {
                c.key == format!("instrument-{}", bass.id.as_u64())
                    && c.details.properties.contains_key("highlighted_cables")
            })
            .ok_or("canvas details")?;
        for (key, value) in [("highlighted_cables", count), ("selected_module", selected)] {
            assert_eq!(
                info.details.properties.get(key),
                Some(&pert_ui::InspectValue::Text(value.to_owned()))
            );
        }
        Ok(())
    };
    let mut driver = Driver::new(&mut ui);
    driver.click(&readout)?;
    driver.type_text("860")?;
    driver.key(KeyCode::Enter)?;
    trace(&ui, "0", &module)?;
    Driver::new(&mut ui).click(&badge)?;
    trace(&ui, "2", &module)?;

    let edges: Vec<_> = bass
        .patch
        .graph
        .edges
        .iter()
        .filter(|e| e.to.node == filter.id && e.to.port.as_str() == "cutoff_cv")
        .collect();
    assert_eq!(edges.len(), 2);
    for e in edges {
        let key = format!("edge-{}", e.id.as_u64());
        let row = ui
            .find_descendant(&root, &key)?
            .ok_or("cutoff source row")?;
        ui.reveal(&row)?;
        Driver::new(&mut ui).settle()?;
        Driver::new(&mut ui).click(&row)?;
        trace(&ui, "1", &format!("node-{}", e.from.node.as_u64()))?;
        let modules = ui.find_descendant(&root, "module-tree")?.ok_or("modules")?;
        let filter = ui
            .find(&modules, &[&format!("module-{module}")])?
            .ok_or("filter")?;
        Driver::new(&mut ui).click(&filter)?;
        Driver::new(&mut ui).click(&badge)?;
        trace(&ui, "2", &module)?;
    }
    assert!(matches!(
        Driver::new(&mut ui).semantics(&readout)?.value,
        Some(pert_ui::SemanticValue::Text(value)) if value=="860"
    ));
    let connections = ui
        .find_descendant(&root, "connections")?
        .ok_or("Connections picker")?;
    let mut driver = Driver::new(&mut ui);
    driver.click(&connections)?;
    driver.type_text("Disconnect LFO")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let frame = ui
        .find_descendant(&views, &module)?
        .ok_or("updated filter")?;
    let badge = within(&ui, &frame, "cutoff", "port-links")?.ok_or("remaining cutoff cable")?;
    let mut driver = Driver::new(&mut ui);
    driver.click(&badge)?;
    let remaining = bass
        .patch
        .graph
        .edges
        .iter()
        .find(|e| {
            e.to.node == filter.id
                && e.to.port.as_str() == "cutoff_cv"
                && bass.patch.graph.nodes.iter().any(|n| {
                    n.id == e.from.node
                        && matches!(
                            n.definition,
                            perty_project::graph::NodeDefinition::Envelope(_)
                        )
                })
        })
        .ok_or("envelope cable")?;
    let row = ui
        .find_descendant(&root, &format!("edge-{}", remaining.id.as_u64()))?
        .ok_or("surviving edge identity")?;
    ui.reveal(&row)?;
    Driver::new(&mut ui).settle()?;
    Driver::new(&mut ui).click(&row)?;
    let value = within(&ui, &frame, "cutoff", "value")?.ok_or("updated cutoff")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&value)?.value,
        Some(pert_ui::SemanticValue::Text("860".into()))
    );
    Ok(())
}

#[test]
fn amplifier_cables_meet_the_painted_ports_through_drag_and_zoom() -> TestResult {
    use pert_ui::{PathElement, component::DrawCommand};
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let amplifier = ui.find_descendant(&root, "node-45")?.ok_or("amplifier")?;
    let input = ui
        .find_descendant(&amplifier, "in-in")?
        .ok_or("audio input")?;
    let output = ui
        .find_descendant(&amplifier, "out-out")?
        .ok_or("audio output")?;
    let labels =
        |ui: &Runtime, keys: &[&str]| -> Result<Vec<pert_ui::Rect>, Box<dyn std::error::Error>> {
            keys.iter()
                .map(|key| {
                    let label = ui
                        .find_descendant(&amplifier, &format!("name-{key}"))?
                        .ok_or("socket label")?;
                    Ok(ui.bounds(&label)?.ok_or("label bounds")?)
                })
                .collect()
        };
    let verify = |ui: &mut Runtime| -> TestResult {
        let left = ui.bounds(&input)?.ok_or("input bounds")?;
        let right = ui.bounds(&output)?.ok_or("output bounds")?;
        // The controls sit between the widest labels on either side.
        let inner_left = labels(ui, &["in-in", "in-in_l", "in-in_r", "in-cv", "in-pan_cv"])?
            .iter()
            .map(|r| r.x() + r.width())
            .fold(f32::MIN, f32::max);
        let inner_right = labels(ui, &["out-out", "out-out_l", "out-out_r"])?
            .iter()
            .map(|r| r.x())
            .fold(f32::MAX, f32::min);
        let mut body_left = f32::MAX;
        let mut body_right = f32::MIN;
        for key in ["level", "pan", "cv_bipolar"] {
            let field = ui
                .find_descendant(&amplifier, key)?
                .ok_or("amplifier control")?;
            let body = ui.bounds(&field)?.ok_or("control bounds")?;
            assert!(
                inner_left <= body.x() && body.x() + body.width() <= inner_right,
                "{key} outside middle column"
            );
            body_left = body_left.min(body.x());
            body_right = body_right.max(body.x() + body.width());
        }
        let scene = ui.paint()?;
        let title = ui
            .find_descendant(&amplifier, "title")?
            .ok_or("amplifier title")?;
        let footer = ui
            .find_descendant(&amplifier, "footer")?
            .ok_or("amplifier footer")?;
        let title = ui.bounds(&title)?.ok_or("title bounds")?;
        let footer = ui.bounds(&footer)?.ok_or("footer bounds")?;
        for (from, to) in [(inner_left, body_left), (body_right, inner_right)] {
            assert!(
                scene
                    .commands()
                    .iter()
                    .any(|cmd| matches!(cmd,DrawCommand::FillRect {rect,..}
                        if rect.x() >= from - 0.1 && rect.x() + rect.width() <= to + 0.1
                        && rect.width() < 2.0 && rect.y()>title.y()+title.height()
                        && rect.y()<left.y() && rect.y()+rect.height()>left.y()+left.height()
                        && rect.y()+rect.height()<footer.y()
                    )),
                "missing body divider"
            );
        }
        let socket_center = |hit: pert_ui::Rect| {
            scene.commands().iter().find_map(|command| {
                let DrawCommand::DrawShape {
                    geometry: pert_ui::ShapeGeometry::Rect { rect, .. },
                    border: Some(_),
                    ..
                } = command
                else {
                    return None;
                };
                let center = rect.center();
                (rect.width() == rect.height() && hit.contains(center))
                    .then_some((center.x(), center.y()))
            })
        };
        let incoming = socket_center(left).ok_or("painted input ring")?;
        let outgoing = socket_center(right).ok_or("painted output ring")?;
        let mut found = [false; 2];
        for cmd in scene.commands() {
            let DrawCommand::DrawVector {
                vector,
                origin,
                scale,
                ..
            } = cmd
            else {
                continue;
            };
            let geometry = scene.vector(*vector).ok_or("vector")?;
            let [
                PathElement::Move(start),
                PathElement::Line(_),
                PathElement::Line(_),
                PathElement::Line(end),
            ] = geometry.path().elements()
            else {
                continue;
            };
            for (i, point, (x, y)) in [(0, end, incoming), (1, start, outgoing)] {
                found[i] |= (origin.x() + point.x() * scale - x).abs() < 0.1
                    && (origin.y() + point.y() * scale - y).abs() < 0.1;
            }
        }
        assert_eq!(found, [true, true]);
        Ok(())
    };
    verify(&mut ui)?;
    let frame = ui.bounds(&amplifier)?.ok_or("frame")?;
    let start = Point::new(frame.x() + 40.0, frame.y() + 18.0)?;
    let end = start.offset(24.0, 30.0)?;
    pointer(&mut ui, start, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut ui, end, PointerKind::Move)?;
    verify(&mut ui)?;
    pointer(&mut ui, end, PointerKind::Release(PointerButton::Primary))?;
    pointer(
        &mut ui,
        start,
        PointerKind::Pinch(pert_ui::Magnification::new(1.25)?),
    )?;
    assert!(ui.bounds(&amplifier)?.ok_or("zoomed frame")?.width() > frame.width());
    verify(&mut ui)?;
    let pan_start = Point::new(205.0, 180.0)?;
    let pan_end = Point::new(221.0, 189.0)?;
    pointer(
        &mut ui,
        pan_start,
        PointerKind::Press(PointerButton::Middle),
    )?;
    pointer(&mut ui, pan_end, PointerKind::Move)?;
    verify(&mut ui)?;
    pointer(
        &mut ui,
        pan_end,
        PointerKind::Release(PointerButton::Middle),
    )?;
    pointer(&mut ui, pan_end, PointerKind::Scroll(Point::new(5.0, 7.0)?))?;
    verify(&mut ui)?;
    Ok(())
}

/// Every socket a type declares is on its card with its short name,
/// whether or not a cable uses it.
#[test]
fn every_declared_socket_is_drawn_with_its_name() -> TestResult {
    use perty_project::authoring::{parameter_fields::ParameterOwner, presentation};
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let snapshot = song.core.snapshot();
    let graph = &snapshot.document().data().instruments[0].patch.graph;
    let mut drawn = 0;
    for node in &graph.nodes {
        let variant = ParameterOwner::Native(&node.definition)
            .variant()
            .map_err(|e| e.to_string())?;
        let card = ui
            .find_descendant(&root, &format!("node-{}", node.id.as_u64()))?
            .ok_or("card")?;
        for port in presentation::ports(&variant) {
            let side = match port.direction {
                presentation::PortDirection::Input => "in",
                presentation::PortDirection::Output => "out",
            };
            let key = format!("{side}-{}", port.key);
            assert!(
                ui.find_descendant(&card, &key)?.is_some(),
                "{variant} {key}"
            );
            let label = ui
                .find_descendant(&card, &format!("name-{key}"))?
                .ok_or("socket label")?;
            let label = ui.find_descendant(&label, "label")?.ok_or("label text")?;
            assert_eq!(
                Driver::new(&mut ui).semantics(&label)?.name.as_deref(),
                Some(port.short_name),
                "{variant} {key}"
            );
            drawn += 1;
        }
    }
    // Oscillator 9, Filter 4, Envelope 3, Amplifier 8 and Output 6.
    assert_eq!(drawn, 30);
    Ok(())
}

/// A field an input modulates links to that input's cables. Following a
/// cable's row leads to the card at its other end.
#[test]
fn a_modulated_field_links_to_its_cables_and_a_cable_row_leads_on() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let snapshot = song.core.snapshot();
    let graph = &snapshot.document().data().instruments[0].patch.graph;
    let edge = graph
        .edges
        .iter()
        .find(|e| e.to.port.as_str() == "cv")
        .ok_or("envelope to amplifier cable")?;
    let amplifier = format!("node-{}", edge.to.node.as_u64());
    let envelope = format!("node-{}", edge.from.node.as_u64());
    let card = ui.find_descendant(&root, &amplifier)?.ok_or("amplifier")?;
    let badge = within(&ui, &card, "level", "port-links")?.ok_or("level links")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&badge)?.name.as_deref(),
        Some("1")
    );
    assert!(within(&ui, &card, "pan", "port-links")?.is_none());
    Driver::new(&mut ui).click(&badge)?;
    assert_eq!(canvas_trace(&ui)?, ("1".into(), amplifier.clone()));
    let row = ui
        .find_descendant(&root, &format!("edge-{}", edge.id.as_u64()))?
        .ok_or("cable row")?;
    ui.reveal(&row)?;
    Driver::new(&mut ui).settle()?;
    Driver::new(&mut ui).click(&row)?;
    assert_eq!(canvas_trace(&ui)?, ("1".into(), envelope));
    Ok(())
}

/// A cable on a socket its type does not declare keeps a socket of its own.
#[test]
fn an_undeclared_socket_name_is_kept_and_drawn() -> TestResult {
    let mut project = crate::song::Song::fixture().map_err(|e| e as Box<dyn std::error::Error>)?;
    let edges = project["instruments"][0]["patch"]["graph"]["edges"]
        .as_array_mut()
        .ok_or("edges")?;
    let edge = edges
        .iter_mut()
        .find(|e| e["to"]["port"] == "cv")
        .ok_or("cv cable")?;
    edge["to"]["port"] = "mystery".into();
    // The card's own parts must not collide with any port name.
    let mut heading = edge.clone();
    heading["id"] = "91".into();
    heading["to"]["port"] = "heading".into();
    let mut outlet = edge.clone();
    outlet["id"] = "92".into();
    outlet["from"]["port"] = "heading".into();
    outlet["to"]["port"] = "pan_cv".into();
    let amplifier = format!("node-{}", edge["to"]["node"].as_str().ok_or("node")?);
    let envelope = format!("node-{}", edge["from"]["node"].as_str().ok_or("node")?);
    edges.extend([heading, outlet]);
    project["allocation"]["high_water"] = "100".into();
    let song = crate::song::Song::of(serde_json::from_value(project)?)
        .map_err(|e| e as Box<dyn std::error::Error>)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1800.0, 1100.0, 1.0)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let card = ui.find_descendant(&root, &amplifier)?.ok_or("amplifier")?;
    assert!(ui.find_descendant(&card, "in-cv")?.is_some());
    assert!(ui.find_descendant(&card, "in-heading")?.is_some());
    assert!(ui.find_descendant(&card, "rail-in")?.is_some());
    let source = ui.find_descendant(&root, &envelope)?.ok_or("envelope")?;
    assert!(ui.find_descendant(&source, "out-heading")?.is_some());
    assert!(ui.find_descendant(&source, "rail-out")?.is_some());
    let label = ui
        .find_descendant(&card, "name-in-mystery")?
        .ok_or("kept socket")?;
    let label = ui.find_descendant(&label, "label")?.ok_or("label text")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&label)?.name.as_deref(),
        Some("mystery")
    );
    Ok(())
}

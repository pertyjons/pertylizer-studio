use super::*;

#[test]
fn stockholm_new_oscillator_and_filter_reach_the_existing_amplifier() -> TestResult {
    let song = crate::song::Song::open().map_err(|e| e as Box<dyn std::error::Error>)?;
    let initial = song.core.snapshot();
    let bass = initial
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.name == "Carpenter Pulse Bass")
        .ok_or("bass")?;
    let amp = bass
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| {
            matches!(
                n.definition,
                perty_project::graph::NodeDefinition::Amplifier(_)
            )
        })
        .ok_or("amp")?
        .id;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1650., 1000., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let choose = |ui: &mut Runtime, button: &str, query: &str| -> TestResult {
        let action = ui.find_descendant(&root, button)?.ok_or("action")?;
        let mut d = Driver::new(ui);
        d.click(&action)?;
        d.type_text(query)?;
        d.key(KeyCode::Enter)?;
        d.settle()?;
        Ok(())
    };
    let selected = |ui: &Runtime| {
        ui.inspect().components.into_iter().find_map(|c| {
            match c.details.properties.get("selected_module") {
                Some(pert_ui::InspectValue::Text(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            }
        })
    };
    choose(&mut ui, "add-module", "Oscillator")?;
    let osc = selected(&ui).ok_or("new oscillator")?;
    choose(&mut ui, "add-module", "Filter")?;
    let filter = selected(&ui).ok_or("new filter")?;
    let fit = (ui.find_descendant(&root, "patch-zoom-fit")?).ok_or("fit")?;
    Driver::new(&mut ui).click(&fit)?;
    Driver::new(&mut ui).settle()?;
    let socket = |card: &str, key: &str| -> Result<Point, Box<dyn std::error::Error>> {
        let card = ui.find_descendant(&root, card)?.ok_or("card")?;
        let port = ui.find_descendant(&card, key)?.ok_or("socket")?;
        let r = ui.bounds(&port)?.ok_or("socket bounds")?;
        Ok(r.center())
    };
    let origin = socket(&osc, "out-out")?;
    let target = socket(&filter, "in-in")?;
    let filter_out = socket(&filter, "out-out")?;
    let amplifier_in = socket(&format!("node-{}", amp.as_u64()), "in-in")?;
    Driver::new(&mut ui).drag(origin, target)?;
    let heading = ui.find_descendant(&root, "instrument")?.ok_or("heading")?;
    assert!(
        Driver::new(&mut ui)
            .semantics(&heading)?
            .name
            .is_some_and(|name| name.contains(&bass.name))
    );
    let status = ui.find_descendant(&root, "cable-status")?.ok_or("status")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&status)?.name.as_deref(),
        Some("Connected")
    );
    choose(&mut ui, "connections", "Disconnect → Amplifier 1 · In")?;
    let base_count = bass.patch.graph.edges.len() + bass.channel.inserts.edges.len();
    let count = |ui: &Runtime| -> Result<usize, Box<dyn std::error::Error>> {
        let slot = ui
            .find_descendant(&root, &format!("slot-instrument-{}", bass.id.as_u64()))?
            .ok_or("slot")?;
        let id = ui
            .children(&slot)?
            .into_iter()
            .next()
            .ok_or("empty patch slot")?;
        let details = ui
            .inspect()
            .components
            .into_iter()
            .find(|c| Some(c.key.as_str()) == ui.key(&id).ok())
            .ok_or("patch")?
            .details;
        match details.properties.get("cable_count") {
            Some(pert_ui::InspectValue::Text(n)) => Ok(n.parse()?),
            _ => Err("cable count".into()),
        }
    };
    assert_eq!(count(&ui)?, base_count);
    Driver::new(&mut ui).drag(filter_out, amplifier_in)?;
    assert_eq!(count(&ui)?, base_count + 1);
    // An input takes several cables, but not the same one twice.
    Driver::new(&mut ui).drag(filter_out, target)?;
    assert_eq!(count(&ui)?, base_count + 2);
    Driver::new(&mut ui).drag(origin, target)?;
    let status = ui
        .find_descendant(&root, "cable-status")?
        .ok_or("refusal")?;
    assert!(
        Driver::new(&mut ui)
            .semantics(&status)?
            .name
            .unwrap_or_default()
            .contains("already exists")
    );
    assert!(ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("cable_count"),Some(pert_ui::InspectValue::Text(n)) if n == &(bass.patch.graph.edges.len()+bass.channel.inserts.edges.len()+2).to_string())));
    Ok(())
}

#[test]
fn drag_between_free_sockets_creates_a_project_connection() -> TestResult {
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let case = &song.case.as_ref().ok_or("fixture")?.cable;
    let source = format!("node-{}", case.from.node.as_u64());
    let target = format!("node-{}", case.to.node.as_u64());
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1440., 900., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    move_card(&mut ui, &root, &target, 50., 0.)?;
    let socket = |module: &str, port: &str| -> Result<Point, Box<dyn std::error::Error>> {
        let card = ui.find_descendant(&root, module)?.ok_or("card")?;
        let socket = ui.find_descendant(&card, port)?.ok_or("port")?;
        let r = ui.bounds(&socket)?.ok_or("port bounds")?;
        Ok(r.center())
    };
    let start = socket(&source, "out-out")?;
    let stop = socket(&target, "in-in")?;
    let cv = socket(&target, "in-cutoff_cv")?;
    for (end, expected) in [(cv, "3"), (stop, "4")] {
        Driver::new(&mut ui).drag(start, end)?;
        let status = ui
            .find_descendant(&root, "cable-status")?
            .ok_or("feedback")?;
        let message = Driver::new(&mut ui).semantics(&status)?.name;
        assert!(ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("cable_count"),Some(pert_ui::InspectValue::Text(n)) if n==expected)), "{message:?}");
        assert!(message.unwrap_or_default().contains(if expected == "3" {
            "No direct cable"
        } else {
            "Connected"
        }));
    }
    for (chord, count) in [
        (pert_ui::KeyChord::primary('z'), "3"),
        (pert_ui::KeyChord::primary('z').shifted(), "4"),
    ] {
        let mut driver = Driver::new(&mut ui);
        driver.chord(chord, KeyCode::KeyZ)?;
        driver.settle()?;
        assert!(ui.find_descendant(&root, "cable-status")?.is_none());
        assert!(ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("cable_count"),Some(pert_ui::InspectValue::Text(n)) if n==count)), "expected {count} cables");
    }
    Ok(())
}

#[test]
fn dragging_a_modulator_only_creates_direct_cables() -> TestResult {
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let case = &song.case.as_ref().ok_or("fixture")?.cable;
    let filter = format!("node-{}", case.to.node.as_u64());
    let amplifier = "node-45";
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1650., 1000., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let add = ui.find_descendant(&root, "add-module")?.ok_or("add")?;
    let mut d = Driver::new(&mut ui);
    d.click(&add)?;
    d.type_text("LFO")?;
    d.key(KeyCode::Enter)?;
    d.settle()?;
    let selected = |ui: &Runtime| {
        ui.inspect().components.into_iter().find_map(|c| {
            match c.details.properties.get("selected_module") {
                Some(pert_ui::InspectValue::Text(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            }
        })
    };
    let lfo = selected(&ui).ok_or("new LFO")?;
    move_card(&mut ui, &root, &lfo, 320., 255.)?;
    let socket =
        |ui: &Runtime, module: &str, port: &str| -> Result<Point, Box<dyn std::error::Error>> {
            let card = ui.find_descendant(&root, module)?.ok_or("card")?;
            let socket = ui.find_descendant(&card, port)?.ok_or("port")?;
            let r = ui.bounds(&socket)?.ok_or("port bounds")?;
            Ok(r.center())
        };
    let status = |ui: &mut Runtime| -> Result<String, Box<dyn std::error::Error>> {
        let status = ui
            .find_descendant(&root, "cable-status")?
            .ok_or("feedback")?;
        Ok(Driver::new(ui).semantics(&status)?.name.unwrap_or_default())
    };
    let hint = |ui: &Runtime| {
        ui.inspect().components.into_iter().find_map(|c| {
            match c.details.properties.get("cable_hint") {
                Some(pert_ui::InspectValue::Text(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            }
        })
    };
    // Drags from a module's output to a target socket, returning the hint
    // shown before release.
    let drag_to = |ui: &mut Runtime,
                   from: &str,
                   to: &str,
                   port: &str|
     -> Result<Option<String>, Box<dyn std::error::Error>> {
        let (start, end) = (socket(ui, from, "out-out")?, socket(ui, to, port)?);
        let mut driver = Driver::new(ui);
        let mut drag = driver.begin_drag(start)?;
        drag.move_to(end)?;
        let shown = hint(drag.runtime());
        drag.release()?;
        Ok(shown)
    };
    // Under Stage 8, LFO out → Filter cutoff_cv connects directly as a cable.
    assert_eq!(
        drag_to(&mut ui, &lfo, &filter, "in-cutoff_cv")?.as_deref(),
        Some("Release to connect")
    );
    assert_eq!(status(&mut ui)?, "Connected");

    let refused = drag_to(&mut ui, &lfo, amplifier, "in-pan_cv")?.ok_or("missing refusal")?;
    assert!(refused.contains("direct cable"), "{refused}");
    assert_eq!(status(&mut ui)?, refused);
    assert_eq!(selected(&ui).as_deref(), Some(lfo.as_str()));
    assert!(ui.find_descendant(&root, "route-0")?.is_none());

    // The picker distinguishes a second input on the same pair of modules.
    let action = ui
        .find_descendant(&root, "connections")?
        .ok_or("connections")?;
    let mut driver = Driver::new(&mut ui);
    driver.click(&action)?;
    driver.type_text("Connect LFO 1 · Out → Filter 1 · Res CV")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert_eq!(
        drag_to(&mut ui, &lfo, &filter, "in-res_cv")?.as_deref(),
        Some("This cable already exists.")
    );
    Ok(())
}

#[test]
fn existing_matrix_routes_keep_their_marks_and_actions() -> TestResult {
    use crate::song::Song;
    use serde_json::json;
    let build = || -> Result<Song, crate::document::Error> {
        let mut project = Song::fixture()?;
        let nodes = project["instruments"][0]["patch"]["graph"]["nodes"]
            .as_array_mut()
            .ok_or("nodes")?;
        let lfo = perty_project::authoring::presentation::lfo::creation_preset()?;
        nodes.push(json!({"id":"60","description":"","definition":{"lfo":lfo}}));
        let slots = [(0, "60"), (1, "44")].map(|(position, source)| {
            json!({"position":position,"source":{"signal":{"node":source,"port":"out"}},
            "destination":{"node":"45","parameter":{"native":"pan"}},
            "amount":0,"enabled":true,"script":null})
        });
        nodes.push(
            json!({"id":"61","description":"","definition":{"mod_matrix":{
            "slots":slots,"next_slot":2}}}),
        );
        project["allocation"]["high_water"] = json!("100");
        Song::of(serde_json::from_str(&project.to_string())?)
    };
    let song = build().map_err(|e| e as Box<dyn std::error::Error>)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(2200., 1600., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let (lfo, envelope, amplifier, matrix) = ("node-60", "node-44", "node-45", "node-61");
    let selected = |ui: &Runtime| {
        ui.inspect().components.into_iter().find_map(|c| {
            match c.details.properties.get("selected_module") {
                Some(pert_ui::InspectValue::Text(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            }
        })
    };
    // Both sources' sockets and the destination's dial carry the matrix mark.
    let property = |ui: &Runtime,
                    widget: &WidgetId,
                    name: &str|
     -> Result<String, Box<dyn std::error::Error>> {
        let id = ui.inspection_id(widget)?;
        let found = ui.query(
            &pert_ui::InspectionQuery::components(pert_ui::Selector::id(id))
                .detail(pert_ui::Detail::Full),
        );
        match found
            .components
            .first()
            .and_then(|c| c.details.properties.get(name))
        {
            Some(pert_ui::InspectValue::Text(text)) => Ok(text.clone()),
            _ => Err(format!("no {name}").into()),
        }
    };
    let outputs = |ui: &Runtime, card: &str| -> Result<String, Box<dyn std::error::Error>> {
        let card = ui.find_descendant(&root, card)?.ok_or("card")?;
        property(ui, &card, "routed_outputs")
    };
    let pan = |ui: &Runtime| -> Result<String, Box<dyn std::error::Error>> {
        let card = ui.find_descendant(&root, amplifier)?.ok_or("amp card")?;
        let cell = within(ui, &card, "pan", "cell")?.ok_or("pan cell")?;
        property(ui, &cell, "marks")
    };
    assert_eq!(outputs(&ui, lfo)?, "out-out");
    assert_eq!(outputs(&ui, envelope)?, "out-out");
    assert!(pan(&ui)?.contains("matrix"));

    // Showing a route outlines the cards it joins.
    let action = |ui: &mut Runtime, slot: usize, part: &str| -> TestResult {
        let card = ui.find_descendant(&root, matrix)?.ok_or("matrix card")?;
        let route = ui
            .find_descendant(&card, &format!("route-{slot}"))?
            .ok_or("route")?;
        let part = ui.find_descendant(&route, part)?.ok_or("action")?;
        let button = ui.find_descendant(&part, "button")?.ok_or("button")?;
        let mut d = Driver::new(ui);
        d.click(&button)?;
        d.settle()?;
        Ok(())
    };
    let outlined = |ui: &Runtime| {
        ui.inspect()
            .components
            .into_iter()
            .filter(|c| c.visible)
            .find_map(|c| match c.details.properties.get("route_modules") {
                Some(pert_ui::InspectValue::Text(s)) => Some(s.clone()),
                _ => None,
            })
    };
    action(&mut ui, 0, "show")?;
    assert_eq!(selected(&ui).as_deref(), Some(matrix));
    assert_eq!(outlined(&ui), Some(format!("{lfo} {amplifier}")));

    // Removing a route takes its marks at once; the dial keeps the
    // envelope route's mark until that route goes too.
    action(&mut ui, 0, "remove")?;
    assert_eq!(outputs(&ui, lfo)?, "");
    assert_eq!(outlined(&ui).as_deref(), Some(""));
    assert!(pan(&ui)?.contains("matrix"));
    action(&mut ui, 1, "remove")?;
    assert_eq!(outputs(&ui, envelope)?, "");
    assert!(!pan(&ui)?.contains("matrix"));
    // The rows are gone, and the one for the next route has a number of its own.
    let card = ui.find_descendant(&root, matrix)?.ok_or("matrix card")?;
    let mut shown = Vec::new();
    for slot in 0..4 {
        shown.push(
            ui.find_descendant(&card, &format!("route-{slot}"))?
                .is_some(),
        );
    }
    assert_eq!(shown, [false, false, true, false]);
    Ok(())
}

/// A Script has one socket for its first output, which a project may call `out` or `out1`.
#[test]
fn a_script_card_has_sockets_that_take_cables() -> TestResult {
    use crate::song::Song;
    use serde_json::json;
    let build = || -> Result<Song, crate::document::Error> {
        let mut project = Song::fixture()?;
        let graph = &mut project["instruments"][0]["patch"]["graph"];
        let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
        nodes.push(
            json!({"id": "60", "description": "", "definition": {"script": {
                "version": 2, "domain": "control", "source": "out = in1", "state": "61",
                "parameter_state": {"history": {"next": "0", "entries": []}, "values": []},
                "bindings": {"rows": []},
            }}}),
        );
        graph["edges"].as_array_mut().ok_or("edges")?.push(json!({
            "id": "62", "from": {"node": "60", "port": "out1"},
            "to": {"node": "43", "port": "cutoff_cv"},
        }));
        project["allocation"]["high_water"] = json!("100");
        Song::of(serde_json::from_str(&project.to_string())?)
    };
    let song = build().map_err(|e| e as Box<dyn std::error::Error>)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(2200., 1600., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let card = ui.find_descendant(&root, "node-60")?.ok_or("script card")?;
    for key in ["in-in1", "in-in4", "out-out", "out-out4"] {
        assert!(ui.find_descendant(&card, key)?.is_some(), "{key}");
    }
    assert!(ui.find_descendant(&card, "out-out1")?.is_none());
    for (card, output, target, input, message) in [
        (
            "node-60",
            "out-out",
            "node-43",
            "in-cutoff_cv",
            "This cable already exists.",
        ),
        (
            "node-60",
            "out-out2",
            "node-43",
            "in-cutoff_cv",
            "Connected",
        ),
        ("node-44", "out-out", "node-60", "in-in1", "Connected"),
        ("node-60", "out-out", "node-60", "in-in2", "Connected"),
    ] {
        let socket = |card: &str, key: &str| -> Result<Point, Box<dyn std::error::Error>> {
            let card = ui.find_descendant(&root, card)?.ok_or("card")?;
            let socket = ui.find_descendant(&card, key)?.ok_or("socket")?;
            Ok(ui.bounds(&socket)?.ok_or("bounds")?.center())
        };
        let (start, end) = (socket(card, output)?, socket(target, input)?);
        Driver::new(&mut ui).drag(start, end)?;
        let status = (ui.find_descendant(&root, "cable-status")?).ok_or("status")?;
        let shown = Driver::new(&mut ui).semantics(&status)?.name;
        assert_eq!(shown.as_deref(), Some(message), "{card} {output}");
    }
    Ok(())
}

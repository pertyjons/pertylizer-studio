use super::*;

/// A Script's source is checked as it is typed, its reference bound by
/// confirming a proposal and both applied as one edit; a source that does
/// not compile may be applied, and Revert reads the document again.
#[test]
fn a_script_is_edited_bound_and_applied_from_its_card() -> TestResult {
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1650., 1000., 1.)?)?;
    let song = Rc::new(std::cell::RefCell::new(song));
    let commands = commands::Commands::new(&mut ui)?;
    let root = mount_with_commands(
        &mut ui,
        song.clone(),
        None,
        None,
        "studio".into(),
        commands,
        None,
    )?;
    let unapplied = || {
        song.borrow()
            .unapplied_scripts()
            .map(|scripts| scripts.len())
    };
    Driver::new(&mut ui).settle()?;
    let selected = |ui: &Runtime| {
        ui.inspect().components.into_iter().find_map(|c| {
            match c.details.properties.get("selected_module") {
                Some(pert_ui::InspectValue::Text(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            }
        })
    };
    let add = |ui: &mut Runtime, kind: &str| -> TestResult {
        let add = ui.find_descendant(&root, "add-module")?.ok_or("add")?;
        let mut d = Driver::new(ui);
        d.click(&add)?;
        d.type_text(kind)?;
        d.key(KeyCode::Enter)?;
        d.settle()?;
        Ok(())
    };
    add(&mut ui, "LFO")?;
    add(&mut ui, "Script")?;
    let script = selected(&ui).ok_or("new Script")?;
    let card = ui.find_descendant(&root, &script)?.ok_or("Script card")?;
    let edit = ui.find_descendant(&card, "edit-script")?.ok_or("edit")?;
    Driver::new(&mut ui).click(&edit)?;
    Driver::new(&mut ui).settle()?;
    let named = |ui: &mut Runtime, path: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
        let found = ui.find(&session, path)?.ok_or(path.join("/"))?;
        Ok(Driver::new(ui).semantics(&found)?.name.unwrap_or_default())
    };
    let status = |ui: &mut Runtime| named(ui, &["editor", "status", "text"]);
    let chosen = |ui: &mut Runtime, path: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
        let select = ui.find(&session, path)?.ok_or(path.join("/"))?;
        let d = Driver::new(ui);
        let control = d.exposed_part(&select, "control")?;
        // A closed dropdown shows a grouped choice as "Group › Label".
        let Some(pert_ui::SemanticValue::Choice {
            label: Some(label),
            group,
            ..
        }) = d.semantics(&control)?.value
        else {
            return Ok(String::new());
        };
        Ok(group.map_or_else(|| label.clone(), |group| format!("{group} › {label}")))
    };
    assert!(status(&mut ui)?.starts_with("Compiles · 1 parameter · 0 references"));
    // Typing checks the draft; a reference names a module lexically.
    let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
    let source = ui
        .find(&session, &["editor", "script-scroll", "content", "source"])?
        .ok_or("source")?;
    let mut d = Driver::new(&mut ui);
    d.click(&source)?;
    d.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    d.type_text("param rate = 2 [0, 10] \"Rate\"")?;
    d.key(KeyCode::Enter)?;
    d.type_text("src wobble = lfo-1.ou")?;
    d.key(KeyCode::Enter)?; // Accept the member before starting the next line.
    d.key(KeyCode::Enter)?;
    d.type_text("out1 = wobble * ")?;
    d.settle()?;
    assert!(
        status(&mut ui)?.starts_with("Line 3, column"),
        "{}",
        status(&mut ui)?
    );
    let mut d = Driver::new(&mut ui);
    d.type_text("rate")?;
    d.settle()?;
    assert_eq!(
        status(&mut ui)?,
        "Compiles · 1 parameter · 1 reference · 1 unbound"
    );
    let reference = [
        "editor",
        "script-scroll",
        "content",
        "bindings",
        "rows",
        "reference-0",
        "row",
    ];
    let at = |leaf: &[&'static str]| -> Vec<&'static str> {
        reference
            .iter()
            .copied()
            .chain(leaf.iter().copied())
            .collect()
    };
    assert_eq!(named(&mut ui, &at(&["line", "reference"]))?, "lfo-1.out");
    assert_eq!(
        named(&mut ui, &at(&["state", "proposal", "text"]))?,
        "Unbound"
    );
    let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
    let target = ui
        .find(&session, &at(&["line", "target"]))?
        .ok_or("target")?;
    let d = Driver::new(&mut ui);
    let control = d.exposed_part(&target, "control")?;
    assert_eq!(
        d.semantics(&control)?.name.as_deref(),
        Some("Target of lfo-1.out")
    );
    // The name match is a proposal the user confirms.
    let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
    let suggest = ui
        .find(&session, &at(&["state", "proposal", "suggest", "button"]))?
        .ok_or("suggestion")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&suggest)?.name.as_deref(),
        Some("Use LFO 1 › Out")
    );
    Driver::new(&mut ui).click(&suggest)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(unapplied()?, 1);
    assert_eq!(status(&mut ui)?, "Compiles · 1 parameter · 1 reference");
    let apply = ui
        .find(&session, &["editor", "actions", "apply-help", "apply"])?
        .ok_or("apply")?;
    Driver::new(&mut ui).click(&apply)?;
    Driver::new(&mut ui).settle()?;
    let feedback = ui.find_descendant(&root, "feedback")?.ok_or("feedback")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&feedback)?.name.as_deref(),
        Some("Applied.")
    );
    assert_eq!(unapplied()?, 0);
    // The editor reads the Script again: the document holds the source
    // and the binding, and the card the new parameter.
    assert_eq!(status(&mut ui)?, "Compiles · 1 parameter · 1 reference");
    assert_eq!(chosen(&mut ui, &at(&["line", "target"]))?, "LFO 1 › Out");
    assert_eq!(selected(&ui).as_deref(), Some(script.as_str()));
    // Every name on the Script's card.
    let card = ui.find_descendant(&root, &script)?.ok_or("Script card")?;
    let mut on_card = Vec::new();
    let mut open = vec![card];
    while let Some(widget) = open.pop() {
        open.extend(ui.children(&widget)?);
        // A widget without semantics, such as a layout, names nothing.
        if let Ok(pert_ui::testing::Semantics {
            name: Some(name), ..
        }) = Driver::new(&mut ui).semantics(&widget)
        {
            on_card.push(name);
        }
    }
    assert!(on_card.iter().any(|n| n == "Rate"), "{on_card:?}");
    assert!(!on_card.iter().any(|n| n == "Depth"), "{on_card:?}");

    // A source that does not compile may be applied, with a warning, and
    // Revert reads the document again.
    let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
    let source = ui
        .find(&session, &["editor", "script-scroll", "content", "source"])?
        .ok_or("source")?;
    let mut d = Driver::new(&mut ui);
    d.click(&source)?;
    d.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    d.type_text("out1 = ")?;
    d.settle()?;
    let revert = ui
        .find(&session, &["editor", "actions", "revert-help", "revert"])?
        .ok_or("revert")?;
    Driver::new(&mut ui).click(&revert)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(status(&mut ui)?, "Compiles · 1 parameter · 1 reference");
    let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
    let source = ui
        .find(&session, &["editor", "script-scroll", "content", "source"])?
        .ok_or("source")?;
    let mut d = Driver::new(&mut ui);
    d.click(&source)?;
    d.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    d.type_text("out1 = ")?;
    d.settle()?;
    let apply = ui
        .find(&session, &["editor", "actions", "apply-help", "apply"])?
        .ok_or("apply")?;
    Driver::new(&mut ui).click(&apply)?;
    Driver::new(&mut ui).settle()?;
    let feedback = ui.find_descendant(&root, "feedback")?.ok_or("feedback")?;
    let said = Driver::new(&mut ui)
        .semantics(&feedback)?
        .name
        .unwrap_or_default();
    assert!(
        said.starts_with("Applied. The source does not compile"),
        "{said}"
    );
    assert!(status(&mut ui)?.starts_with("Line 1, column"));
    // The binding stays with the Script while its source does not compile.
    assert_eq!(chosen(&mut ui, &at(&["line", "target"]))?, "LFO 1 › Out");

    // An unrelated edit and its undo preserve the compile warning.
    add(&mut ui, "Filter")?;
    let focus = global_tools::stripe(&ui, &root)?;
    ui.focus(&focus)?;
    let mut driver = Driver::new(&mut ui);
    driver.chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    driver.settle()?;
    assert_eq!(
        driver.semantics(&feedback)?.name.as_deref(),
        Some(said.as_str())
    );
    // Undoing Apply leaves the private draft intact and warns about it.
    driver.chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    driver.settle()?;
    assert!(
        driver
            .semantics(&feedback)?
            .name
            .unwrap_or_default()
            .starts_with("Script changed.")
    );
    assert_eq!(unapplied()?, 1, "the project no longer holds the text");
    // The first Apply and the Script itself can be undone too.
    for _ in 0..2 {
        driver.chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
        driver.settle()?;
        assert_eq!(unapplied()?, 1);
    }
    for _ in 0..2 {
        let redo = pert_ui::KeyChord::primary('z').shifted();
        driver.chord(redo, KeyCode::KeyZ)?;
        driver.settle()?;
    }
    assert!(status(&mut ui)?.starts_with("Line 1, column"));

    // Another Script waits for the text, and opens without the first one's outcome.
    add(&mut ui, "Script")?;
    let other = selected(&ui).ok_or("second Script")?;
    assert_ne!(other, script);
    let card = ui.find_descendant(&root, &other)?.ok_or("second card")?;
    // Wide enough that the open editor panel does not cover the card.
    ui.set_viewport(Viewport::new(2600., 1000., 1.)?)?;
    Driver::new(&mut ui).settle()?;
    let edit = ui.find_descendant(&card, "edit-script")?.ok_or("edit")?;
    Driver::new(&mut ui).click(&edit)?;
    Driver::new(&mut ui).settle()?;
    let heading = ["editor", "script-scroll", "content", "heading"];
    assert!(named(&mut ui, &heading)?.starts_with("Source of Script 1 "));
    let session = ui.find_descendant(&root, "session")?.ok_or("session")?;
    let revert = ui
        .find(&session, &["editor", "actions", "revert-help", "revert"])?
        .ok_or("revert")?;
    Driver::new(&mut ui).click(&revert)?;
    Driver::new(&mut ui).settle()?;
    Driver::new(&mut ui).click(&edit)?;
    Driver::new(&mut ui).settle()?;
    let feedback = ui.find_descendant(&root, "feedback")?.ok_or("feedback")?;
    let said = Driver::new(&mut ui)
        .semantics(&feedback)?
        .name
        .unwrap_or_default();
    assert_eq!(
        named(&mut ui, &heading)?,
        "Source of Script 2 · Ctrl+Space for suggestions"
    );
    assert_eq!(said, "");
    Ok(())
}

#[test]
fn stockholm_cards_contain_their_rows_and_ports() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let song = crate::song::Song::open().map_err(|e| e as Box<dyn std::error::Error>)?;
    let snapshot = song.core.snapshot();
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let tree = ui
        .find_descendant(&root, "instrument-tree")?
        .ok_or("missing instrument tree")?;
    let canvas = ui
        .find_descendant(&root, "canvas")?
        .ok_or("missing canvas")?;
    let mut checked = 0;
    for instrument in &snapshot.document().data().instruments {
        let key = format!("instrument-{}", instrument.id.as_u64());
        let row = ui.find(&tree, &[&key])?.ok_or("missing instrument")?;
        ui.reveal(&row)?;
        Driver::new(&mut ui).settle()?;
        Driver::new(&mut ui).click(&row)?;
        let patch = ui.find_descendant(&canvas, &key)?.ok_or("missing patch")?;
        for card in ui.children(&patch)? {
            let frame = ui.bounds(&card)?.ok_or("missing card bounds")?;
            let footer = ui.find(&card, &["footer"])?.ok_or("missing footer")?;
            let footer = ui.bounds(&footer)?.ok_or("missing footer bounds")?;
            let body = ui.find(&card, &["content"])?.ok_or("missing controls")?;
            // Keep subpixel tolerance at the card and footer edges.
            let content = Rect::new(
                frame.x() - 0.01,
                frame.y() - 0.01,
                frame.width() + 0.02,
                footer.y() - frame.y() + 0.02,
            )?;
            for row in ui.children(&body)? {
                let r = ui.bounds(&row)?.ok_or("missing row bounds")?;
                assert!(
                    content.contains_rect(r),
                    "{} row {}",
                    ui.key(&card)?,
                    ui.key(&row)?
                );
            }
            for child in ui.children(&card)? {
                let key = ui.key(&child)?;
                if key.starts_with("input-") || key.starts_with("output-") {
                    let port = ui.bounds(&child)?.ok_or("missing port bounds")?;
                    assert!(port.y() + port.height() <= footer.y());
                }
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 70);
    Ok(())
}

#[test]
fn stockholm_switches_both_views_and_keeps_filter_edits() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let song = crate::song::Song::open().map_err(|e| e as Box<dyn std::error::Error>)?;
    let snapshot = song.core.snapshot();
    let instruments = &snapshot.document().data().instruments;
    let key = |name: &str| {
        instruments
            .iter()
            .find(|i| i.name == name)
            .map(|i| format!("instrument-{}", i.id.as_u64()))
            .ok_or("missing instrument")
    };
    let bass = key("Carpenter Pulse Bass")?;
    let strings = key("Carpenter Strings")?;
    let bass_instrument = instruments
        .iter()
        .find(|i| i.name == "Carpenter Pulse Bass")
        .ok_or("bass")?;
    let oscillator_keys = bass_instrument
        .patch
        .graph
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.definition,
                perty_project::graph::NodeDefinition::Oscillator(_)
            )
        })
        .map(|n| format!("node-{}", n.id.as_u64()))
        .collect::<Vec<_>>();
    let [first, second] = oscillator_keys.as_slice() else {
        return Err("expected two oscillators".into());
    };
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let tree = ui
        .find_descendant(&root, "instrument-tree")?
        .ok_or("instruments")?;
    let canvas = ui.find_descendant(&root, "canvas")?.ok_or("canvas")?;
    let modules = ui.find_descendant(&root, "module-tree")?.ok_or("modules")?;
    let target = ui.find_descendant(&canvas, &bass)?.ok_or("bass canvas")?;
    let cutoff = within(&ui, &target, "cutoff", "value")?.ok_or("cutoff")?;
    let mut driver = Driver::new(&mut ui);
    driver.click(&cutoff)?;
    driver.type_text("812")?;
    driver.key(KeyCode::Enter)?;
    let second_row = format!("module-{second}");
    let row = ui.find(&modules, &[&second_row])?.ok_or("oscillator row")?;
    Driver::new(&mut ui).click(&row)?;
    Driver::new(&mut ui).settle()?;
    let waveform = ui
        .find_descendant(&root, &format!("inspect-{second_row}/parameters/waveform"))?
        .ok_or("inspector waveform")?;
    let anchor = ui
        .find_descendant(&waveform, "select")?
        .ok_or("inspector selector anchor")?;
    ui.reveal(&anchor)?;
    Driver::new(&mut ui).settle()?;
    let mut driver = Driver::new(&mut ui);
    driver.click(&anchor)?;
    driver.key(KeyCode::ArrowDown)?;
    driver.key(KeyCode::Enter)?;
    let osc = ui.find(&target, &[second])?.ok_or("second oscillator")?;
    let shapes = ui
        .find_descendant(&osc, "waveform-editor")?
        .ok_or("canvas waveform editor")?;
    let wave = ui
        .find_descendant(&shapes, "editor")?
        .ok_or("canvas waveform")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&wave)?.value,
        Some(pert_ui::SemanticValue::Text("Triangle".into()))
    );
    for (field, text) in [("frequency", "512.5"), ("pulse_width", "37.5")] {
        let inspector_editor = ui
            .find_descendant(
                &ui.find_descendant(&root, &format!("inspect-{second_row}/parameters/{field}"))?
                    .ok_or("numeric inspector row")?,
                "value",
            )?
            .ok_or("numeric inspector editor")?;
        ui.reveal(&inspector_editor)?;
        Driver::new(&mut ui).settle()?;
        let mut driver = Driver::new(&mut ui);
        driver.click(&inspector_editor)?;
        driver.type_text(text)?;
        driver.key(KeyCode::Enter)?;
        let canvas_editor = within(&ui, &osc, field, "value")?.ok_or("numeric canvas editor")?;
        assert_eq!(
            Driver::new(&mut ui).semantics(&canvas_editor)?.value,
            Some(pert_ui::SemanticValue::Text(text.into()))
        );
    }
    for (instrument, nodes) in [(&strings, 12), (&bass, 8)] {
        let row = ui
            .find(&tree, &[instrument.as_str()])?
            .ok_or("instrument row")?;
        ui.reveal(&row)?;
        Driver::new(&mut ui).settle()?;
        Driver::new(&mut ui).click(&row)?;
        let patch = ui
            .find_descendant(&canvas, instrument)?
            .ok_or("selected patch")?;
        assert_eq!(ui.children(&patch)?.len(), nodes);
        let heading = ui.find_descendant(&root, "instrument")?.ok_or("heading")?;
        let text = Driver::new(&mut ui)
            .semantics(&heading)?
            .name
            .ok_or("heading text")?;
        assert!(text.ends_with(if instrument == &strings {
            "Carpenter Strings"
        } else {
            "Carpenter Pulse Bass"
        }));
        ui.focus(&modules)?;
        Driver::new(&mut ui).key(KeyCode::End)?;
        let last = ui.children(&patch)?.last().cloned().ok_or("last module")?;
        let key = format!("module-{}", ui.key(&last)?);
        assert!(ui.find(&modules, &[&key])?.is_some(), "{key}");
    }
    for (key, expected) in [(first, "Pulse"), (second, "Triangle")] {
        let osc = ui.find(&target, &[key])?.ok_or("oscillator")?;
        let shapes = ui
            .find_descendant(&osc, "waveform-editor")?
            .ok_or("waveform editor")?;
        let wave = ui.find_descendant(&shapes, "editor")?.ok_or("waveform")?;
        assert_eq!(
            Driver::new(&mut ui).semantics(&wave)?.value,
            Some(pert_ui::SemanticValue::Text(expected.into()))
        );
    }
    assert!(matches!(
        Driver::new(&mut ui).semantics(&cutoff)?.value,
        Some(pert_ui::SemanticValue::Text(value)) if value=="812"
    ));
    Ok(())
}

#[test]
fn stockholm_mounts_without_validation_issues_and_scales_module_rows_with_density() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let root = mount(&mut ui)?;
    Driver::new(&mut ui).settle()?;
    assert!(
        ui.validation_report().issues.is_empty(),
        "{:?}",
        ui.validation_report().issues
    );
    let modules = ui.find_descendant(&root, "module-tree")?.ok_or("modules")?;
    for density in [
        pert_ui::Density::Compact,
        pert_ui::Density::Standard,
        pert_ui::Density::Comfortable,
    ] {
        ui.theme().set_density(density)?;
        Driver::new(&mut ui).settle()?;
        assert!(
            ui.validation_report().issues.is_empty(),
            "{density:?}: {:?}",
            ui.validation_report().issues
        );
        let expected = ui
            .theme()
            .metrics(density)?
            .metric(MetricRole::ControlHeight);
        let row = ui
            .children(&modules)?
            .into_iter()
            .next()
            .ok_or("module list row")?;
        let height = ui.bounds(&row)?.ok_or("row bounds")?.height();
        assert!(
            (height - expected).abs() < 0.01,
            "{density:?}: got {height}, expected {expected}"
        );
    }
    Ok(())
}

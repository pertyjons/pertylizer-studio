use super::*;

/// Each kind of control writes the document, and its twin in the tree follows.
#[test]
fn cards_edit_the_document_and_the_tree_follows() -> Result<(), Error> {
    let mut edited = BTreeSet::new();
    for (variant, configuration) in cases() {
        if variant == "sampler" {
            continue;
        }
        let (song, node) = document(variant, &configuration)?;
        let described = field::read(ParameterOwner::Native(&node.definition))?;
        let mut mounted = mount(&song, &node)?;
        let before = song.borrow().parameters(node.id)?;
        let mut changed = Vec::new();
        let plan = plan::plan(&described);
        let closed: Vec<_> = plan
            .sections
            .iter()
            .filter(|section| !section.open())
            .map(|section| section.place)
            .collect();
        // A field an editor draws is edited there; its tree row still is a field.
        let editors = super::super::editor::registered(variant);
        let drawn = |key: &str| !editors.iter().any(|editor| (editor.hides)(key));
        for field in described
            .iter()
            .filter(|f| f.cell().is_none() && !closed.contains(&f.place) && drawn(f.key()))
        {
            let key = field.key();
            let kind = match &field.kind {
                Kind::Dial(travel) if !edited.contains(&(variant, 0)) => {
                    let end = if field.value.as_f64() == Some(f64::from(travel.minimum)) {
                        travel.maximum
                    } else {
                        travel.minimum
                    };
                    let text = field.readout.exact(end);
                    mounted.enter("content", key, &text)?;
                    assert_eq!(
                        mounted.text("tree", key)?,
                        Some(SemanticValue::Text(text)),
                        "{variant} {key}"
                    );
                    0
                }
                Kind::Step { minimum, maximum } if !edited.contains(&(variant, 1)) => {
                    let end = if field.value.as_i64() == Some(*minimum) {
                        maximum
                    } else {
                        minimum
                    };
                    mounted.enter("content", key, &end.to_string())?;
                    assert_eq!(
                        mounted.text("tree", key)?,
                        Some(SemanticValue::Text(end.to_string())),
                        "{variant} {key}"
                    );
                    1
                }
                Kind::Switch if !edited.contains(&(variant, 2)) => {
                    let toggle = mounted.part("content", key, "toggle")?;
                    Driver::new(&mut mounted.ui)
                        .click(&toggle)
                        .map_err(|e| e.to_string())?;
                    Driver::new(&mut mounted.ui)
                        .settle()
                        .map_err(|e| e.to_string())?;
                    2
                }
                _ => continue,
            };
            edited.insert((variant, kind));
            changed.push(field.path.clone());
            assert_ne!(
                read_back(&song, &node, &field.path)?,
                field.value,
                "{variant} {key}"
            );
        }
        // Every untouched sibling keeps its value.
        let after = song.borrow().parameters(node.id)?;
        for (old, new) in before
            .as_array()
            .into_iter()
            .flatten()
            .zip(after.as_array().into_iter().flatten())
        {
            if !changed.iter().any(|path| new["path"] == path.as_str()) {
                assert_eq!(
                    old["native_value"], new["native_value"],
                    "{variant} {}",
                    new["path"]
                );
            }
        }
    }
    let variants = |kind| edited.iter().filter(|(_, k)| *k == kind).count();
    assert!(
        variants(0) > 60 && variants(1) >= 8 && variants(2) >= 15,
        "{} {} {}",
        variants(0),
        variants(1),
        variants(2)
    );
    Ok(())
}

/// A normalized selector has a list of settings and exact entry on one field.
#[test]
fn two_controls_on_one_field_stay_together() -> Result<(), Error> {
    let (song, node) = document("vocoder", &configuration("vocoder")?)?;
    let mut mounted = mount(&song, &node)?;
    mounted.enter("tree", "order", "100")?;
    assert_eq!(read_back(&song, &node, "/order")?, 1.0);
    let anchor = mounted.part("content", "order", "select")?;
    let shown = Driver::new(&mut mounted.ui)
        .semantics(&anchor)
        .map_err(|e| e.to_string())?
        .value;
    assert!(
        matches!(&shown, Some(SemanticValue::Choice { label: Some(label), .. }) if label == "32"),
        "{shown:?}"
    );
    // A value between the settings is shown as itself.
    mounted.enter("tree", "order", "51.25")?;
    assert_eq!(read_back(&song, &node, "/order")?, 0.5125);
    let shown = Driver::new(&mut mounted.ui)
        .semantics(&anchor)
        .map_err(|e| e.to_string())?
        .value;
    assert!(
        matches!(&shown, Some(SemanticValue::Choice { label: Some(label), .. }) if label == "0.5125"),
        "{shown:?}"
    );
    // Values the field has left do not pile up. A switch holds the value
    // shown and the one arriving, so one left value may linger.
    let offered = |mounted: &mut Mounted| -> Result<usize, Error> {
        match Driver::new(&mut mounted.ui)
            .semantics(&anchor)
            .map_err(|e| e.to_string())?
            .value
        {
            Some(SemanticValue::Choice { count, .. }) => Ok(count),
            other => Err(format!("{other:?}").into()),
        }
    };
    let count = offered(&mut mounted)?;
    for typed in ["60.5", "70.25", "80.75"] {
        mounted.enter("tree", "order", typed)?;
        assert!(offered(&mut mounted)? <= count + 1, "{typed}");
    }
    Ok(())
}

#[test]
fn controls_follow_edits_made_elsewhere_without_being_rebuilt() -> Result<(), Error> {
    let (song, node) = document("lfo", &configuration("lfo")?)?;
    let mut mounted = mount(&song, &node)?;
    let value = mounted.part("content", "rate", "value")?;
    let expected = song.borrow().core.snapshot().revision().expected();
    song.borrow_mut()
        .write_field_json(expected, node.id, "/rate", "128.0")?;
    follow_node(&song, node.id)?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert_eq!(mounted.part("content", "rate", "value")?, value);
    for side in ["content", "tree"] {
        assert_eq!(
            mounted.text(side, "rate")?,
            Some(SemanticValue::Text("128".into()))
        );
    }
    Ok(())
}

#[test]
fn a_refused_proposal_keeps_the_value_and_reports_why() -> Result<(), Error> {
    let (song, node) = document("filter", &configuration("filter")?)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(200., 60., 1.)?)?;
    let status = ui.signal(String::new());
    let target = Target {
        owner: song.clone(),
        node: node.id,
        path: "/cutoff".into(),
        status: status.clone(),
        mixer: None,
    };
    let initial: f32 = serde_json::from_value(read_back(&song, &node, "/cutoff")?)?;
    // A deliberately wider control reaches the document's own refusal.
    let spec = pert_ui::parameter::ParameterSpec::new("Cutoff", -10.0, 20000.0, 1000.0)?;
    let mut live = Live::default();
    let bound = bind(&mut ui, &target, "", spec, initial, &mut live)?;
    let field = ui.mount_tree(Element::new(
        "knob",
        pert_ui_extras::Knob::new(bound.parameter.clone()),
    ))?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    for (proposal, expected, refused) in [(-1.0, initial, true), (505.0, 505.0, false)] {
        let revision = bound.parameter.snapshot().get()?.revision;
        let edit = ui.try_event(&field, |cx| bound.parameter.begin_edit(cx, revision))??;
        let _submission = edit.commit(proposal)?;
        drop(edit);
        Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
        assert_eq!(bound.parameter.snapshot().get()?.base, expected);
        assert_eq!(
            read_back(&song, &node, "/cutoff")?.as_f64(),
            Some(f64::from(expected))
        );
        assert_eq!(!status.get()?.is_empty(), refused);
    }
    Ok(())
}

#[test]
fn authored_text_reaches_the_card_the_tree_and_the_dropdown() -> Result<(), Error> {
    use perty_project::authoring::presentation;
    for (variant, configuration) in cases() {
        let module = presentation::module(variant).ok_or("presentation")?;
        for field in fields(variant, &configuration)? {
            let placed = module.field(&field.path).ok_or("text")?;
            assert!(
                field.label.starts_with(placed.text.label),
                "{variant}{}",
                field.path
            );
            assert_eq!(field.caption, placed.text.caption);
            assert!(
                field.help.contains(placed.text.description),
                "{variant}{}",
                field.path
            );
            assert_eq!(field.place.title, module.groups[placed.group].title);
        }
    }
    let (song, node) = document("lfo", &configuration("lfo")?)?;
    let mut mounted = mount(&song, &node)?;
    let cycle = mounted
        .ui
        .find_descendant(&mounted.root, "cycle-source")?
        .ok_or("cycle")?;
    let toggle = mounted.part("content", "tempo_sync", "toggle")?;
    let rate = read_back(&song, &node, "/rate")?;
    let division = read_back(&song, &node, "/sync_division")?;
    for _ in 0..2 {
        let synced = read_back(&song, &node, "/tempo_sync")?
            .as_bool()
            .ok_or("tempo sync")?;
        let expected = if synced {
            "Authored cycle: Div"
        } else {
            "Authored cycle: Rate"
        };
        let mut driver = Driver::new(&mut mounted.ui);
        assert_eq!(
            driver
                .semantics(&cycle)
                .map_err(|e| e.to_string())?
                .name
                .as_deref(),
            Some(expected)
        );
        driver.click(&toggle).map_err(|e| e.to_string())?;
        driver.settle().map_err(|e| e.to_string())?;
        assert_eq!(read_back(&song, &node, "/tempo_sync")?, !synced);
        assert_eq!(read_back(&song, &node, "/rate")?, rate);
        assert_eq!(read_back(&song, &node, "/sync_division")?, division);
    }
    Ok(())
}

#[test]
fn dragging_a_dial_commits_and_escape_abandons_a_draft() -> Result<(), Error> {
    let (song, node) = document("filter", &configuration("filter")?)?;
    let mut mounted = mount(&song, &node)?;
    let before = read_back(&song, &node, "/cutoff")?;
    let knob = mounted.part("content", "cutoff", "knob")?;
    let bounds = mounted.ui.bounds(&knob)?.ok_or("knob bounds")?;
    let start = bounds.center();
    let end = start.offset(0., -12.)?;
    Driver::new(&mut mounted.ui)
        .drag(start, end)
        .map_err(|e| e.to_string())?;
    let dragged = read_back(&song, &node, "/cutoff")?;
    assert!(dragged.as_f64() > before.as_f64(), "{before} {dragged}");
    let value = mounted.part("tree", "cutoff", "value")?;
    mounted
        .ui
        .text_command(&value, pert_ui::TextCommand::BeginEdit)?;
    let mut driver = Driver::new(&mut mounted.ui);
    driver.settle().map_err(|e| e.to_string())?;
    driver.type_text("1777").map_err(|e| e.to_string())?;
    driver.key(KeyCode::Escape).map_err(|e| e.to_string())?;
    assert_eq!(read_back(&song, &node, "/cutoff")?, dragged);
    // Beyond the dial's travel the typed value is kept, not clamped.
    mounted.enter("tree", "cutoff", "10")?;
    assert_eq!(read_back(&song, &node, "/cutoff")?, 10.0);
    assert_eq!(
        mounted.text("content", "cutoff")?,
        Some(SemanticValue::Text("10".into()))
    );
    mounted.enter("content", "cutoff", "-1")?;
    Driver::new(&mut mounted.ui)
        .key(KeyCode::Escape)
        .map_err(|e| e.to_string())?;
    assert_eq!(read_back(&song, &node, "/cutoff")?, 10.0);
    mounted.enter("tree", "cutoff", "50000")?;
    assert_eq!(read_back(&song, &node, "/cutoff")?, 50000.0);
    Ok(())
}

/// A cable into an input that modulates a stepped field links from the
/// stepper, as it does from a dial.
#[test]
fn a_connected_register_input_links_from_its_stepper() -> Result<(), Error> {
    let (_, sid) = cases()
        .into_iter()
        .find(|(variant, _)| *variant == "sid_oscillator")
        .ok_or("sid case")?;
    let mut project = Song::fixture()?;
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    let node = graph["nodes"][0]["id"].clone();
    graph["nodes"][0]["definition"] = json!({ "sid_oscillator": sid });
    let envelope = graph["nodes"]
        .as_array()
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|n| n["definition"].get("envelope").is_some())
        })
        .ok_or("envelope")?["id"]
        .clone();
    graph["edges"]
        .as_array_mut()
        .ok_or("edges")?
        .push(json!({"id": "90", "from": {"node": envelope, "port": "out"}, "to": {"node": node, "port": "fm"}}));
    project["allocation"]["high_water"] = json!("100");
    let candidate: ProjectCandidate = serde_json::from_str(&project.to_string())?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1800., 1100., 1.)?)?;
    let root = crate::app::mount_workspace(&mut ui, Song::of(candidate)?)?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    let card = ui
        .find_descendant(&root, &format!("node-{}", node.as_str().ok_or("id")?))?
        .ok_or("sid card")?;
    let linked = |ui: &Runtime, field: &str| -> Result<bool, Error> {
        let field = ui.find_descendant(&card, field)?.ok_or("field")?;
        Ok(ui.find_descendant(&field, "port-links")?.is_some())
    };
    assert!(linked(&ui, "freq_reg")?);
    assert!(!linked(&ui, "pw_reg")?);
    Ok(())
}

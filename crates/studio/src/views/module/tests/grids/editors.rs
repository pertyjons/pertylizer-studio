use super::*;

#[test]
fn drawing_steps_is_one_edit_and_preserves_untouched_levels() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snap = owner.borrow().core.snapshot();
    let node = snap.document().data().note_graphs[0]
        .nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::StepLfo { .. }))
        .ok_or("steps")?;
    let mut m = mount_spec(
        &owner,
        ModuleSpec::grid(node.id, GridSource::Note(&node.config))?,
    )?;
    let plot = m.ui.find_descendant(&m.root, "step-plot")?.ok_or("plot")?;
    let r = m.ui.bounds(&plot)?.ok_or("plot bounds")?;
    let start = pert_ui::Point::new(r.x() + 12., r.y() + r.height() - 6.)?;
    let end = pert_ui::Point::new(r.center().x() + 1., r.y() + 5.)?;
    // Shift starts from the first level at 1. Movement past the top is discarded.
    let first = pert_ui::Point::new(start.x(), r.center().y())?;
    m.ui.native_modifiers(pert_ui::Modifiers {
        shift: true,
        ..Default::default()
    })?;
    pointer(&mut m.ui, first, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut m.ui, first.offset(0., -100.)?, PointerKind::Move)?;
    pointer(
        &mut m.ui,
        first.offset(0., -80.)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    m.ui.native_modifiers(pert_ui::Modifiers::default())?;
    let level = owner.borrow().module_values(node.id)?["/steps"][0]
        .as_f64()
        .ok_or("level")?;
    assert!((0.96..0.99).contains(&level), "{level}");
    let before = revision(&owner);
    pointer(&mut m.ui, start, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut m.ui, end, PointerKind::Move)?;
    assert_eq!(revision(&owner), before);
    Driver::new(&mut m.ui).key(KeyCode::Escape)?;
    pointer(&mut m.ui, end, PointerKind::Release(PointerButton::Primary))?;
    assert_eq!(revision(&owner), before);
    pointer(&mut m.ui, start, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut m.ui, end, PointerKind::Move)?;
    pointer(&mut m.ui, end, PointerKind::Release(PointerButton::Primary))?;
    assert_eq!(revision(&owner), before + 1);
    assert_eq!(
        owner.borrow().module_values(node.id)?["/steps"],
        json!([0.0, 1.0, 1.0, 0.25])
    );
    let append = m.part("content", "steps-editor", "append")?;
    Driver::new(&mut m.ui).click(&append)?;
    assert_eq!(
        owner.borrow().module_values(node.id)?["/steps"],
        json!([0.0, 1.0, 1.0, 0.25, 0.0])
    );
    let long = vec!["0.5"; 65].join(", ");
    let sequence = m.part("content", "steps-editor", "sequence")?;
    m.enter_value(&sequence, &long)?;
    assert_eq!(
        owner.borrow().module_values(node.id)?["/steps"],
        json!(vec![0.5; 65])
    );
    assert!(m.ui.find_descendant(&m.root, "step-plot")?.is_none());
    let seq = m.part("content", "steps-editor", "sequence")?;
    m.ui.text_command(&seq, pert_ui::TextCommand::BeginEdit)?;
    let mut driver = Driver::new(&mut m.ui);
    driver.settle()?;
    driver.key(KeyCode::Backspace)?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert_eq!(owner.borrow().module_values(node.id)?["/steps"], json!([]));
    let append = m.part("content", "steps-editor", "append")?;
    Driver::new(&mut m.ui).click(&append)?;
    assert!(m.ui.find_descendant(&m.root, "step-plot")?.is_some());
    Ok(())
}

#[test]
fn presets_commit_related_fields_together() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snap = owner.borrow().core.snapshot();
    for node in &snap.document().data().note_graphs[0].nodes {
        let (key, menu) = match node.config {
            NoteGridConfig::Chord { .. } => ("intervals-editor", "preset"),
            NoteGridConfig::Arpeggiator(_) => ("custom-editor", "preset"),
            NoteGridConfig::ScaleQuantize { .. } => ("mask-editor", "scale-preset"),
            _ => continue,
        };
        let mut m = mount_spec(
            &owner,
            ModuleSpec::grid(node.id, GridSource::Note(&node.config))?,
        )?;
        if key == "intervals-editor" {
            let last = m.part("content", key, "offset-7")?;
            m.enter_value(&last, "-12")?;
        }
        let menu = m.part("content", key, menu)?;
        let before = revision(&owner);
        let mut d = Driver::new(&mut m.ui);
        d.click(&menu)?;
        for k in [KeyCode::Home, KeyCode::ArrowDown, KeyCode::Enter] {
            d.key(k)?;
        }
        d.settle()?;
        assert_eq!(revision(&owner), before + 1, "{key}");
        let values = owner.borrow().module_values(node.id)?;
        match node.config {
            NoteGridConfig::Chord { .. } => {
                assert_eq!(values["/intervals"], json!([0, 3, 7, 0, 0, 0, 0, -12]));
                assert_eq!(values["/selection"], json!({"prefix":3}));
            }
            NoteGridConfig::Arpeggiator(_) => {
                assert_eq!(values["/mode"], json!("custom"));
                assert_eq!(values["/custom"], json!([0, 3, 7, 12]));
            }
            _ => assert_eq!(values["/mask"], json!(1453)),
        }
    }
    Ok(())
}

#[test]
fn tree_keeps_structured_controls_compact_and_units_visible() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snap = owner.borrow().core.snapshot();
    for node in &snap.document().data().note_graphs[0].nodes {
        let spec = ModuleSpec::grid(node.id, GridSource::Note(&node.config))?;
        let key = match node.config {
            NoteGridConfig::Delay { .. } => "delay",
            NoteGridConfig::NoteLfo { .. } => "period",
            NoteGridConfig::Chord { .. } => "intervals",
            NoteGridConfig::StepLfo { .. } => "steps",
            NoteGridConfig::Arpeggiator(_) => "rate",
            NoteGridConfig::Script { .. } => "source",
            _ => continue,
        };
        if matches!(key, "period" | "delay") {
            let fields = spec.groups[0].fields.as_ref().map_err(|e| e.to_string())?;
            let field = fields.iter().find(|f| f.key() == key).ok_or("timing")?;
            assert!(field.shown(&field.value).ends_with("ticks"));
        }
        let m = mount_spec(&owner, spec)?;
        if matches!(key, "period" | "delay") {
            m.part("tree", key, "unit")?;
        } else {
            let entry = m.part("tree", key, "grid-entry")?;
            if key == "rate" {
                m.part("tree", key, "division")?;
                m.part("tree", key, "rate-row")?;
            }
            for invalid in ["bank", "note-source", "rate-controls"] {
                assert!(m.ui.find_descendant(&entry, invalid)?.is_none());
            }
        }
    }
    Ok(())
}

#[test]
fn tree_rate_switches_between_units_and_divisions() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snap = owner.borrow().core.snapshot();
    let node = snap.document().data().note_graphs[0]
        .nodes
        .iter()
        .find(|node| matches!(node.config, NoteGridConfig::Arpeggiator(_)))
        .ok_or("arpeggiator")?;
    let mut m = mount_spec(
        &owner,
        ModuleSpec::grid(node.id, GridSource::Note(&node.config))?,
    )?;
    for (index, expected) in [
        (12, json!({"ticks":240})),
        (13, json!({"milli_hertz":1000})),
        (3, json!("eighth")),
    ] {
        let menu = m.part("tree", "rate", "division")?;
        let mut driver = Driver::new(&mut m.ui);
        let trigger = driver.exposed_part(&menu, "trigger")?;
        driver.click(&trigger)?;
        driver.key(KeyCode::Home)?;
        for _ in 0..index {
            driver.key(KeyCode::ArrowDown)?;
        }
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert_eq!(owner.borrow().module_values(node.id)?["/rate"], expected);
    }
    Ok(())
}

#[test]
fn script_draft_survives_rebuild_and_rejects_repeated_conflicts() -> Result<(), Error> {
    let owner = Rc::new(RefCell::new(song()?));
    let snapshot = owner.borrow().core.snapshot();
    let nodes = &snapshot.document().data().note_graphs[0].nodes;
    let id = nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::Script { .. }))
        .ok_or("script")?
        .id;
    let other = nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::NoteLfo { .. }))
        .ok_or("lfo")?
        .id;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1000., 1500., 1.)?)?;
    let mut live = Live::default();
    let mut mount = |ui: &mut Runtime| -> Result<Element, Error> {
        let snap = owner.borrow().core.snapshot();
        let spec = ModuleSpec::grid(
            id,
            GridSource::find(snap.document().data(), id).ok_or("script")?,
        )?;
        Ok(panel(
            ui,
            &owner,
            spec,
            "Script",
            Links::default(),
            None,
            &mut live,
        )?
        .content)
    };
    let card = mount(&mut ui)?;
    let root = ui.mount_tree(Container::new(card).key("host"))?;
    Driver::new(&mut ui).settle()?;
    let type_source = |ui: &mut Runtime, text: &str| -> Result<(), Error> {
        let field = ui.find_descendant(&root, "note-source")?.ok_or("source")?;
        ui.focus(&field)?;
        let mut d = Driver::new(ui);
        d.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
        d.type_text(text)?;
        Ok(())
    };
    let click = |ui: &mut Runtime, key: &str| -> Result<(), Error> {
        let button = ui.find_descendant(&root, key)?.ok_or("action")?;
        Driver::new(ui).click(&button)?;
        Ok(())
    };
    type_source(&mut ui, "out.pitch = 64")?;
    owner.borrow_mut().write_module_field(
        snapshot.revision().expected(),
        other,
        "/period",
        "24",
    )?;
    ui.reconcile_children(&root, Vec::new())?;
    let card = mount(&mut ui)?;
    ui.reconcile_children(&root, vec![card])?;
    Driver::new(&mut ui).settle()?;
    click(&mut ui, "apply-source")?;
    assert_eq!(
        owner.borrow().module_values(id)?["/source"],
        json!("out.pitch = 64")
    );
    type_source(&mut ui, "out.pitch = 65")?;
    let expected = owner.borrow().core.snapshot().revision().expected();
    owner
        .borrow_mut()
        .write_module_field(expected, id, "/source", r#""out.pitch = 66""#)?;
    follow_node(&owner, id)?;
    Driver::new(&mut ui).settle()?;
    for _ in 0..2 {
        click(&mut ui, "apply-source")?;
        assert_eq!(
            owner.borrow().module_values(id)?["/source"],
            json!("out.pitch = 66")
        );
    }
    // Returning to the original draft base is still a conflict with the document.
    type_source(&mut ui, "out.pitch = 64")?;
    ui.reconcile_children(&root, Vec::new())?;
    let card = mount(&mut ui)?;
    ui.reconcile_children(&root, vec![card])?;
    Driver::new(&mut ui).settle()?;
    click(&mut ui, "apply-source")?;
    let diagnostic = ui
        .find_descendant(&root, "field-diagnostic")?
        .ok_or("diagnostic")?;
    assert!(ui.bounds(&diagnostic)?.is_some_and(|r| r.height() > 0.));
    assert_eq!(
        owner.borrow().module_values(id)?["/source"],
        json!("out.pitch = 66")
    );
    click(&mut ui, "reload-source")?;
    type_source(&mut ui, "out.pitch = 67")?;
    click(&mut ui, "apply-source")?;
    assert_eq!(
        owner.borrow().module_values(id)?["/source"],
        json!("out.pitch = 67")
    );
    Ok(())
}

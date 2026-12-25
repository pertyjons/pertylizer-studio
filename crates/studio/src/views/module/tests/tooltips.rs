use super::*;

/// Writes cards with help shown over chosen anchors, to STUDIO_SHEET.
#[test]
#[ignore = "writes images; run with STUDIO_SHEET set"]
fn tooltip_sheet() -> Result<(), Error> {
    let directory = std::env::var("STUDIO_SHEET")?;
    let cases = cases();
    for (variant, anchors) in [
        ("filter", &["cutoff", "show-info", "name-in-in"][..]),
        ("envelope", &["envelope-editor", "attack"][..]),
        ("mixer", &["faders"][..]),
        ("lfo", &["waveform-editor", "rate"][..]),
    ] {
        let (_, configuration) = cases.iter().find(|(v, _)| *v == variant).ok_or("case")?;
        for anchor in anchors {
            let (song, node) = document(variant, configuration)?;
            let mut ui = crate::test_runtime();
            ui.set_viewport(Viewport::new(900., 900., 1.)?)?;
            let mut live = Live::default();
            let module = perty_project::authoring::presentation::module(variant);
            let shown = panel(
                &mut ui,
                &song,
                crate::views::module::ModuleSpec::read(&node)?,
                variant,
                Links::default(),
                None,
                &mut live,
            )?;
            let frame = crate::views::module_frame::ModuleFrame::new(
                &ui,
                crate::views::patch::chrome(
                    crate::icons::Icons::register(&ui)?.as_ref(),
                    module.map_or(variant, |module| module.short_name),
                    &super::super::ModuleType::lookup(variant.into()),
                ),
                shown.content,
                &sockets(variant)?,
            )?;
            let row = Row::new([Element::new("card", frame)]).align(pert_ui::Align::Start);
            let root = ui.mount_tree(Column::new([row.key("row")]).key("root"))?;
            Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
            let card = ui.find_descendant(&root, "card")?.ok_or("card")?;
            let target = ui
                .find_descendant(&card, anchor)?
                .ok_or_else(|| format!("{variant} {anchor}"))?;
            let bounds = ui.bounds(&target)?.ok_or("bounds")?;
            let at = bounds.center();
            ui.pointer_input(PointerEvent::new(at, PointerKind::Move))?;
            let mut driver = Driver::new(&mut ui);
            if *anchor == "show-info" {
                driver.click(&target).map_err(|e| e.to_string())?;
            }
            driver.settle().map_err(|e| e.to_string())?;
            driver
                .advance(std::time::Duration::from_millis(700))
                .map_err(|e| e.to_string())?;
            driver.settle().map_err(|e| e.to_string())?;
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
                format!("{directory}/{variant}-{anchor}.png"),
                capture.image.encode_png(),
            )?;
        }
    }
    Ok(())
}

/// A card's small tooltip names the field, describes it and gives its travel;
/// the tree row keeps the native range and the playback evidence too.
#[test]
fn a_card_tooltip_is_short_and_the_tree_keeps_the_detail() -> Result<(), Error> {
    let (song, node) = document("filter", &configuration("filter")?)?;
    let mut mounted = mount(&song, &node)?;
    let help = |mounted: &mut Mounted, side: &str| -> Result<String, Error> {
        let side = mounted
            .ui
            .find_descendant(&mounted.root, side)?
            .ok_or("side")?;
        let mut anchor = mounted
            .ui
            .find_descendant(&side, "cutoff")?
            .ok_or("cutoff")?;
        // A tree row's tooltip wraps the row's parameter.
        if let Some(row) = mounted.ui.find_descendant(&anchor, "parameter")? {
            anchor = row;
        }
        // The anchor's own help, not that of a tooltip inside it.
        let child = |ui: &Runtime, parent: &WidgetId, key: &str| -> Result<WidgetId, Error> {
            for child in ui.children(parent)? {
                if ui.key(&child)? == key {
                    return Ok(child);
                }
            }
            Err(format!("no {key}").into())
        };
        let popup = child(&mounted.ui, &anchor, "popup")?;
        // pert-ui may wrap the help in panels inside the popup.
        let text = mounted.ui.find_descendant(&popup, "help")?.ok_or("help")?;
        Ok(Driver::new(&mut mounted.ui)
            .semantics(&text)
            .map_err(|e| e.to_string())?
            .name
            .unwrap_or_default())
    };
    let knob = mounted.part("content", "cutoff", "knob")?;
    let at = mounted.ui.bounds(&knob)?.ok_or("knob")?.center();
    pointer(&mut mounted.ui, at, PointerKind::Move)?;
    Driver::new(&mut mounted.ui)
        .advance(std::time::Duration::from_secs(2))
        .map_err(|e| e.to_string())?;
    let popup = mounted.part("content", "cutoff", "popup")?;
    let shown = |ui: &Runtime| -> Result<bool, Error> {
        let id = ui.inspection_id(&popup)?;
        Ok(ui
            .inspect()
            .components
            .iter()
            .find(|c| c.id == id)
            .ok_or("popup")?
            .visible)
    };
    assert!(shown(&mounted.ui)?);
    let initial = help(&mut mounted, "content")?;
    let expected = song.borrow().core.snapshot().revision().expected();
    song.borrow_mut()
        .write_field_json(expected, node.id, "/cutoff", "1777.0")?;
    follow_node(&song, node.id)?;
    Driver::new(&mut mounted.ui)
        .settle()
        .map_err(|e| e.to_string())?;
    assert!(shown(&mounted.ui)?);
    let card = help(&mut mounted, "content")?;
    assert_ne!(card, initial);
    assert!(card.contains("Value: 1777 Hz"), "{card}");
    let row = mounted.part("tree", "cutoff", "value")?;
    let at = mounted.ui.bounds(&row)?.ok_or("row")?.center();
    pointer(&mut mounted.ui, at, PointerKind::Move)?;
    Driver::new(&mut mounted.ui)
        .advance(std::time::Duration::from_secs(2))
        .map_err(|e| e.to_string())?;
    let tree = help(&mut mounted, "tree")?;
    assert!(
        card.starts_with("Cutoff — ") && card.contains("Preferred travel"),
        "{card}"
    );
    for detail in ["Native range", "Playback"] {
        assert!(!card.contains(detail), "{card}");
        assert!(tree.contains(detail), "{tree}");
    }
    assert!(
        card.lines()
            .all(|line| tree.lines().any(|full| full == line))
    );
    Ok(())
}

use super::*;

#[test]
fn module_list_reveals_the_card_without_moving_it_in_the_project() -> TestResult {
    let mut lab = Lab::open(false)?;
    let before = lab.revision();
    let list = lab
        .ui
        .find_descendant(&lab.root, "module-tree")?
        .ok_or("list")?;
    let row = lab.ui.find(&list, &["module-node-46"])?.ok_or("output")?;
    let views = lab
        .ui
        .find_descendant(&lab.root, "canvas")?
        .ok_or("views")?;
    let canvas = lab
        .ui
        .find_descendant(&views, "instrument-23")?
        .ok_or("canvas")?;
    let card = lab.ui.find(&canvas, &["node-46"])?.ok_or("card")?;
    let panels = lab.session.projection.panels.clone();
    for _ in 0..2 {
        Driver::new(&mut lab.ui).click(&row)?;
        Driver::new(&mut lab.ui).settle()?;
        assert!(panels.is_expanded("inspector")?);
        assert_eq!(canvas_trace(&lab.ui)?.1, "node-46");
        let view = lab.ui.bounds(&canvas)?.ok_or("canvas bounds")?;
        let bounds = lab.ui.bounds(&card)?.ok_or("card bounds")?;
        assert!(
            (view.x() + (view.width() - bounds.width()).max(0.) / 2. - bounds.x()).abs() < 1.,
            "{view:?} {bounds:?}"
        );
        assert_eq!(lab.revision(), before);
        panels.collapse("inspector")?;
        Driver::new(&mut lab.ui).settle()?;
    }
    lab.session
        .projection
        .selection
        .set_active(Some("module-node-42".into()))?;
    Driver::new(&mut lab.ui).settle()?;
    panels.collapse("inspector")?;
    Driver::new(&mut lab.ui).settle()?;
    let selected = lab
        .ui
        .find(&list, &["module-node-42"])?
        .ok_or("oscillator")?;
    Driver::new(&mut lab.ui).click(&selected)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(panels.is_expanded("inspector")?);
    assert_eq!(canvas_trace(&lab.ui)?.1, "node-42");
    panels.collapse("inspector")?;
    Driver::new(&mut lab.ui).settle()?;
    lab.ui.reveal_and_focus(&list)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert!(panels.is_expanded("inspector")?);
    assert_eq!(canvas_trace(&lab.ui)?.1, "node-42");
    assert_eq!(lab.revision(), before);
    Ok(())
}

#[test]
fn inspector_follows_pins_and_edits_the_selected_module() -> TestResult {
    let mut lab = Lab::open(false)?;
    let panels = lab.session.projection.panels.clone();
    let select = |lab: &mut Lab, key: &str| -> TestResult {
        let tree = lab
            .ui
            .find_descendant(&lab.root, "module-tree")?
            .ok_or("tree")?;
        let row = lab.ui.find(&tree, &[key])?.ok_or("row")?;
        Driver::new(&mut lab.ui).click(&row)?;
        Driver::new(&mut lab.ui).settle()?;
        Ok(())
    };
    let title = |lab: &mut Lab| -> Result<String, Box<dyn std::error::Error>> {
        let id = lab
            .ui
            .find_descendant(&lab.root, "inspect-title")?
            .ok_or("title")?;
        Ok(Driver::new(&mut lab.ui)
            .semantics(&id)?
            .name
            .ok_or("title text")?)
    };
    select(&mut lab, "module-node-42")?;
    assert!(panels.is_expanded("inspector")?);
    assert!(title(&mut lab)?.contains("Oscillator"));
    let choose_mode = |lab: &mut Lab, index| -> TestResult {
        let menu = lab
            .ui
            .find_descendant(&lab.root, "inspector-mode")?
            .ok_or("mode menu")?;
        let mut driver = Driver::new(&mut lab.ui);
        let trigger = driver.exposed_part(&menu, "trigger")?;
        let items = driver.exposed_part(&menu, "items")?;
        driver.click(&trigger)?;
        driver.click_item(&items, index)?;
        driver.settle()?;
        Ok(())
    };
    choose_mode(&mut lab, 1)?;
    panels.collapse("inspector")?;
    Driver::new(&mut lab.ui).settle()?;
    let card = lab
        .ui
        .find_descendant(&lab.root, "node-43")?
        .ok_or("card")?;
    let rect = lab.ui.bounds(&card)?.ok_or("card bounds")?;
    let point = Point::new(rect.x() + 28., rect.y() + 10.)?;
    pointer(
        &mut lab.ui,
        point,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut lab.ui,
        point,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(panels.is_expanded("inspector")?);
    assert!(title(&mut lab)?.contains("Filter"));
    choose_mode(&mut lab, 2)?;
    select(&mut lab, "module-node-42")?;
    assert!(title(&mut lab)?.contains("Filter"));
    check_inspector_pages(&mut lab)?;
    let body = lab
        .ui
        .find_descendant(&lab.root, "inspector-body")?
        .ok_or("inspector")?;
    let row = lab
        .ui
        .find_descendant(&body, "inspect-module-node-43/parameters/cutoff")?
        .ok_or("cutoff")?;
    let value = lab.ui.find_descendant(&row, "value")?.ok_or("value")?;
    // Inspector numbers and selectors share a full-width value column.
    let mode = lab
        .ui
        .find_descendant(&body, "inspect-module-node-43/parameters/mode")?
        .ok_or("mode")?;
    let selector = lab
        .ui
        .find_descendant(&mode, "selector")?
        .ok_or("selector")?;
    let number = lab.ui.bounds(&value)?.ok_or("number bounds")?;
    let choice = lab.ui.bounds(&selector)?.ok_or("selector bounds")?;
    assert!((number.x() - choice.x()).abs() < 1.);
    assert!((number.width() - choice.width()).abs() < 1.);
    assert!((number.height() - choice.height()).abs() < 1.);
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&value)?;
    driver.type_text("825")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let filter = perty_project::identity::NodeId::try_from(43)?;
    assert_eq!(
        lab.session
            .owner
            .borrow()
            .read_field(filter, "/cutoff")
            .map_err(app_error)?["native_value"],
        825.
    );
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(
        lab.session
            .owner
            .borrow()
            .read_field(filter, "/cutoff")
            .map_err(app_error)?["native_value"],
        1200.
    );
    assert!(title(&mut lab)?.contains("Filter"));
    choose_mode(&mut lab, 0)?;
    select(&mut lab, "module-node-42")?;
    assert!(title(&mut lab)?.contains("Oscillator"));
    Ok(())
}

fn check_inspector_pages(lab: &mut Lab) -> TestResult {
    let tabs = lab
        .ui
        .find_descendant(&lab.root, "inspect-tabs")?
        .ok_or("tabs")?;
    for (page, item) in [
        ("routing", "edge-49"),
        ("metadata", "identity"),
        ("details", "field-43/cutoff"),
        ("values", "inspect-fields"),
    ] {
        lab.ui.reveal_child(&tabs, page)?;
        Driver::new(&mut lab.ui).settle()?;
        let content = lab
            .ui
            .find_descendant(&tabs, item)?
            .ok_or("missing inspector section")?;
        assert!(ui_pilot::inspect(&lab.ui, &content)?.visible);
        assert!(
            lab.ui.validation_report().issues.is_empty(),
            "{page} {:?}",
            lab.ui.validation_report().issues
        );
    }
    Ok(())
}

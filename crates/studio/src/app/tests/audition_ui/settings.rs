//! Instrument settings in the Inspector, and module positions in the project.
use super::*;
use pert_ui::KeyChord;
use perty_core::Semitones;
use perty_project::{
    authoring::operations::{InstrumentEdit, InstrumentProperty, ProjectOperation},
    document::{AllocationMode, InstrumentInstance},
    values::Transpose,
};

impl Lab {
    fn instrument(&self) -> Result<InstrumentInstance, Box<dyn std::error::Error>> {
        let snapshot = self.snapshot();
        let first = snapshot.document().data().instruments.first();
        Ok(first.ok_or("instrument")?.clone())
    }

    pub(super) fn set(&mut self, property: InstrumentProperty) -> TestResult {
        let instrument = self.instrument()?.id;
        self.session
            .owner
            .borrow_mut()
            .apply(ProjectOperation::Instrument(InstrumentEdit::SetProperty {
                instrument,
                property,
            }))
            .map_err(app_error)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }

    /// The Inspector on the first instrument, at one of its pages.
    fn inspect_instrument(&mut self, page: &str) -> TestResult {
        self.session.projection.panels.expand("inspector")?;
        Driver::new(&mut self.ui).settle()?;
        let tabs = self
            .ui
            .find_descendant(&self.root, "inspect-tabs")?
            .ok_or("tabs")?;
        self.ui.reveal_child(&tabs, page)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }

    fn setting(&self, row: &str) -> Result<Option<WidgetId>, Box<dyn std::error::Error>> {
        let body = self
            .ui
            .find_descendant(&self.root, "inspector-body")?
            .ok_or("inspector")?;
        let Some(row) = self.ui.find_descendant(&body, row)? else {
            return Ok(None);
        };
        Ok(self.ui.find_descendant(&row, "value")?.or(Some(row)))
    }

    fn type_setting(&mut self, row: &str, text: &str) -> TestResult {
        let field = self.setting(row)?.ok_or("setting")?;
        self.ui.focus(&field)?;
        let _ = self
            .ui
            .text_command(&field, pert_ui::TextCommand::BeginEdit)?;
        Driver::new(&mut self.ui).settle()?;
        let mut driver = Driver::new(&mut self.ui);
        driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
        driver.type_text(text)?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        Ok(())
    }

    fn name_of(&mut self, key: &str) -> Result<String, Box<dyn std::error::Error>> {
        let id = self.ui.find_descendant(&self.root, key)?.ok_or("label")?;
        Ok(Driver::new(&mut self.ui)
            .semantics(&id)?
            .name
            .ok_or("name")?)
    }

    fn corner(&self, card: &str) -> Result<Point, Box<dyn std::error::Error>> {
        let card = self.ui.find_descendant(&self.root, card)?.ok_or("card")?;
        let r = self.ui.bounds(&card)?.ok_or("card bounds")?;
        Ok(Point::new(r.x(), r.y())?)
    }

    fn drag_card(&mut self, card: &str, x: f32, y: f32) -> TestResult {
        let corner = self.corner(card)?;
        let start = corner.offset(28., 10.)?;
        let end = start.offset(x, y)?;
        Driver::new(&mut self.ui).drag(start, end)?;
        Ok(())
    }

    fn saved(&self) -> Result<usize, Box<dyn std::error::Error>> {
        let snapshot = self.snapshot();
        let data = snapshot.document().data();
        Ok(crate::views::patch::saved_positions(data, &self.instrument()?).len())
    }
}

fn near(a: Point, b: Point) -> bool {
    (a.x() - b.x()).abs() < 0.5 && (a.y() - b.y()).abs() < 0.5
}

#[test]
fn preset_export_follows_rename_and_undo() -> TestResult {
    let mut lab = Lab::open(false)?;
    let original = lab.instrument()?.name;
    let check = |lab: &mut Lab, name: &str| -> TestResult {
        let mut driver = Driver::new(&mut lab.ui);
        driver.key(KeyCode::F10)?;
        driver.key(KeyCode::ArrowDown)?;
        driver.settle()?;
        let menu = lab.ui.focused().ok_or("File menu")?;
        let mut driver = Driver::new(&mut lab.ui);
        let row = driver
            .semantics(&menu)?
            .items
            .iter()
            .position(|item| item.name.as_deref() == Some("Export preset or template"))
            .ok_or("Export submenu")?;
        driver.key(KeyCode::Home)?;
        for _ in 0..row {
            driver.key(KeyCode::ArrowDown)?;
        }
        driver.key(KeyCode::ArrowRight)?;
        driver.settle()?;
        let submenu = lab.ui.focused().ok_or("Preset menu")?;
        let mut driver = Driver::new(&mut lab.ui);
        let expected = format!("Export preset {name}…");
        let items = driver.semantics(&submenu)?.items;
        assert!(
            items
                .iter()
                .any(|item| item.name.as_deref() == Some(expected.as_str())),
            "{items:?}"
        );
        for _ in 0..3 {
            driver.key(KeyCode::Escape)?;
        }
        driver.settle()?;
        Ok(())
    };
    lab.set(InstrumentProperty::Name("Glass Bell".into()))?;
    check(&mut lab, "Glass Bell")?;
    lab.history(KeyChord::primary('z'))?;
    check(&mut lab, &original)
}

#[test]
fn inspector_edits_an_instrument_and_its_name_follows_everywhere() -> TestResult {
    let mut lab = Lab::open(false)?;
    let before = lab.instrument()?;
    lab.inspect_instrument("general")?;
    assert!(lab.name_of("inspect-title")?.starts_with(&before.name));

    lab.type_setting("name", "  Glass Bell ")?;
    assert_eq!(lab.instrument()?.name, "Glass Bell");
    // The heading and the instrument tree show the name as plain labels.
    let shown = |lab: &Lab, name: &str| {
        let components = lab.ui.inspect().components;
        let named = components.iter().filter(|c| {
            let semantics = c.details.semantics.as_ref();
            c.visible && semantics.and_then(|s| s.name.as_deref()) == Some(name)
        });
        named.count()
    };
    assert_eq!(shown(&lab, "Glass Bell"), 2);
    // A focused text field owns the undo chord.
    let button = lab.ui.find_descendant(&lab.root, "add-module")?;
    lab.ui.focus(&button.ok_or("button")?)?;
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(shown(&lab, "Glass Bell"), 0);
    assert_eq!(shown(&lab, &before.name), 2);
    assert!(lab.name_of("inspect-title")?.starts_with(&before.name));

    // An empty name is refused and leaves the project as it was.
    let revision = lab.revision();
    lab.type_setting("name", "  ")?;
    assert_eq!(lab.revision(), revision);

    for page in ["general", "voice", "play", "output"] {
        lab.inspect_instrument(page)?;
        let issues = lab.ui.validation_report().issues;
        assert!(issues.is_empty(), "{page} {issues:?}");
    }
    Ok(())
}

#[test]
fn inspector_numbers_keep_units_and_imported_values_outside_their_travel() -> TestResult {
    let mut lab = Lab::open(false)?;
    lab.inspect_instrument("play")?;
    lab.type_setting("transpose", "7")?;
    let transpose = |lab: &Lab| -> Result<f32, Box<dyn std::error::Error>> {
        let performance = lab.instrument()?.performance;
        Ok(performance.transpose.as_semitones().as_f32())
    };
    assert_eq!(transpose(&lab)?, 7.);
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(transpose(&lab)?, 0.);

    // Beyond the recommended two octaves, as an import can leave it.
    lab.set(InstrumentProperty::Transpose(Transpose::try_from(
        Semitones::new(36.)?,
    )?))?;
    lab.type_setting("transpose", "30")?;
    assert_eq!(transpose(&lab)?, 30.);

    // The refused key range is explained and the field returns.
    lab.type_setting("highest-key", "60")?;
    lab.type_setting("lowest-key", "72")?;
    let range = lab.instrument()?.performance.key_range;
    assert_eq!((range.low().as_u8(), range.high().as_u8()), (0, 60));
    let status = lab.session.projection.action_status.get()?;
    assert!(status.contains("above the highest key"), "{status}");
    lab.type_setting("lowest-key", "48")?;
    assert_eq!(lab.instrument()?.performance.key_range.low().as_u8(), 48);

    lab.inspect_instrument("output")?;
    lab.type_setting("volume", "33.3")?;
    lab.type_setting("pan", "L 25")?;
    lab.type_setting("trim", "-6")?;
    let instance = lab.instrument()?;
    let mix = instance.channel.mix;
    assert_eq!(mix.volume.as_normalized().as_f32(), 0.333);
    assert_eq!(mix.pan.as_f32(), -0.25);
    assert!((instance.trim.as_gain().as_f32() - 0.501_187).abs() < 1e-5);
    let mute = lab.setting("mute")?.ok_or("mute")?;
    Driver::new(&mut lab.ui).click(&mute)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(lab.instrument()?.channel.mix.mute);
    Ok(())
}

#[test]
fn inspector_shows_only_the_voice_settings_in_use() -> TestResult {
    let mut lab = Lab::open(false)?;
    lab.set(InstrumentProperty::AllocationMode(
        AllocationMode::Polyphonic,
    ))?;
    lab.inspect_instrument("voice")?;
    assert!(lab.setting("detune")?.is_none());
    assert!(lab.setting("glide")?.is_none());
    lab.set(InstrumentProperty::AllocationMode(AllocationMode::Unison))?;
    lab.type_setting("detune", "12.5")?;
    let own = lab.setting("own-glide")?.ok_or("own glide")?;
    Driver::new(&mut lab.ui).click(&own)?;
    Driver::new(&mut lab.ui).settle()?;
    let default = lab.snapshot().document().data().default_glide;
    let performance = lab.instrument()?.performance;
    assert_eq!(performance.glide_override, Some(default));
    assert_eq!(performance.unison_detune.as_cents().as_f32(), 12.5);
    lab.type_setting("glide", "0.25")?;
    let glide = lab.instrument()?.performance.glide_override;
    assert_eq!(glide.ok_or("glide")?.as_seconds().as_f32(), 0.25);
    Ok(())
}

fn drag_number(lab: &mut Lab, row: &str) -> TestResult {
    let before = lab.revision();
    let field = lab.setting(row)?.ok_or("numeric field")?;
    lab.ui.reveal(&field)?;
    Driver::new(&mut lab.ui).settle()?;
    let r = lab.ui.bounds(&field)?.ok_or("bounds")?;
    let start = Point::new(r.x() + r.width() - 12., r.y() + r.height() / 2.)?;
    let button = PointerButton::Primary;
    pointer(&mut lab.ui, start, PointerKind::Press(button))?;
    for step in 1_u8..=6 {
        let at = start.offset(4. * f32::from(step), 0.)?;
        pointer(&mut lab.ui, at, PointerKind::Move)?;
    }
    assert_eq!(before, lab.revision());
    let end = start.offset(24., 0.)?;
    pointer(&mut lab.ui, end, PointerKind::Release(button))?;
    Ok(())
}

#[test]
fn inspector_cutoff_accepts_native_values_outside_dial_travel() -> TestResult {
    let mut lab = Lab::open(false)?;
    lab.session
        .projection
        .selection
        .set_active(Some("module-node-43".into()))?;
    lab.inspect_instrument("values")?;
    let row = "inspect-module-node-43/parameters/cutoff";
    let filter = perty_project::identity::NodeId::try_from(43)?;
    let card = lab
        .ui
        .find_descendant(&lab.root, "node-43")?
        .ok_or("filter")?;
    let dial = |lab: &mut Lab| -> Result<_, Box<dyn std::error::Error>> {
        let knob = within(&lab.ui, &card, "cutoff", "knob")?.ok_or("knob")?;
        Ok(Driver::new(&mut lab.ui).semantics(&knob)?.value)
    };
    let initial = dial(&mut lab)?;
    let field = lab.setting(row)?.ok_or("cutoff")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&field)?;
    driver.type_text("5")?;
    driver.key(KeyCode::Escape)?;
    driver.settle()?;
    assert_eq!(dial(&mut lab)?, initial);
    for (input, expected, low, high) in [
        ("10", 10., 10., 20000.),
        ("-1", 10., 10., 20000.),
        ("50000", 50000., 20., 50000.),
    ] {
        let before = lab.revision();
        lab.type_setting(row, input)?;
        if input == "-1" {
            Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
            Driver::new(&mut lab.ui).settle()?;
            assert_eq!(lab.revision(), before);
        }
        assert_eq!(
            dial(&mut lab)?,
            Some(pert_ui::SemanticValue::Number {
                value: expected,
                minimum: Some(low),
                maximum: Some(high),
            })
        );
        assert_eq!(
            lab.session
                .owner
                .borrow()
                .read_field(filter, "/cutoff")
                .map_err(app_error)?["native_value"],
            expected
        );
    }
    for expected in [10., 1200.] {
        lab.history(KeyChord::primary('z'))?;
        assert_eq!(
            lab.session
                .owner
                .borrow()
                .read_field(filter, "/cutoff")
                .map_err(app_error)?["native_value"],
            expected
        );
    }
    Ok(())
}

#[test]
fn module_inspector_drags_decimal_and_integer_values() -> TestResult {
    let mut lab = Lab::open(false)?;
    for (node, field, initial, changed) in
        [(43, "resonance", 0.5, 0.56), (42, "unison_voices", 1., 7.)]
    {
        let key = format!("module-node-{node}");
        lab.session
            .projection
            .selection
            .set_active(Some(key.clone()))?;
        lab.inspect_instrument("values")?;
        let row = format!("inspect-{key}/parameters/{field}");
        let read = |lab: &Lab| -> Result<f64, Box<dyn std::error::Error>> {
            let id = perty_project::identity::NodeId::try_from(node)?;
            let data = lab
                .session
                .owner
                .borrow()
                .read_field(id, &format!("/{field}"))
                .map_err(app_error)?;
            Ok(data["native_value"].as_f64().ok_or("number")?)
        };
        drag_number(&mut lab, &row)?;
        assert!(
            (read(&lab)? - changed).abs() < 1e-6,
            "{field} {}",
            read(&lab)?
        );
        lab.history(KeyChord::primary('z'))?;
        assert_eq!(read(&lab)?, initial);
        if field == "resonance" {
            lab.session.projection.selection.set_active(Some(key))?;
            lab.inspect_instrument("values")?;
            lab.type_setting(&row, "37.5")?;
            assert_eq!(read(&lab)?, 0.375);
        }
    }
    Ok(())
}

#[test]
fn a_numeric_drag_is_one_history_step() -> TestResult {
    let mut lab = Lab::open(false)?;
    lab.inspect_instrument("output")?;
    let depth = |lab: &Lab| lab.session.owner.borrow().core.history_len();
    let before = depth(&lab).map_err(app_error)?;
    let held = lab.instrument()?.channel.mix.pan;
    drag_number(&mut lab, "pan")?;
    assert_ne!(lab.instrument()?.channel.mix.pan, held);
    assert_eq!(depth(&lab).map_err(app_error)?, before + 1);
    Ok(())
}

#[test]
fn a_module_description_is_edited_in_the_inspector() -> TestResult {
    let mut lab = Lab::open(false)?;
    let selection = lab.session.projection.selection.clone();
    selection.set_active(Some("module-node-43".into()))?;
    lab.inspect_instrument("metadata")?;
    let field = lab.setting("module-notes")?.ok_or("description")?;
    lab.ui.focus(&field)?;
    Driver::new(&mut lab.ui).type_text("Darkens the tail")?;
    // A text area saves when focus leaves it.
    let tabs = lab
        .ui
        .find_descendant(&lab.root, "add-module")?
        .ok_or("button")?;
    lab.ui.focus(&tabs)?;
    Driver::new(&mut lab.ui).settle()?;
    let graph = lab.instrument()?.patch.graph;
    let filter = graph.nodes.iter().find(|n| n.id.as_u64() == 43);
    assert_eq!(filter.ok_or("filter")?.description, "Darkens the tail");
    Ok(())
}

#[test]
fn dragged_modules_are_saved_undone_and_reopened_in_place() -> TestResult {
    let folder = tempfile::tempdir()?;
    let song = Song::connection_lab().map_err(app_error)?;
    let mut lab = Lab::mount_at(song, Some(folder.path().join("Moved.ptz.zip")))?;
    let cards = ["node-42", "node-43"];
    let corners = |lab: &Lab| -> Result<Vec<Point>, Box<dyn std::error::Error>> {
        cards.iter().map(|card| lab.corner(card)).collect()
    };
    let opened = corners(&lab)?;
    let original = lab.snapshot();
    // A click on a title selects the module and saves nothing.
    lab.drag_card("node-43", 0., 0.)?;
    lab.drag_card("node-43", 1., 1.)?;
    assert_eq!(corners(&lab)?, opened);
    assert_eq!(lab.revision(), original.revision());

    // Drop it on the first card. It goes beside it, and reopening must preserve that.
    let target = opened[0].offset(18., 12.)?;
    lab.drag_card(
        "node-43",
        target.x() - opened[1].x(),
        target.y() - opened[1].y(),
    )?;
    let dragged = corners(&lab)?;
    assert!(near(dragged[0], opened[0]));
    let bounds = |key: &str| -> Result<pert_ui::Rect, Box<dyn std::error::Error>> {
        let id = lab.ui.find_descendant(&lab.root, key)?.ok_or("card")?;
        Ok(lab.ui.bounds(&id)?.ok_or("bounds")?)
    };
    let shared = bounds(cards[0])?.intersection(bounds(cards[1])?);
    assert!(shared.width() == 0. || shared.height() == 0.);
    assert!(!near(dragged[1], opened[1]));
    let modules = lab.instrument()?;
    let modules = modules.patch.graph.nodes.len() + modules.channel.inserts.nodes.len();
    assert_eq!(lab.saved()?, modules);

    lab.history(KeyChord::primary('z'))?;
    assert_eq!(
        lab.snapshot().document().data().editor,
        original.document().data().editor
    );
    for (now, then) in corners(&lab)?.into_iter().zip(&opened) {
        assert!(near(now, *then), "{now:?} {then:?}");
    }
    lab.history(KeyChord::primary('z').shifted())?;
    for (now, then) in corners(&lab)?.into_iter().zip(&dragged) {
        assert!(near(now, *then), "{now:?} {then:?}");
    }

    crate::test_files::save_and_reopen(&mut lab.ui, &lab.root).map_err(app_error)?;
    lab.session = lab.commands.session()?;
    lab.root = lab.session.nav.root.borrow().clone().ok_or("new root")?;
    let reopened = corners(&lab)?;
    let apart = |points: &[Point]| (points[1].x() - points[0].x(), points[1].y() - points[0].y());
    let (now, then) = (apart(&reopened), apart(&dragged));
    assert!(
        (now.0 - then.0).abs() < 0.5 && (now.1 - then.1).abs() < 0.5,
        "{now:?} {then:?}"
    );
    Ok(())
}

#[test]
fn an_added_module_keeps_its_place_through_undo_and_redo() -> TestResult {
    let mut lab = Lab::open(false)?;
    let before = lab.snapshot();
    lab.click("add-module")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.type_text("LFO")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let graph = lab.instrument()?.patch.graph;
    let known = &before.document().data().instruments[0].patch.graph.nodes;
    let added = graph
        .nodes
        .iter()
        .find(|n| !known.iter().any(|old| old.id == n.id))
        .ok_or("added module")?;
    let card = format!("node-{}", added.id.as_u64());
    let placed = lab.corner(&card)?;
    // Adding and placing is one history step.
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(
        lab.snapshot().document().data().editor,
        before.document().data().editor
    );
    assert!(lab.ui.find_descendant(&lab.root, &card)?.is_none());
    lab.history(KeyChord::primary('z').shifted())?;
    assert!(near(lab.corner(&card)?, placed));
    Ok(())
}

#[test]
fn names_and_module_positions_leave_a_held_note_sounding() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    lab.drag_card("node-42", 5., 120.)?;
    lab.set(InstrumentProperty::Name("Renamed".into()))?;
    assert!(lab.session.audition.held().is_some());
    lab.set(InstrumentProperty::Transpose(Transpose::try_from(
        Semitones::new(1.)?,
    )?))?;
    assert!(lab.session.audition.held().is_none());
    Ok(())
}

#[test]
fn key_range_follows_exact_edits_and_moves_as_one_history_step() -> TestResult {
    let mut lab = Lab::open(false)?;
    lab.inspect_instrument("play")?;
    lab.type_setting("highest-key", "72")?;
    lab.type_setting("lowest-key", "48")?;
    let held = lab.instrument()?.performance.key_range;
    let slider = lab.setting("key-range")?.ok_or("range slider")?;
    let driver = Driver::new(&mut lab.ui);
    let Some(pert_ui::SemanticValue::Text(shown)) = driver.semantics(&slider)?.value else {
        return Err("key names".into());
    };
    assert!(shown.contains("48 ·") && shown.contains("72 ·"), "{shown}");
    lab.ui.focus(&slider)?;
    let before = lab.revision();
    Driver::new(&mut lab.ui).key(KeyCode::ArrowRight)?;
    assert_eq!(
        lab.revision().ordinal().as_u64(),
        before.ordinal().as_u64() + 1
    );
    assert_eq!(lab.instrument()?.performance.key_range.low().as_u8(), 49);
    let slider = lab.setting("key-range")?.ok_or("range slider")?;
    let Some(pert_ui::SemanticValue::Text(edited)) =
        Driver::new(&mut lab.ui).semantics(&slider)?.value
    else {
        return Err("edited key names".into());
    };
    assert!(
        edited.contains("49 ·") && edited.contains("72 ·"),
        "{edited}"
    );
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(lab.instrument()?.performance.key_range, held);
    let slider = lab.setting("key-range")?.ok_or("range slider")?;
    assert_eq!(
        Driver::new(&mut lab.ui).semantics(&slider)?.value,
        Some(pert_ui::SemanticValue::Text(shown))
    );
    assert!(lab.ui.reveal(&slider)?.is_revealed());
    Driver::new(&mut lab.ui).settle()?;
    let at = lab.ui.bounds(&slider)?.ok_or("bounds")?.center();
    let end = at.offset(16., 0.)?;
    let before = lab.revision();
    pointer(&mut lab.ui, at, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    assert_eq!(lab.revision(), before);
    pointer(&mut lab.ui, at, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(
        lab.revision().ordinal().as_u64(),
        before.ordinal().as_u64() + 1
    );
    let pair = lab.instrument()?.performance.key_range;
    assert!(pair.low() > held.low());
    assert_eq!(pair.high().as_u8() - pair.low().as_u8(), 24);
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(lab.instrument()?.performance.key_range, held);
    Ok(())
}

#[test]
fn patch_overlay_moves_only_the_view_until_arrange_and_undo_restores_the_layout() -> TestResult {
    let mut lab = Lab::open(true)?;
    let bounds = |lab: &Lab, key: &str| -> Result<pert_ui::Rect, Box<dyn std::error::Error>> {
        let id = lab
            .ui
            .find_descendant(&lab.root, key)?
            .ok_or_else(|| format!("Missing {key}"))?;
        Ok(lab.ui.bounds(&id)?.ok_or("bounds")?)
    };
    let original = lab.snapshot();
    let before = bounds(&lab, "node-42")?;
    let tools = bounds(&lab, "patch-tools")?;
    let canvas = bounds(&lab, "canvas")?;
    assert!(tools.y() + tools.height() <= canvas.y());
    lab.click("patch-zoom-in")?;
    assert!((bounds(&lab, "node-42")?.width() / before.width() - 1.1).abs() < 0.001);
    lab.click("patch-zoom-out")?;
    assert!(near(
        lab.corner("node-42")?,
        Point::new(before.x(), before.y())?
    ));
    lab.click("patch-zoom-reset")?;
    let oscillator = lab
        .ui
        .find_descendant(&lab.root, "node-42")?
        .ok_or("oscillator")?;
    assert_eq!(ui_pilot::inspect(&lab.ui, &oscillator)?.view_scale, 1.);
    assert_eq!(bounds(&lab, "patch-tools")?, tools);
    assert_eq!(lab.ui.ui_settings().zoom()?, pert_ui::UiZoom::default());
    let map = crate::components::corner_area(canvas)?;
    let start = map.center();
    let prior = lab.corner("node-42")?;
    Driver::new(&mut lab.ui).drag(start, start.offset(15., 10.)?)?;
    let moved = lab.corner("node-42")?;
    assert!(
        moved.x() < prior.x() && moved.y() < prior.y(),
        "{prior:?} {moved:?}"
    );
    let near_origin = Point::new(map.x() + 6., map.y() + 6.)?;
    pointer(
        &mut lab.ui,
        near_origin,
        PointerKind::Press(PointerButton::Primary),
    )?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    pointer(
        &mut lab.ui,
        near_origin,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(near(lab.corner("node-42")?, moved));
    pointer(
        &mut lab.ui,
        near_origin,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut lab.ui,
        near_origin,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(!near(lab.corner("node-42")?, moved));
    assert_eq!(lab.revision(), original.revision());

    lab.click("patch-auto-arrange")?;
    let arranged = lab.snapshot();
    assert_ne!(original.revision(), arranged.revision());
    let graph = lab.instrument()?.patch.graph;
    let mut rects = Vec::new();
    for node in graph.nodes {
        let rect = bounds(&lab, &format!("node-{}", node.id.as_u64()))?;
        for &other in &rects {
            let overlap = rect.intersection(other);
            assert!(overlap.width() == 0. || overlap.height() == 0.);
        }
        rects.push(rect);
    }
    assert!(lab.corner("node-42")?.x() < lab.corner("node-43")?.x());
    lab.click("patch-auto-arrange")?;
    assert_eq!(lab.revision(), arranged.revision());
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(
        lab.snapshot().document().data().editor,
        original.document().data().editor
    );
    lab.history(KeyChord::primary('z').shifted())?;
    assert_eq!(
        lab.snapshot().document().data().editor,
        arranged.document().data().editor
    );
    lab.click("patch-zoom-reset")?;
    let oscillator = lab
        .ui
        .find_descendant(&lab.root, "node-42")?
        .ok_or("oscillator")?;
    assert_eq!(ui_pilot::inspect(&lab.ui, &oscillator)?.view_scale, 1.);
    Ok(())
}

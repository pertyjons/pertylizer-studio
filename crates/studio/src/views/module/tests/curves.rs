use super::*;

#[test]
fn curve_drag_updates_a_fixed_tooltip_until_escape() -> Result<(), Error> {
    for (variant, key, points) in [
        ("envelope", "envelope-editor", "handles"),
        ("mseg", "mseg-editor", "nodes"),
    ] {
        let (song, node) = document(variant, &configuration(variant)?)?;
        let mut mounted = mount(&song, &node)?;
        let (graph, bounds) = editor(&mounted, key)?;
        let at = on_screen(&reported(&mounted, points)?, bounds)?[1];
        let before = revision(&song);
        let tip = mounted
            .ui
            .find_descendant(&graph, "drag-tip")?
            .ok_or("tip")?;
        let label = mounted.ui.find_descendant(&tip, "text")?.ok_or("text")?;
        let visible = |ui: &Runtime| -> Result<bool, Error> {
            let id = ui.inspection_id(&tip)?;
            Ok(ui
                .inspect()
                .components
                .iter()
                .find(|c| c.id == id)
                .ok_or("tip")?
                .visible)
        };
        let read = |ui: &mut Runtime| -> Result<_, Error> {
            let name = Driver::new(ui).semantics(&label)?.name.ok_or("readout")?;
            Ok((ui.bounds(&tip)?.ok_or("tip bounds")?, name))
        };
        pointer(
            &mut mounted.ui,
            at,
            PointerKind::Press(PointerButton::Primary),
        )?;
        let (start, initial) = read(&mut mounted.ui)?;
        pointer(&mut mounted.ui, at.offset(16., -10.)?, PointerKind::Move)?;
        let (end, changed) = read(&mut mounted.ui)?;
        assert!(visible(&mounted.ui)?);
        assert_ne!(initial, changed);
        assert_eq!(start.y(), end.y());
        Driver::new(&mut mounted.ui).key(KeyCode::Escape)?;
        assert!(!visible(&mounted.ui)?);
        assert_eq!(before, revision(&song));
    }
    Ok(())
}

/// Dragging the decay handle sets decay and sustain in one edit, and the
/// handle stays under the pointer while the curve would rescale.
#[test]
fn an_envelope_drag_is_one_edit_and_follows_the_pointer() -> Result<(), Error> {
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "envelope-editor")?;
    let handles = on_screen(&reported(&mounted, "handles")?, bounds)?;
    let decay = handles[1];
    let before = revision(&song);
    let to = decay.offset(24.0, 20.0)?;
    pointer(
        &mut mounted.ui,
        decay,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, to, PointerKind::Move)?;
    let moved = on_screen(&reported(&mounted, "handles")?, bounds)?[1];
    assert!((moved.x() - to.x()).abs() < 0.5 && (moved.y() - to.y()).abs() < 0.5);
    assert_eq!(revision(&song), before, "nothing is written while dragging");
    pointer(
        &mut mounted.ui,
        to,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before + 1);
    let (decay, sustain) = (
        number(&song, &node, "/decay")?,
        number(&song, &node, "/sustain")?,
    );
    assert!(decay > 0.125 && sustain < 0.625, "{decay} {sustain}");
    assert_eq!(number(&song, &node, "/attack")?, 0.0);
    // The dials and the tree follow the one edit.
    for side in ["content", "tree"] {
        let Some(SemanticValue::Text(shown)) = mounted.text(side, "sustain")? else {
            return Err("sustain readout".into());
        };
        assert!(
            (shown.parse::<f64>()? - sustain * 100.0).abs() < 1e-3,
            "{side} {shown}"
        );
    }
    Ok(())
}

/// Hollow bend handles on the ADSR graph shape Attack, Decay and Release using
/// the ADR-0105 power-curve law: dragging Attack down raises `attack_curve`
/// (convex slow-start rise), and dragging Decay down lowers `decay_curve`
/// (fast-start fall).
#[test]
fn an_envelope_bend_handle_shapes_its_curve() -> Result<(), Error> {
    let mut cfg = configuration("envelope")?;
    cfg["attack"] = json!(0.3);
    cfg["decay"] = json!(0.3);
    cfg["sustain"] = json!(0.5);
    cfg["release"] = json!(0.3);
    cfg["attack_curve"] = json!(0.0);
    cfg["decay_curve"] = json!(0.0);
    cfg["release_curve"] = json!(0.0);
    let (song, node) = document("envelope", &cfg)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "envelope-editor")?;
    let bends = on_screen(&reported(&mounted, "bends")?, bounds)?;
    assert_eq!(bends.len(), 3);

    // Drag Attack's bend handle down -> convex rise (positive curve > 0).
    let before = revision(&song);
    let down = bends[0].offset(0., 18.0)?;
    pointer(
        &mut mounted.ui,
        bends[0],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, down, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        down,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before + 1);
    let attack_curve = number(&song, &node, "/attack_curve")?;
    assert!(attack_curve > 0.1, "{attack_curve}");

    // Drag Decay's bend handle down -> fast-start fall (negative curve < 0).
    let bends = on_screen(&reported(&mounted, "bends")?, bounds)?;
    let decay_down = bends[1].offset(0., 18.0)?;
    pointer(
        &mut mounted.ui,
        bends[1],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, decay_down, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        decay_down,
        PointerKind::Release(PointerButton::Primary),
    )?;
    let decay_curve = number(&song, &node, "/decay_curve")?;
    assert!(decay_curve < -0.1, "{decay_curve}");

    // The Attack bend handle now sits below the linear midpoint on screen.
    let updated_bends = on_screen(&reported(&mounted, "bends")?, bounds)?;
    let handles = on_screen(&reported(&mounted, "handles")?, bounds)?;
    let linear_attack_mid_y = (handles[0].y() + (bounds.y() + bounds.height() - 10.0)) / 2.0;
    assert!(updated_bends[0].y() > linear_attack_mid_y);
    Ok(())
}

/// A node moves the boundary between its segment and the next: later nodes
/// stay, and the three fields change in one edit. A hollow handle bends.
#[test]
fn an_mseg_node_moves_its_boundary_in_one_edit() -> Result<(), Error> {
    let mut configuration = configuration("mseg")?;
    configuration["active_count"] = json!(4);
    let (song, node) = document("mseg", &configuration)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "mseg-editor")?;
    let nodes = on_screen(&reported(&mounted, "nodes")?, bounds)?;
    assert_eq!(nodes.len(), 4);
    let before = revision(&song);
    let to = nodes[1].offset(15.0, -10.0)?;
    pointer(
        &mut mounted.ui,
        nodes[1],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, to, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        to,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before + 1);
    let (own, next) = (
        number(&song, &node, "/segments/1/time")?,
        number(&song, &node, "/segments/2/time")?,
    );
    assert!(own > 0.125, "{own}");
    assert!((own + next - 0.375).abs() < 1e-6, "{own} + {next}");
    assert!(number(&song, &node, "/segments/1/level")? > 1.0 / 16.0);
    let after = on_screen(&reported(&mounted, "nodes")?, bounds)?;
    assert!(
        (after[2].x() - nodes[2].x()).abs() < 0.5,
        "a later node moved"
    );

    let bend = on_screen(&reported(&mounted, "bends")?, bounds)?[3];
    let curve = number(&song, &node, "/segments/3/curve")?;
    let up = bend.offset(0., -20.0)?;
    pointer(
        &mut mounted.ui,
        bend,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, up, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        up,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before + 2);
    // Segment 3 rises, so bending it upwards lowers its curve.
    assert!(number(&song, &node, "/segments/3/curve")? < curve);
    Ok(())
}

/// A press beside a handle moves it by the pointer's travel, not to the
/// pointer: dragging decay sideways leaves sustain as it was.
#[test]
fn an_off_centre_grab_moves_only_what_the_pointer_moves() -> Result<(), Error> {
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "envelope-editor")?;
    let decay = on_screen(&reported(&mounted, "handles")?, bounds)?[1];
    let grab = decay.offset(0., 8.0)?;
    let to = grab.offset(20.0, 0.)?;
    pointer(
        &mut mounted.ui,
        grab,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, to, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        to,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(number(&song, &node, "/decay")? > 0.125);
    assert_eq!(number(&song, &node, "/sustain")?, 0.625);
    Ok(())
}

/// Each segment keeps its own time range. Segments 1 and 2 are widened
/// beyond segment 0's 60 s by typed values, then hold 50 s and 70 s.
#[test]
fn an_mseg_node_keeps_its_own_time_range() -> Result<(), Error> {
    let mut configuration = configuration("mseg")?;
    configuration["active_count"] = json!(4);
    let (song, node) = document("mseg", &configuration)?;
    let mut mounted = mount(&song, &node)?;
    let first = number(&song, &node, "/segments/0/time")?;
    for fields in [
        [("/segments/1/time", "90.0"), ("/segments/2/time", "90.0")],
        [("/segments/1/time", "50.0"), ("/segments/2/time", "70.0")],
    ] {
        let expected = song.borrow().core.snapshot().revision().expected();
        let fields: Vec<(String, String)> = fields
            .into_iter()
            .map(|(path, value)| (path.to_owned(), value.to_owned()))
            .collect();
        song.borrow_mut()
            .write_fields_json(expected, node.id, &fields)?;
        follow_node(&song, node.id)?;
        Driver::new(&mut mounted.ui).settle()?;
    }
    let (_, bounds) = editor(&mounted, "mseg-editor")?;
    let times = |song: &Rc<RefCell<Song>>| -> Result<(f64, f64), Error> {
        Ok((
            number(song, &node, "/segments/1/time")?,
            number(song, &node, "/segments/2/time")?,
        ))
    };
    // Drags node 1 by `seconds`, pressing `below` points under its centre.
    // Segment 2 lasts `next` seconds, which gives the scale.
    let drag = |mounted: &mut Mounted, next: f64, seconds: f32, rise: f32, below: f32| {
        let nodes = on_screen(&reported(mounted, "nodes")?, bounds)?;
        let per_second = (nodes[2].x() - nodes[1].x()) / next as f32;
        let grab = nodes[1].offset(0., below)?;
        let to = grab.offset(seconds * per_second, -rise)?;
        pointer(
            &mut mounted.ui,
            grab,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut mounted.ui, to, PointerKind::Move)?;
        pointer(
            &mut mounted.ui,
            to,
            PointerKind::Release(PointerButton::Primary),
        )?;
        Ok::<_, Error>(())
    };
    // Straight up keeps both times as authored.
    drag(&mut mounted, 70.0, 0.0, 10.0, 0.0)?;
    assert_eq!(times(&song)?, (50.0, 70.0));
    let level = number(&song, &node, "/segments/1/level")?;
    assert!(level > 1.0 / 16.0);
    // 20 s right, grabbed beside the node: 70 s is past segment 0's range,
    // and the level stays.
    drag(&mut mounted, 70.0, 20.0, 0.0, 6.0)?;
    let (own, next) = times(&song)?;
    assert!(
        own > 65.0 && (own + next - 120.0).abs() < 1e-3,
        "{own} {next}"
    );
    assert_eq!(number(&song, &node, "/segments/1/level")?, level);
    // 25 s left: the successor grows past segment 0's range.
    drag(&mut mounted, next, -25.0, 0.0, 0.0)?;
    let (own, next) = times(&song)?;
    assert!(
        next > 65.0 && (own + next - 120.0).abs() < 1e-3,
        "{own} {next}"
    );
    assert_eq!(number(&song, &node, "/segments/0/time")?, first);
    Ok(())
}

/// A loop whose end is not an active segment does not run, so none is drawn.
#[test]
fn an_mseg_loop_with_an_inactive_end_is_not_drawn() -> Result<(), Error> {
    let mut configuration = configuration("mseg")?;
    configuration["active_count"] = json!(4);
    configuration["loop_enabled"] = json!(true);
    configuration["loop_start"] = json!(1);
    configuration["loop_end"] = json!(7);
    let (song, node) = document("mseg", &configuration)?;
    let mut mounted = mount(&song, &node)?;
    assert_eq!(reported(&mounted, "loop")?, "");
    let expected = song.borrow().core.snapshot().revision().expected();
    song.borrow_mut()
        .write_field_json(expected, node.id, "/loop_end", "3")?;
    follow_node(&song, node.id)?;
    Driver::new(&mut mounted.ui).settle()?;
    assert_eq!(reported(&mounted, "loop")?, "1-3");
    Ok(())
}

/// Each envelope stage keeps its own time range: widening attack's range by
/// a typed value does not let release be dragged past release's own.
#[test]
fn an_envelope_stage_keeps_its_own_time_range() -> Result<(), Error> {
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "envelope-editor")?;
    let fling = |mounted: &mut Mounted| -> Result<(), Error> {
        let release = on_screen(&reported(mounted, "handles")?, bounds)?[3];
        let far = release.offset(4000.0, 0.)?;
        pointer(
            &mut mounted.ui,
            release,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut mounted.ui, far, PointerKind::Move)?;
        pointer(
            &mut mounted.ui,
            far,
            PointerKind::Release(PointerButton::Primary),
        )
    };
    // The pointer stops at the window's edge; drag again until release stops.
    let fling = |mounted: &mut Mounted| -> Result<(), Error> {
        for _ in 0..8 {
            fling(mounted)?;
        }
        Ok(())
    };
    fling(&mut mounted)?;
    let longest = number(&song, &node, "/release")?;
    assert!(longest > 0.25, "{longest}");
    let expected = song.borrow().core.snapshot().revision().expected();
    let wider = format!("{:.1}", longest + 5.0);
    song.borrow_mut().write_fields_json(
        expected,
        node.id,
        &[
            ("/attack".to_owned(), wider),
            ("/release".to_owned(), "0.25".to_owned()),
        ],
    )?;
    follow_node(&song, node.id)?;
    Driver::new(&mut mounted.ui).settle()?;
    fling(&mut mounted)?;
    assert_eq!(number(&song, &node, "/release")?, longest);
    Ok(())
}

#[test]
fn envelope_and_mseg_reverse_at_the_level_limit_with_shift() -> Result<(), Error> {
    for (variant, key, points) in [
        ("envelope", "envelope-editor", "handles"),
        ("mseg", "mseg-editor", "nodes"),
    ] {
        let (song, node) = document(variant, &configuration(variant)?)?;
        let mut mounted = mount(&song, &node)?;
        let (_, bounds) = editor(&mounted, key)?;
        let position =
            |m: &Mounted| -> Result<_, Error> { Ok(on_screen(&reported(m, points)?, bounds)?[1]) };
        let start = position(&mounted)?;
        let beyond = start.offset(0., -300.)?;
        let before = revision(&song);
        pointer(
            &mut mounted.ui,
            start,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut mounted.ui, beyond, PointerKind::Move)?;
        let top = position(&mounted)?;
        mounted.ui.native_modifiers(pert_ui::Modifiers {
            shift: true,
            ..Default::default()
        })?;
        let back = beyond.offset(0., 20.)?;
        pointer(&mut mounted.ui, back, PointerKind::Move)?;
        assert!(
            (position(&mounted)?.y() - top.y() - 2.).abs() < 0.5,
            "{variant}"
        );
        mounted.ui.native_modifiers(pert_ui::Modifiers::default())?;
        let end = back.offset(0., 10.)?;
        pointer(&mut mounted.ui, end, PointerKind::Move)?;
        assert!(
            (position(&mounted)?.y() - top.y() - 12.).abs() < 0.5,
            "{variant}"
        );
        assert_eq!(revision(&song), before);
        pointer(
            &mut mounted.ui,
            end,
            PointerKind::Release(PointerButton::Primary),
        )?;
        assert_eq!(revision(&song), before + 1);
    }
    Ok(())
}

/// Clicking an EQ handle without moving creates no edit and does not enable a
/// disabled band; dragging along one axis leaves the other axis (even when
/// authored past the plot bounds) untouched; pressing Escape cancels cleanly.
#[test]
fn eq_curve_editor_ignores_stationary_click_drags_one_axis_and_cancels_on_escape()
-> Result<(), Error> {
    let mut cfg = configuration("eq")?;
    cfg["bands"][0]["enabled"] = json!(false);
    cfg["bands"][2]["enabled"] = json!(true);
    cfg["bands"][2]["shape"] = json!("Bell");
    cfg["bands"][2]["frequency"] = json!(1000.0);
    cfg["bands"][2]["gain"] = json!(30.0);
    let (song, node) = document("eq", &cfg)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "eq-editor")?;
    let handles = on_screen(&reported(&mounted, "handles")?, bounds)?;
    assert_eq!(handles.len(), 6);

    // 1. Stationary click on disabled band 0 does nothing and leaves it disabled.
    let before = revision(&song);
    pointer(
        &mut mounted.ui,
        handles[0],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut mounted.ui,
        handles[0],
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before);
    assert_eq!(read_back(&song, &node, "/bands/0/enabled")?, json!(false));

    // 2. Stationary click on enabled band 2 also commits zero edits and preserves +30 dB gain.
    pointer(
        &mut mounted.ui,
        handles[2],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut mounted.ui,
        handles[2],
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before);
    assert_eq!(number(&song, &node, "/bands/2/gain")?, 30.0);

    // 3. Horizontal-only drag on band 2 changes frequency in one edit without altering gain.
    let to = handles[2].offset(28.0, 0.0)?;
    pointer(
        &mut mounted.ui,
        handles[2],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, to, PointerKind::Move)?;
    assert_eq!(revision(&song), before);
    pointer(
        &mut mounted.ui,
        to,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before + 1);
    let moved_freq = number(&song, &node, "/bands/2/frequency")?;
    assert!(
        moved_freq > 1050.0,
        "expected higher freq, got {moved_freq}"
    );
    assert_eq!(number(&song, &node, "/bands/2/gain")?, 30.0);

    // 4. Dragging disabled band 0 and pressing Escape cancels with zero edits.
    let handles = on_screen(&reported(&mounted, "handles")?, bounds)?;
    let rev_before_esc = revision(&song);
    pointer(
        &mut mounted.ui,
        handles[0],
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut mounted.ui,
        handles[0].offset(24.0, -10.0)?,
        PointerKind::Move,
    )?;
    Driver::new(&mut mounted.ui).key(KeyCode::Escape)?;
    assert_eq!(revision(&song), rev_before_esc);
    assert_eq!(read_back(&song, &node, "/bands/0/enabled")?, json!(false));
    Ok(())
}

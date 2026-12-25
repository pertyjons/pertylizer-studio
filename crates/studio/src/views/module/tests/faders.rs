use super::*;

fn mixer_handles(mounted: &Mounted) -> Result<Vec<pert_ui::Point>, Error> {
    let (bank, _) = editor(mounted, "faders")?;
    (0..9)
        .map(|i| {
            let control = mounted
                .ui
                .find(&bank, &[&format!("strip-{i}"), "scale", "level"])?
                .ok_or("missing fader")?;
            let rect = mounted.ui.bounds(&control)?.ok_or("fader bounds")?;
            Ok(rect.center())
        })
        .collect()
}

/// Faders replace the mixer's level table on the card; the tree keeps a row
/// for every level.
#[test]
fn a_fader_sets_its_level_and_the_tree_keeps_every_row() -> Result<(), Error> {
    let (song, node) = document("mixer", &configuration("mixer")?)?;
    let mut mounted = mount(&song, &node)?;
    let content = mounted
        .ui
        .find_descendant(&mounted.root, "content")?
        .ok_or("content")?;
    assert!(
        mounted
            .ui
            .find_descendant(&content, "table-inputs")?
            .is_none()
    );
    let tree = mounted
        .ui
        .find_descendant(&mounted.root, "tree")?
        .ok_or("tree")?;
    for index in 0..8 {
        let row = format!("input_levels-{index}");
        assert!(mounted.ui.find_descendant(&tree, &row)?.is_some(), "{row}");
    }
    assert!(mounted.ui.find_descendant(&tree, "master")?.is_some());
    let thumbs = mixer_handles(&mounted)?;
    assert_eq!(thumbs.len(), 9);
    let before = revision(&song);
    let level = number(&song, &node, "/input_levels/2")?;
    let up = thumbs[2].offset(0., -30.0)?;
    pointer(
        &mut mounted.ui,
        thumbs[2],
        PointerKind::Press(PointerButton::Primary),
    )?;
    for offset in [4., 9., 16., 21.] {
        let next = thumbs[2].offset(0., -offset)?;
        pointer(&mut mounted.ui, next, PointerKind::Move)?;
        assert_eq!(revision(&song), before);
    }
    pointer(&mut mounted.ui, up, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        up,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before + 1);
    assert!(number(&song, &node, "/input_levels/2")? > level);
    assert_eq!(number(&song, &node, "/input_levels/1")?, -0.25);
    Ok(())
}

/// A shape button and the arrow keys select a waveform, and the tree follows.
#[test]
fn a_waveform_button_selects_its_shape() -> Result<(), Error> {
    let (song, node) = document("lfo", &configuration("lfo")?)?;
    let mut mounted = mount(&song, &node)?;
    let content = mounted
        .ui
        .find_descendant(&mounted.root, "content")?
        .ok_or("content")?;
    assert!(mounted.ui.find_descendant(&content, "selector")?.is_none());
    let (shapes, bounds) = editor(&mounted, "waveform-editor")?;
    // The third button: 40 points wide with 6 between.
    let third = pert_ui::Point::new(bounds.x() + 2.0 * 46.0 + 20.0, bounds.y() + 15.0)?;
    pointer(
        &mut mounted.ui,
        third,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(
        &mut mounted.ui,
        third,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(read_back(&song, &node, "/waveform")?, json!("Sawtooth"));
    let mut driver = Driver::new(&mut mounted.ui);
    assert_eq!(
        driver.semantics(&shapes).map_err(|e| e.to_string())?.value,
        Some(SemanticValue::Text("Sawtooth".into()))
    );
    driver.key(KeyCode::ArrowRight).map_err(|e| e.to_string())?;
    driver.settle().map_err(|e| e.to_string())?;
    assert_eq!(read_back(&song, &node, "/waveform")?, json!("Square"));
    let tree = mounted
        .ui
        .find_descendant(&mounted.root, "tree")?
        .ok_or("tree")?;
    let row = mounted
        .ui
        .find_descendant(&tree, "waveform")?
        .ok_or("tree row")?;
    let select = mounted
        .ui
        .find_descendant(&row, "select")?
        .ok_or("tree list")?;
    assert!(matches!(
        Driver::new(&mut mounted.ui).semantics(&select).map_err(|e| e.to_string())?.value,
        Some(SemanticValue::Choice { label: Some(label), .. }) if label == "Square"
    ));
    Ok(())
}

/// An edit made elsewhere during a drag wins: the gesture is refused at
/// release instead of overwriting it, and the card says why.
#[test]
fn a_drag_does_not_overwrite_an_edit_made_meanwhile() -> Result<(), Error> {
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "envelope-editor")?;
    let decay = on_screen(&reported(&mounted, "handles")?, bounds)?[1];
    let to = decay.offset(24.0, 20.0)?;
    pointer(
        &mut mounted.ui,
        decay,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, to, PointerKind::Move)?;
    let expected = song.borrow().core.snapshot().revision().expected();
    song.borrow_mut()
        .write_field_json(expected, node.id, "/decay", "0.5")?;
    follow_node(&song, node.id)?;
    let before = revision(&song);
    pointer(
        &mut mounted.ui,
        to,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before, "the stale gesture was applied");
    assert_eq!(number(&song, &node, "/decay")?, 0.5);
    assert_eq!(number(&song, &node, "/sustain")?, 0.625);
    assert!(diagnostic(&mut mounted)?.contains("Stale"));
    Ok(())
}

/// A fader pressed and released in place writes nothing, even when its
/// field changed elsewhere meanwhile.
#[test]
fn an_unmoved_fader_writes_nothing() -> Result<(), Error> {
    let (song, node) = document("mixer", &configuration("mixer")?)?;
    let mut mounted = mount(&song, &node)?;
    let thumb = mixer_handles(&mounted)?[2];
    pointer(
        &mut mounted.ui,
        thumb,
        PointerKind::Press(PointerButton::Primary),
    )?;
    let expected = song.borrow().core.snapshot().revision().expected();
    song.borrow_mut()
        .write_field_json(expected, node.id, "/input_levels/2", "0.75")?;
    follow_node(&song, node.id)?;
    let before = revision(&song);
    pointer(
        &mut mounted.ui,
        thumb,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(revision(&song), before);
    assert_eq!(number(&song, &node, "/input_levels/2")?, 0.75);
    assert_eq!(diagnostic(&mut mounted)?, "");
    Ok(())
}

/// A handle dragged out of the graph and released there is no longer
/// highlighted afterwards.
#[test]
fn a_drag_released_outside_leaves_no_hover() -> Result<(), Error> {
    let (song, node) = document("envelope", &configuration("envelope")?)?;
    let mut mounted = mount(&song, &node)?;
    let (_, bounds) = editor(&mounted, "envelope-editor")?;
    let release = on_screen(&reported(&mounted, "handles")?, bounds)?[3];
    pointer(&mut mounted.ui, release, PointerKind::Move)?;
    assert_eq!(reported(&mounted, "hovered")?, "Release");
    let outside = pert_ui::Point::new(bounds.x() + bounds.width() + 30.0, release.y())?;
    pointer(
        &mut mounted.ui,
        release,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut mounted.ui, outside, PointerKind::Move)?;
    pointer(
        &mut mounted.ui,
        outside,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(reported(&mounted, "hovered")?, "");
    assert!(number(&song, &node, "/release")? > 0.25);
    Ok(())
}

/// Leaving the buttons returns the caption to the selected waveform.
#[test]
fn a_waveform_caption_forgets_a_button_the_pointer_left() -> Result<(), Error> {
    let (song, node) = document("lfo", &configuration("lfo")?)?;
    let mut mounted = mount(&song, &node)?;
    let selected = reported(&mounted, "selected")?;
    let (_, bounds) = editor(&mounted, "waveform-editor")?;
    let other = if selected == "Sawtooth" { 3.0 } else { 2.0 };
    let over = pert_ui::Point::new(bounds.x() + other * 46.0 + 20.0, bounds.y() + 15.0)?;
    pointer(&mut mounted.ui, over, PointerKind::Move)?;
    assert_ne!(reported(&mounted, "caption")?, selected);
    let away = pert_ui::Point::new(bounds.x() + 2.0, bounds.y() + bounds.height() + 200.0)?;
    pointer(&mut mounted.ui, away, PointerKind::Move)?;
    assert_eq!(reported(&mounted, "caption")?, selected);
    Ok(())
}

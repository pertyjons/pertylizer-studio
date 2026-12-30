use super::*;
use pert_ui::KeyChord;

fn enter(lab: &mut Lab, key: &str, text: &str) -> TestResult {
    let id = lab
        .ui
        .find_descendant(&lab.root, key)?
        .ok_or_else(|| format!("Missing {key}"))?;
    lab.ui.reveal(&id)?;
    lab.ui.focus(&id)?;
    // These are ordinary text fields. Focusing them starts editing.
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.type_text(text)?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

fn tab(lab: &mut Lab, key: &str) -> TestResult {
    let tabs = lab
        .ui
        .find_descendant(&lab.root, "music-tabs")?
        .ok_or("music tabs")?;
    lab.ui.reveal_child(&tabs, key)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn mode(lab: &mut Lab, index: usize) -> TestResult {
    let menu = lab
        .ui
        .find_descendant(&lab.root, "inspector-mode")?
        .ok_or("mode")?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    let items = driver.exposed_part(&menu, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

#[test]
fn inspector_follows_pins_and_edits_tracks_and_clips() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let layout = "arrangement-panels";
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    stripe(&mut lab, layout, "stripe-right")?;
    enter(&mut lab, "music-pattern-name", "Pulse")?;
    assert_eq!(lab.snapshot().document().data().patterns[0].name, "Pulse");
    let r = panel_bounds(&lab, layout, "timeline")?;
    let header = Point::new(r.x() + 22., r.y() + arrangement::TOP + 10.)?;
    Driver::new(&mut lab.ui).click_at(header)?;
    enter(&mut lab, "music-track-name", "Lead")?;
    tab(&mut lab, "mix")?;
    enter(&mut lab, "music-pan", "0.25")?;
    let snapshot = lab.snapshot();
    let perty_project::document::Track::Instrument(t) = &snapshot.document().data().tracks[0]
    else {
        return Err("track".into());
    };
    assert_eq!(t.metadata.name, "Lead");
    assert_eq!(t.mix.pan.as_f32(), 0.25);
    mode(&mut lab, 2)?;
    Driver::new(&mut lab.ui).click_at(header.offset(arrangement::LEFT, 0.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(
        lab.ui
            .find_descendant(&lab.root, "music-track-name")?
            .is_some()
    );
    mode(&mut lab, 0)?;
    let revision = lab.revision();
    enter(&mut lab, "music-clip-length", "0")?;
    assert_eq!(lab.revision(), revision);
    enter(&mut lab, "music-clip-start", "120")?;
    tab(&mut lab, "playback")?;
    enter(&mut lab, "music-gain", "0.75")?;
    let snapshot = lab.snapshot();
    let Placement::Pattern(p) = &snapshot.document().data().placements[0] else {
        return Err("clip".into());
    };
    assert_eq!(p.gain.as_gain().as_f32(), 0.75);
    assert_eq!(p.start.as_u64(), 120);
    enter(&mut lab, "music-gain", "-1")?;
    assert_eq!(lab.revision(), snapshot.revision());
    mode(&mut lab, 1)?;
    stripe(&mut lab, layout, "stripe-right")?;
    Driver::new(&mut lab.ui).click_at(header)?;
    Driver::new(&mut lab.ui).settle()?;
    reveal(&mut lab, "music-track-name")?;
    Ok(())
}

#[test]
fn inspector_preserves_advanced_notes_in_both_editors() -> TestResult {
    use perty_project::notes::{GlideFrom, GlideInterpolation, NoteExpression, NoteGlide};
    for (view, layout, key) in [
        (Workspace::Patterns, "patterns-panels", "note-editor"),
        (
            Workspace::Arrangement,
            "arrangement-panels",
            "embedded-roll",
        ),
    ] {
        let mut data = arrangement::lab()
            .map_err(app_error)?
            .core
            .snapshot()
            .document()
            .candidate();
        let n = &mut data.patterns[0].notes[0];
        n.legato = true;
        n.glide = Some(NoteGlide {
            from: GlideFrom::Pitch(perty_core::midi::MidiNote::C4),
            time: perty_core::units::Milliseconds::new(25.)?.try_into()?,
            interpolation: GlideInterpolation::Continuous,
        });
        n.expression = Some(NoteExpression {
            ghost: true,
            gate: None,
            probability: None,
            vibrato: None,
            accent: None,
        });
        let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
        open(&mut lab, view, key)?;
        stripe(&mut lab, layout, "stripe-right")?;
        let r = panel_bounds(&lab, layout, key)?;
        Driver::new(&mut lab.ui).click_at(Point::new(
            r.x() + roll::LEFT + (r.width() - roll::LEFT) * 0.5 / 16.,
            r.y() + roll::TOP + (r.height() - roll::TOP) * 12.5 / 13.,
        )?)?;
        Driver::new(&mut lab.ui).settle()?;
        let before = lab.snapshot();
        assert!(Bar::read(&before, before.document().data().patterns[0].id).is_ok());
        let mut expected = before.document().candidate();
        enter(&mut lab, "music-note-name", "D4")?;
        expected.patterns[0].notes[0].pitch = perty_core::midi::MidiNote::new(62)?;
        assert_eq!(lab.snapshot().document().data(), &expected);
        let roll = lab.ui.find_descendant(&lab.root, key)?.ok_or("roll")?;
        lab.ui.focus(&roll)?;
        lab.history(KeyChord::primary('z'))?;
        assert_eq!(lab.snapshot().document(), before.document());
        tab(&mut lab, "expression")?;
        reveal(&mut lab, "glide")?;
        tab(&mut lab, "ornament")?;
        lab.click("music-ornament")?;
        compact(&mut lab)?;
        reveal(&mut lab, "placement")?;
    }
    Ok(())
}

#[test]
fn inspector_multi_edit_is_atomic_and_undoable() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let layout = "patterns-panels";
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    stripe(&mut lab, layout, "stripe-right")?;
    let r = panel_bounds(&lab, layout, "note-editor")?;
    let point = |x: f32, y: f32| {
        Point::new(
            r.x() + roll::LEFT + (r.width() - roll::LEFT) * x / 16.,
            r.y() + roll::TOP + (r.height() - roll::TOP) * y / 13.,
        )
    };
    Driver::new(&mut lab.ui).click_at(point(0.5, 12.5)?)?;
    lab.ui
        .key_input(KeyCode::ShiftLeft, pert_ui::KeyAction::Press)?;
    Driver::new(&mut lab.ui).click_at(point(4.5, 8.5)?)?;
    lab.ui
        .key_input(KeyCode::ShiftLeft, pert_ui::KeyAction::Release)?;
    Driver::new(&mut lab.ui).settle()?;
    let before = lab.snapshot();
    enter(&mut lab, "music-duration", "2/1")?;
    assert_eq!(lab.revision(), before.revision());
    enter(&mut lab, "music-duration", "1/4")?;
    let mut expected = before.document().candidate();
    for note in &mut expected.patterns[0].notes[..2] {
        note.duration = Some(perty_project::notes::TickSpan::new(960));
    }
    assert_eq!(lab.snapshot().document().data(), &expected);
    let roll = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("roll")?;
    lab.ui.focus(&roll)?;
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), before.document());
    Ok(())
}

#[test]
fn independent_copy_retains_performance_details_and_undo_restores_source() -> TestResult {
    use perty_project::notes::{
        Ornament, OrnamentDynamics, OrnamentHitCount, OrnamentPlacement, OrnamentSpacing, TickSpan,
    };
    let mut data = arrangement::lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    let n = &mut data.patterns[0].notes[0];
    n.legato = true;
    n.ornament = Some(Ornament {
        count: OrnamentHitCount::new(3),
        spacing: TickSpan::new(0),
        spacing_curve: OrnamentSpacing::Accelerate,
        dynamics: OrnamentDynamics::Crescendo,
        placement: OrnamentPlacement::OnBeat,
        pitch_offset: perty_core::units::Semitones::new(1.)?.try_into()?,
        grace_gate: perty_project::sampling::UnitValue::MAX,
    });
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let before = lab.snapshot();
    lab.click("independent")?;
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?)?;
    Driver::new(&mut lab.ui).settle()?;
    let after = lab.snapshot();
    let [Placement::Pattern(clip)] = after.document().data().placements.as_slice() else {
        return Err("copy".into());
    };
    let copy = after
        .document()
        .data()
        .patterns
        .iter()
        .find(|p| p.id == clip.pattern)
        .ok_or("pattern")?;
    let source = &before.document().data().patterns[0];
    assert_ne!(source.id, copy.id);
    for (old, new) in source.note_order.iter().zip(&copy.note_order) {
        let mut expected = source
            .notes
            .iter()
            .find(|n| n.id == *old)
            .ok_or("source")?
            .clone();
        assert_ne!(*old, *new);
        expected.id = *new;
        assert_eq!(copy.notes.iter().find(|n| n.id == *new), Some(&expected));
    }
    assert_eq!(source.note_order.len(), copy.note_order.len());
    lab.history(KeyChord::primary('z'))?;
    // Undo removes the copy without recycling the newly allocated identities.
    let mut restored = before.document().candidate();
    restored.allocation = after.document().data().allocation.clone();
    assert_eq!(lab.snapshot().document().data(), &restored);
    Ok(())
}

#[test]
fn auto_open_waits_for_velocity_release_and_ignores_deselection() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let layout = "patterns-panels";
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("note-editor-velocities")?;
    stripe(&mut lab, layout, "stripe-right")?;
    mode(&mut lab, 1)?;
    stripe(&mut lab, layout, "stripe-right")?;
    let r = panel_bounds(&lab, layout, "note-editor")?;
    let start = Point::new(r.x() + roll::LEFT + 6., r.y() + r.height() - 48.)?;
    let end = start.offset(0., 21.)?;
    let button = PointerButton::Primary;
    let before = lab.revision();
    pointer(&mut lab.ui, start, PointerKind::Press(button))?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(r, panel_bounds(&lab, layout, "note-editor")?);
    assert_eq!(before, lab.revision());
    pointer(&mut lab.ui, end, PointerKind::Release(button))?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(
        lab.snapshot().document().data().patterns[0].notes[0]
            .velocity
            .as_unit()
            .as_normalized()
            .as_f32(),
        0.5
    );
    reveal(&mut lab, "music-velocity")?;
    stripe(&mut lab, layout, "stripe-right")?;
    let roll = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("roll")?;
    lab.ui.focus(&roll)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(r, panel_bounds(&lab, layout, "note-editor")?);
    let id = lab.snapshot().document().data().patterns[1].id;
    let key = format!("patterns-pattern-{}", id.as_u64());
    let name = panel_bounds(&lab, &key, "name")?;
    Driver::new(&mut lab.ui).click_at(name.center())?;
    Driver::new(&mut lab.ui).settle()?;
    reveal(&mut lab, "music-pattern-name")?;
    Ok(())
}

#[test]
fn independent_copy_refuses_shared_note_graph_but_link_is_available() -> TestResult {
    check_graph_copy(false)?;
    check_graph_copy(true)
}

fn check_graph_copy(on_pattern: bool) -> TestResult {
    let mut data = arrangement::lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    let graph = Some(data.note_graphs[0].id);
    if on_pattern {
        data.patterns[0].note_graph = graph;
    } else {
        data.patterns[0].notes[0].note_graph = graph;
    }
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let at = Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?;
    let before = lab.snapshot();
    lab.click("independent")?;
    Driver::new(&mut lab.ui).click_at(at)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.revision(), before.revision());
    let status = lab
        .ui
        .find_descendant(&lab.root, "placement-status")?
        .ok_or("message")?;
    assert!(
        Driver::new(&mut lab.ui)
            .semantics(&status)?
            .name
            .is_some_and(|s| s.contains("note graphs"))
    );
    lab.click("independent")?;
    Driver::new(&mut lab.ui).click_at(at)?;
    let after = lab.snapshot();
    let [Placement::Pattern(clip)] = after.document().data().placements.as_slice() else {
        return Err("link".into());
    };
    assert_eq!(clip.pattern, before.document().data().patterns[0].id);
    Ok(())
}

#[test]
fn inspector_cannot_move_a_clip_onto_an_existing_zero_length_start() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let at = Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?;
    Driver::new(&mut lab.ui).click_at(at)?;
    let mut data = lab.snapshot().document().candidate();
    let Placement::Pattern(p) = &mut data.placements[0] else {
        return Err("clip".into());
    };
    p.length_override = Some(perty_project::notes::TickSpan::new(0));
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    Driver::new(&mut lab.ui).click_at(at.offset((r.width() - arrangement::LEFT) / 4., 0.)?)?;
    stripe(&mut lab, "arrangement-panels", "stripe-right")?;
    let before = lab.snapshot();
    assert_eq!(before.document().data().placements.len(), 2);
    enter(&mut lab, "music-clip-start", "0")?;
    assert_eq!(before.revision(), lab.revision());
    Ok(())
}

fn select_choice(lab: &mut Lab, key: &str, index: usize) -> TestResult {
    let id = lab
        .ui
        .find_descendant(&lab.root, key)?
        .ok_or_else(|| format!("Missing {key}"))?;
    lab.ui.reveal(&id)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    let trigger = driver.exposed_part(&id, "control")?;
    let items = driver.exposed_part(&id, "options")?;
    driver.click(&trigger)?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

#[test]
fn inspector_edits_per_note_legato_glide_vibrato_and_renders_arrangement() -> TestResult {
    use perty_project::notes::{GlideFrom, GlideInterpolation, NoteExpression, VibratoShape};

    let mut data = arrangement::lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    let authority = perty_project::authoring::AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let placement_id = batch.allocate().map_err(|e| e.to_string())?;
    data.placements.push(Placement::Pattern(
        perty_project::timeline::PatternPlacement {
            id: placement_id,
            track: data.tracks[0].id(),
            pattern: data.patterns[0].id,
            start: perty_project::automation::SongTick::new(0),
            length_override: None,
            loop_mode: perty_project::timeline::LoopMode::Clip,
            transpose: perty_project::values::Transpose::try_from(
                perty_core::units::Semitones::ZERO,
            )?,
            gain: perty_project::values::LinearGain::try_from(perty_core::units::Gain::UNITY)?,
            node_bindings: Vec::new(),
        },
    ));
    data.allocation = batch
        .candidate_snapshot(&authority)
        .map_err(|e| e.to_string())?;
    data.patterns[0].notes[0].expression = Some(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: true,
        probability: None,
    });
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    stripe(&mut lab, "patterns-panels", "stripe-right")?;
    let r = panel_bounds(&lab, "patterns-panels", "note-editor")?;
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + roll::LEFT + (r.width() - roll::LEFT) * 0.5 / 16.,
        r.y() + roll::TOP + (r.height() - roll::TOP) * 12.5 / 13.,
    )?)?;
    Driver::new(&mut lab.ui).settle()?;
    tab(&mut lab, "expression")?;

    // 1. Toggle Legato on and verify ghost expression is preserved.
    lab.click("music-legato")?;
    let snap = lab.snapshot();
    let note = &snap.document().data().patterns[0].notes[0];
    assert!(note.legato);
    assert!(note.expression.as_ref().is_some_and(|e| e.ghost));

    // 2. Enable Glide and edit source, time, and interpolation; reject out-of-range offset.
    lab.click("music-glide")?;
    enter(&mut lab, "music-glide-from", "C4")?;
    enter(&mut lab, "music-time", "120")?;
    select_choice(&mut lab, "music-curve", 1)?; // Stepped
    let snap = lab.snapshot();
    let glide = snap.document().data().patterns[0].notes[0]
        .glide
        .as_ref()
        .ok_or("expected glide")?;
    assert_eq!(glide.from, GlideFrom::Pitch(perty_core::midi::MidiNote::C4));
    assert_eq!(glide.time.as_milliseconds().as_f32(), 120.0);
    assert_eq!(glide.interpolation, GlideInterpolation::Stepped);

    let before_invalid = lab.revision();
    enter(&mut lab, "music-glide-from", "200")?;
    assert_eq!(lab.revision(), before_invalid);

    // Reject a named source pitch that exceeds the engine's +/-96 st glide limit (C4 -> C-1 = -60 ok,
    // check C0 -> G9 = +115 st fails on a low note).
    let mut low_data = snap.document().candidate();
    low_data.patterns[0].notes[0].pitch = perty_core::midi::MidiNote::new(12)?; // C0
    let mut low_lab = Lab::mount(Song::of(low_data).map_err(app_error)?)?;
    open(&mut low_lab, Workspace::Patterns, "note-editor")?;
    stripe(&mut low_lab, "patterns-panels", "stripe-right")?;
    // Select note 0 via Pattern Inspector -> Notes page since C0 is below default roll octave.
    tab(&mut low_lab, "notes")?;
    let note_id = low_lab.snapshot().document().data().patterns[0].notes[0].id;
    low_lab.click(&format!("inspect-note-{}", note_id.as_u64()))?;
    tab(&mut low_lab, "expression")?;
    let before_pitch_oob = low_lab.revision();
    enter(&mut low_lab, "music-glide-from", "G9")?;
    assert_eq!(low_lab.revision(), before_pitch_oob);

    // 3. Enable Vibrato, edit waveform/rate/depth/fade-in, and reject out-of-range rate.
    lab.click("music-vibrato")?;
    select_choice(&mut lab, "music-shape", 1)?; // Triangle
    enter(&mut lab, "music-rate", "6.5")?;
    enter(&mut lab, "music-depth", "-1.5")?;
    enter(&mut lab, "music-delay", "200")?;
    let snap = lab.snapshot();
    let vib = snap.document().data().patterns[0].notes[0]
        .expression
        .as_ref()
        .and_then(|e| e.vibrato.as_ref())
        .ok_or("expected vibrato")?;
    assert_eq!(vib.shape, VibratoShape::Triangle);
    assert_eq!(vib.rate.as_hertz().as_f32(), 6.5);
    assert_eq!(vib.depth.as_semitones().as_f32(), -1.5);
    assert_eq!(vib.delay.as_milliseconds().as_f32(), 200.0);

    let before_invalid = lab.revision();
    enter(&mut lab, "music-rate", "150")?;
    assert_eq!(lab.revision(), before_invalid);

    // 4. Arrangement playback renders cleanly with the edited per-note articulations.
    let preview = perty_render::owned_patch::jobs::ArrangementPreview::prepare(
        &snap,
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
        || false,
    )
    .map_err(|e| format!("arrangement preview failed: {e}"))?
    .ok_or("arrangement preview cancelled")?;
    assert!(
        preview.stereo().iter().any(|f| f[0].abs() > 1e-4),
        "expected audible arrangement preview with articulated note"
    );

    // 5. Disabling vibrato keeps unrelated ghost flag intact.
    lab.click("music-vibrato")?;
    let snap = lab.snapshot();
    let expr = snap.document().data().patterns[0].notes[0]
        .expression
        .as_ref()
        .ok_or("ghost expression must be preserved")?;
    assert!(expr.vibrato.is_none());
    assert!(expr.ghost);

    // 6. Disabling vibrato on a plain note normalizes expression back to None.
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + roll::LEFT + (r.width() - roll::LEFT) * 4.5 / 16.,
        r.y() + roll::TOP + (r.height() - roll::TOP) * 8.5 / 13.,
    )?)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("music-vibrato")?;
    assert!(
        lab.snapshot().document().data().patterns[0].notes[1]
            .expression
            .as_ref()
            .and_then(|e| e.vibrato.as_ref())
            .is_some()
    );
    lab.click("music-vibrato")?;
    assert!(
        lab.snapshot().document().data().patterns[0].notes[1]
            .expression
            .is_none()
    );
    Ok(())
}

#[test]
fn inspector_multi_note_articulation_is_atomic_and_undoable() -> TestResult {
    let mut data = arrangement::lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    data.patterns[0].notes[0].legato = true;
    data.patterns[0].notes[0].expression = Some(perty_project::notes::NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: Some(perty_project::sampling::UnitValue::try_from(0.3)?),
    });
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    stripe(&mut lab, "patterns-panels", "stripe-right")?;
    let r = panel_bounds(&lab, "patterns-panels", "note-editor")?;
    let point = |x: f32, y: f32| {
        Point::new(
            r.x() + roll::LEFT + (r.width() - roll::LEFT) * x / 16.,
            r.y() + roll::TOP + (r.height() - roll::TOP) * y / 13.,
        )
    };
    Driver::new(&mut lab.ui).click_at(point(0.5, 12.5)?)?;
    lab.ui
        .key_input(KeyCode::ShiftLeft, pert_ui::KeyAction::Press)?;
    Driver::new(&mut lab.ui).click_at(point(4.5, 8.5)?)?;
    lab.ui
        .key_input(KeyCode::ShiftLeft, pert_ui::KeyAction::Release)?;
    Driver::new(&mut lab.ui).settle()?;
    tab(&mut lab, "expression")?;

    let before = lab.snapshot();
    // Mixed legato toggle (note 0 = true, note 1 = false) sets both to true in one undo step.
    lab.click("music-legato")?;
    assert!(
        lab.snapshot().document().data().patterns[0].notes[..2]
            .iter()
            .all(|n| n.legato)
    );
    let roll = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("roll")?;
    lab.ui.focus(&roll)?;
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), before.document());

    // Multi-note glide toggle + time update applies atomically across both notes.
    lab.click("music-glide")?;
    enter(&mut lab, "music-time", "80")?;
    let snap = lab.snapshot();
    for note in &snap.document().data().patterns[0].notes[..2] {
        let glide = note.glide.as_ref().ok_or("expected glide on both notes")?;
        assert_eq!(glide.time.as_milliseconds().as_f32(), 80.0);
    }

    // A level that only one of them has is shown as mixed, and a typed one goes to both.
    let level = |lab: &Lab, i: usize| {
        lab.snapshot().document().data().patterns[0].notes[i]
            .expression
            .as_ref()
            .and_then(|e| e.probability)
            .map(|v| v.as_normalized().as_f32())
    };
    let before = lab.snapshot();
    assert_eq!((level(&lab, 0), level(&lab, 1)), (Some(0.3), None));
    let shown = |lab: &mut Lab, key: &str| -> Result<String, Box<dyn std::error::Error>> {
        let id = lab.ui.find_descendant(&lab.root, key)?.ok_or("field")?;
        Ok(format!("{:?}", Driver::new(&mut lab.ui).semantics(&id)?))
    };
    assert!(shown(&mut lab, "music-chance-level")?.contains('—'));
    lab.click("music-chance")?;
    assert_eq!((level(&lab, 0), level(&lab, 1)), (Some(0.3), Some(0.5)));
    lab.ui.focus(&roll)?;
    lab.history(KeyChord::primary('z'))?;
    enter(&mut lab, "music-chance-level", "25")?;
    assert_eq!((level(&lab, 0), level(&lab, 1)), (Some(0.25), Some(0.25)));
    let typed = lab.revision();
    for wrong in ["101", "-1", "often"] {
        enter(&mut lab, "music-chance-level", wrong)?;
        assert_eq!(lab.revision(), typed);
    }
    let edited = lab.snapshot();
    lab.ui.focus(&roll)?;
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), before.document());
    lab.history(KeyChord::primary('z').shifted())?;
    assert_eq!(lab.snapshot().document(), edited.document());
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("expression.ptz.zip");
    let saved = lab.session.owner.borrow().save_native(&path);
    assert!(matches!(
        saved.map_err(app_error)?,
        crate::song::SaveOutcome::Durable
    ));
    let reopened = Song::open_native(&path).map_err(app_error)?;
    assert_eq!(reopened.core.snapshot().document(), edited.document());

    lab.click("music-ghost")?;
    lab.click("music-accent")?;
    lab.click("music-gate")?;
    for note in &lab.snapshot().document().data().patterns[0].notes[..2] {
        let expression = note.expression.as_ref().ok_or("expression")?;
        assert!(expression.ghost);
        assert_eq!(expression.accent.map(|v| v.as_gain().as_f32()), Some(1.25));
        assert_eq!(
            expression.gate.map(|v| v.as_normalized().as_f32()),
            Some(0.5)
        );
    }
    enter(&mut lab, "music-accent-level", "150")?;
    let typed = lab.revision();
    enter(&mut lab, "music-gate-level", "150")?;
    assert_eq!(lab.revision(), typed);
    Ok(())
}

#[test]
fn inspector_edits_every_part_of_an_ornament() -> TestResult {
    use perty_project::notes::{Ornament, OrnamentDynamics, OrnamentPlacement, OrnamentSpacing};
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    stripe(&mut lab, "patterns-panels", "stripe-right")?;
    let roll = lab.ui.find_descendant(&lab.root, "note-editor")?;
    let roll = roll.ok_or("roll")?;
    lab.ui.focus(&roll)?;
    Driver::new(&mut lab.ui).chord(KeyChord::primary('a'), KeyCode::KeyA)?;
    tab(&mut lab, "ornament")?;
    let before = lab.snapshot();
    let ornaments = |lab: &Lab| -> Vec<Option<Ornament>> {
        let snapshot = lab.snapshot();
        let notes = &snapshot.document().data().patterns[0].notes;
        notes.iter().map(|n| n.ornament.clone()).collect()
    };
    lab.click("music-ornament")?;
    assert!(ornaments(&lab).iter().all(Option::is_some));
    enter(&mut lab, "music-hits", "5")?;
    enter(&mut lab, "music-spacing", "0")?;
    enter(&mut lab, "music-offset", "-2")?;
    enter(&mut lab, "music-grace-gate", "35")?;
    let typed = lab.revision();
    for (field, wrong) in [
        ("music-hits", "65"),
        ("music-spacing", "-1"),
        ("music-offset", "0.5"),
        ("music-offset", "100"),
        ("music-grace-gate", "101"),
    ] {
        enter(&mut lab, field, wrong)?;
        assert_eq!(lab.revision(), typed, "{field} {wrong}");
    }
    for (field, index) in [
        ("music-spacing-curve", 1),
        ("music-dynamics", 2),
        ("music-placement", 0),
    ] {
        reveal(&mut lab, field)?;
        let select = lab.ui.find_descendant(&lab.root, field)?.ok_or(field)?;
        let mut driver = Driver::new(&mut lab.ui);
        let control = driver.exposed_part(&select, "control")?;
        let options = driver.exposed_part(&select, "options")?;
        driver.click(&control)?;
        driver.click_item(&options, index)?;
    }
    for ornament in ornaments(&lab) {
        let ornament = ornament.ok_or("ornament")?;
        assert_eq!((ornament.count.as_u32(), ornament.spacing.as_u64()), (5, 0));
        assert_eq!(ornament.pitch_offset.as_semitones().as_f32(), -2.);
        assert_eq!(ornament.grace_gate.as_normalized().as_f32(), 0.35);
        assert_eq!(ornament.spacing_curve, OrnamentSpacing::Accelerate);
        assert_eq!(ornament.dynamics, OrnamentDynamics::Decrescendo);
        assert_eq!(ornament.placement, OrnamentPlacement::LeadIn);
    }
    // The first note starts with the pattern, so its four grace notes are not heard.
    let early = lab.ui.find_descendant(&lab.root, "early")?;
    assert!(early.is_some());
    lab.ui.focus(&roll)?;
    for _ in 0..8 {
        lab.history(KeyChord::primary('z'))?;
    }
    assert_eq!(lab.snapshot().document(), before.document());
    Ok(())
}

use super::*;

#[test]
fn arrangement_transport_loops_finishes_and_retires_stale_playback() -> TestResult {
    use crate::app::{
        arrangement,
        preview::Workspace,
        workspace::{Editor, Visit},
    };
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("play")?;
    lab.wait("Place a pattern")?;
    let id = lab
        .ui
        .find_descendant(&lab.root, "timeline")?
        .ok_or("timeline")?;
    let r = lab.ui.bounds(&id)?.ok_or("bounds")?;
    let point = Point::new(
        r.x() + arrangement::LEFT + 10.,
        r.y() + arrangement::TOP + 10.,
    )?;
    for kind in [
        PointerKind::Press(PointerButton::Primary),
        PointerKind::Release(PointerButton::Primary),
    ] {
        pointer(&mut lab.ui, point, kind)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    let revision = lab.snapshot().revision();
    let position = lab.session.audition.position();
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement · No audio output")?;
    lab.ui.cancel_input()?;
    lab.click("keyboard-hold")?;
    assert!(lab.session.audition.hold().get()?);
    global_tools::click(&mut lab.ui, &lab.root, "Keyboard")?;
    assert!(!lab.session.audition.hold().get()?);
    assert!(lab.session.audition.playing_arrangement());
    let until = Instant::now() + Duration::from_secs(5);
    let mut previous = 0;
    loop {
        Driver::new(&mut lab.ui).settle()?;
        if let Some(tick) = position.get()? {
            if tick.as_u64() < previous {
                break;
            }
            previous = tick.as_u64();
        }
        assert!(Instant::now() < until, "playhead did not wrap");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(previous > crate::app::phrase::BAR.as_u64() / 2);
    lab.click("loop-song")?;
    lab.wait("Arrangement finished")?;
    assert_eq!(position.get()?, None);
    assert_eq!(revision, lab.snapshot().revision());
    for key in ["stop", "audition-panic"] {
        lab.click("play")?;
        lab.wait("Playing arrangement")?;
        lab.click(key)?;
        lab.wait("Preview stopped")?;
        assert_eq!(position.get()?, None);
    }
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    lab.history(pert_ui::KeyChord::primary('z'))?;
    lab.wait("Project changed")?;
    assert_eq!(position.get()?, None);
    assert!(lab.snapshot().document().data().placements.is_empty());
    lab.history(pert_ui::KeyChord::primary('z').shifted())?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    replace_document(&mut lab)?;
    lab.wait("Preview stopped")?;
    assert!(!lab.session.audition.playing_arrangement());
    assert_eq!(position.get()?, None);
    Ok(())
}

#[test]
fn arrangement_live_edit_swaps_and_retains_last_valid_plan_on_error() -> TestResult {
    use crate::app::{
        arrangement,
        preview::Workspace,
        workspace::{Editor, Visit},
    };
    use perty_project::graph::NodeDefinition;
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;

    // Place a pattern in Arrangement and start looping playback.
    let id = lab
        .ui
        .find_descendant(&lab.root, "timeline")?
        .ok_or("timeline")?;
    let r = lab.ui.bounds(&id)?.ok_or("bounds")?;
    let point = Point::new(
        r.x() + arrangement::LEFT + 10.,
        r.y() + arrangement::TOP + 10.,
    )?;
    for kind in [
        PointerKind::Press(PointerButton::Primary),
        PointerKind::Release(PointerButton::Primary),
    ] {
        pointer(&mut lab.ui, point, kind)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;

    // 1. Live edit to a patch parameter during arrangement playback swaps seamlessly
    //    without stopping playback.
    let osc_node = lab.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Oscillator(_)))
        .map(|n| n.id)
        .ok_or("missing oscillator")?;
    // 1a. Live quantum-rate edit (oscillator /level) applies on the zero-recompile lane.
    let before_rev = lab.snapshot().revision().ordinal().as_u64();
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(revision.expected(), osc_node, "/level", "0.25")
            .map_err(app_error)?;
    }
    let live_rev = lab.snapshot().revision().ordinal().as_u64();
    assert!(live_rev > before_rev, "field write must advance revision");
    lab.wait("level 0.25 applied")?;
    assert!(lab.session.audition.playing_arrangement());

    // 1b. Structural edit (oscillator /waveform) swaps seamlessly via background compilation
    //     and one-quantum crossfade without stopping playback.
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(revision.expected(), osc_node, "/waveform", "\"Square\"")
            .map_err(app_error)?;
    }
    let updated_rev = lab.snapshot().revision().ordinal().as_u64();
    assert!(updated_rev > live_rev);
    lab.wait(&format!("Arrangement · revision {updated_rev}"))?;
    assert!(lab.session.audition.playing_arrangement());

    // 2. Setting filter cutoff at or above the active device's Nyquist (24 kHz at 48 kHz)
    //    is valid in the rate-independent document, so compilation of the replacement fails,
    //    playback retains the last-valid-plan, and a non-fatal warning is surfaced.
    let filter_node = lab.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .map(|n| n.id)
        .ok_or("missing filter")?;
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(revision.expected(), filter_node, "/cutoff", "24000")
            .map_err(app_error)?;
    }
    lab.wait("Edit pending ·")?;
    assert!(lab.session.audition.playing_arrangement());

    // 3. Undoing restores the cable, swaps the repaired arrangement in, and clears the warning.
    lab.history(pert_ui::KeyChord::primary('z'))?;
    let repaired_rev = lab.snapshot().revision().ordinal().as_u64();
    lab.wait(&format!("Arrangement · revision {repaired_rev}"))?;
    assert!(lab.session.audition.playing_arrangement());
    assert!(
        !lab.session
            .audition
            .status()
            .get()?
            .contains("Edit pending")
    );

    lab.click("stop")?;
    lab.wait("Preview stopped")?;
    Ok(())
}

#[test]
fn live_parameters_and_drag_preview_work_in_pattern_loop_and_arrangement() -> TestResult {
    use crate::app::{
        arrangement,
        preview::Workspace,
        workspace::{Editor, Visit},
    };
    use perty_project::{
        authoring::operations::{ProjectOperation, RoutingEdit},
        graph::NodeDefinition,
        sampling::UnitValue,
    };
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    // 1. Pattern Loop supports live parameter edits without restarting the loop.
    let pattern_id = lab.snapshot().document().data().patterns[0].id;
    let (instrument_id, filter_node, channel_id) = {
        let snap = lab.snapshot();
        let inst = &snap.document().data().instruments[0];
        let filter = inst
            .patch
            .graph
            .nodes
            .iter()
            .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
            .map(|n| n.id)
            .ok_or("missing filter")?;
        (inst.id, filter, inst.channel.id)
    };
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Object(crate::app::shell::objects::Object::Pattern(pattern_id)),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("loop-bar")?;
    lab.wait("Rendering Pattern")?;
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(revision.expected(), filter_node, "/resonance", "0.6")
            .map_err(app_error)?;
    }
    crate::song::follow_field(&lab.session.owner, filter_node, "/resonance").map_err(app_error)?;
    lab.wait("resonance 0.6 applied")?;
    // A subsequent note edit must use the live patch and the same loop clock.
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Object(crate::app::shell::objects::Object::Pattern(pattern_id)),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    let before = lab.revision();
    for code in [KeyCode::Home, KeyCode::ArrowRight, KeyCode::Minus] {
        Driver::new(&mut lab.ui).key(code)?;
    }
    assert_ne!(before, lab.revision());
    lab.wait(&format!("revision {}", lab.revision().ordinal().as_u64()))?;
    assert!(lab.session.audition.looping());
    lab.click("stop")?;
    lab.wait("Preview stopped")?;

    // 2. Arrangement playback supports live ChannelMix volume edits + Escape drag-preview
    //    on a non-cutoff dial without modifying document history.
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    let id = lab
        .ui
        .find_descendant(&lab.root, "timeline")?
        .ok_or("timeline")?;
    let r = lab.ui.bounds(&id)?.ok_or("bounds")?;
    let point = Point::new(
        r.x() + arrangement::LEFT + 10.,
        r.y() + arrangement::TOP + 10.,
    )?;
    for kind in [
        PointerKind::Press(PointerButton::Primary),
        PointerKind::Release(PointerButton::Primary),
    ] {
        pointer(&mut lab.ui, point, kind)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;

    // Live ChannelMix volume update applies on the zero-recompile lane.
    {
        let mut song = lab.session.owner.borrow_mut();
        let mut mix = song.core.snapshot().document().data().instruments[0]
            .channel
            .mix
            .clone();
        mix.volume = UnitValue::try_from(0.5)?;
        song.apply(ProjectOperation::Routing(RoutingEdit::SetChannelMix {
            instrument: instrument_id,
            channel: channel_id,
            mix,
        }))
        .map_err(app_error)?;
    }
    lab.wait("volume 0.5 applied")?;
    assert!(lab.session.audition.playing_arrangement());

    // A sound-neutral edit (renaming an instrument) and a duplicate Play press must
    // keep the running arrangement synchronized so the next parameter edit stays live.
    {
        let mut song = lab.session.owner.borrow_mut();
        song.apply(ProjectOperation::Instrument(
            perty_project::authoring::operations::InstrumentEdit::SetProperty {
                instrument: instrument_id,
                property: perty_project::authoring::operations::InstrumentProperty::Name(
                    "Saw Lead".into(),
                ),
            },
        ))
        .map_err(app_error)?;
    }
    lab.click("play")?;
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(revision.expected(), filter_node, "/resonance", "0.55")
            .map_err(app_error)?;
    }
    crate::song::follow_field(&lab.session.owner, filter_node, "/resonance").map_err(app_error)?;
    lab.wait("resonance 0.55 applied")?;
    assert!(lab.session.audition.playing_arrangement());

    // Live drag-preview via the real filter resonance dial on the instrument patch canvas
    // previews during arrangement playback and restores on Escape without changing document history.
    lab.session
        .nav
        .show(&mut lab.ui, Editor::Patch, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    let rev_before_drag = lab.snapshot().revision();
    let card_key = format!("node-{}", filter_node.as_u64());
    let card = lab
        .ui
        .find_descendant(&lab.root, &card_key)?
        .ok_or("filter card")?;
    let knob = within(&lab.ui, &card, "resonance", "knob")?.ok_or("resonance knob")?;
    let inspected = ui_pilot::inspect(&lab.ui, &knob)?;
    let r = lab.ui.bounds(&knob)?.ok_or("resonance bounds")?;
    assert!(
        inspected.visible,
        "resonance knob not visible: bounds={r:?}, details={:?}",
        inspected.details
    );
    let start = r.center();
    let end = start.offset(0., -18.)?;
    pointer(
        &mut lab.ui,
        start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    lab.wait("resonance")?;
    lab.wait("preview")?;
    assert_eq!(lab.snapshot().revision(), rev_before_drag);
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    lab.wait("resonance 0.55 restored")?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(lab.snapshot().revision(), rev_before_drag);
    assert!(lab.session.audition.playing_arrangement());

    // Dragging cutoff through a valid preview and committing above Nyquist must restore
    // the pre-drag valid cutoff on the running plan instead of stopping arrangement playback.
    let cutoff_knob = within(&lab.ui, &card, "cutoff", "knob")?.ok_or("cutoff knob")?;
    let cutoff_rect = lab.ui.bounds(&cutoff_knob)?.ok_or("cutoff bounds")?;
    let cutoff_start = cutoff_rect.center();
    let cutoff_mid = cutoff_start.offset(0., -16.)?;
    pointer(
        &mut lab.ui,
        cutoff_start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, cutoff_mid, PointerKind::Move)?;
    lab.wait("Hz preview")?;
    lab.session
        .audition
        .simulate_preview_rate(perty_core::units::DeviceSampleRate::new(32_000)?);
    let cutoff_high = cutoff_mid.offset(0., -800.)?;
    pointer(&mut lab.ui, cutoff_high, PointerKind::Move)?;
    lab.wait("At or above Nyquist")?;
    pointer(
        &mut lab.ui,
        cutoff_high,
        PointerKind::Release(PointerButton::Primary),
    )?;
    // A restore acknowledgement can replace the revision label in the same frame.
    // Wait for the installed snapshot.
    let committed = lab.snapshot().revision();
    assert_ne!(committed, rev_before_drag);
    lab.wait_for("committed arrangement revision", |session, _| {
        session.audition.running_revision() == Some(committed)
    })?;
    assert!(lab.session.audition.playing_arrangement());

    // After a failed above-Nyquist cutoff commit retains the last valid plan (20000 Hz at 48 kHz),
    // starting another valid cutoff drag and pressing Escape restores the running arrangement's
    // valid baseline instead of leaving the abandoned preview audible.
    lab.session
        .audition
        .simulate_preview_rate(perty_core::units::DeviceSampleRate::DVD_QUALITY);
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(revision.expected(), filter_node, "/cutoff", "24000")
            .map_err(app_error)?;
    }
    crate::song::follow_field(&lab.session.owner, filter_node, "/cutoff").map_err(app_error)?;
    lab.wait("Edit pending ·")?;
    let cutoff_low = cutoff_start.offset(0., 80.)?;
    pointer(
        &mut lab.ui,
        cutoff_start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, cutoff_low, PointerKind::Move)?;
    lab.wait("Hz preview")?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    lab.wait("Cutoff 20000 Hz restored")?;
    pointer(
        &mut lab.ui,
        cutoff_low,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(lab.session.audition.playing_arrangement());

    lab.click("stop")?;
    lab.wait("Preview stopped")?;
    Ok(())
}

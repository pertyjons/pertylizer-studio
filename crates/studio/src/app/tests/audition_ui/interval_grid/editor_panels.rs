//! Exercise panel layout through the mounted Studio shell.
use super::*;

fn panel_bounds(
    lab: &Lab,
    layout: &str,
    key: &str,
) -> Result<pert_ui::Rect, Box<dyn std::error::Error>> {
    let parent = lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?;
    let child = lab.ui.find_descendant(&parent, key)?.ok_or("panel child")?;
    Ok(lab.ui.bounds(&child)?.ok_or("panel bounds")?)
}

fn stripe(lab: &mut Lab, layout: &str, key: &str) -> TestResult {
    let parent = lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?;
    let child = lab.ui.find_descendant(&parent, key)?.ok_or("stripe")?;
    lab.ui.reveal(&child)?;
    Driver::new(&mut lab.ui).settle()?;
    let r = panel_bounds(lab, layout, key)?;
    Driver::new(&mut lab.ui).click_at(Point::new(r.x() + 12., r.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn compact(lab: &mut Lab) -> TestResult {
    lab.ui.set_viewport(Viewport::new(900., 600., 1.)?)?;
    lab.ui.ui_settings().set_zoom(pert_ui::UiZoom::new(1.25)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn reveal(lab: &mut Lab, key: &str) -> Result<pert_ui::Rect, Box<dyn std::error::Error>> {
    let id = lab
        .ui
        .find_descendant(&lab.root, key)?
        .ok_or_else(|| format!("reveal target {key}"))?;
    unfold(&mut lab.ui, &id)?;
    lab.ui.reveal(&id)?;
    Driver::new(&mut lab.ui).settle()?;
    let item = ui_pilot::inspect(&lab.ui, &id)?;
    let [x, y, w, h] = item.details.validation.clip.ok_or("clip")?;
    let bounds = lab.ui.bounds(&id)?.ok_or("bounds")?;
    let visible = bounds.intersection(pert_ui::Rect::new(x, y, w, h)?);
    assert!(
        item.visible && visible.width() > 0. && visible.height() > 0.,
        "{key}: {bounds:?} {visible:?}"
    );
    Ok(visible)
}

#[test]
fn keep_selection_and_playback() -> TestResult {
    for small in [false, true] {
        let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
        if small {
            compact(&mut lab)?;
        }
        let layout = "arrangement-panels";
        open(&mut lab, Workspace::Arrangement, "timeline")?;
        let timeline = reveal(&mut lab, "timeline")?;
        Driver::new(&mut lab.ui).click_at(Point::new(
            timeline.x() + arrangement::LEFT + 12.,
            timeline.y() + arrangement::TOP + 12.,
        )?)?;
        let placement = lab.session.nav.objects.current(Workspace::Arrangement)?;
        assert!(placement.is_some());
        let pattern = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
        let before = Bar::read(&lab.snapshot(), pattern)?;
        let (expected, tone) = before.notes[0];
        // The arrangement is too short to outlast the steps below on a busy machine.
        lab.click("loop-song")?;
        lab.click("play")?;
        lab.wait("Playing arrangement")?;
        let visible = reveal(&mut lab, "embedded-roll-viewport")?;
        if small {
            // Leave room for the horizontal scrollbar below the lowest pitch.
            pointer(
                &mut lab.ui,
                visible.center(),
                PointerKind::Scroll(Point::new(0., 18.)?),
            )?;
            Driver::new(&mut lab.ui).settle()?;
        }
        let r = panel_bounds(&lab, layout, "embedded-roll")?;
        Driver::new(&mut lab.ui).click_at(Point::new(
            r.x() + roll::LEFT + (r.width() - roll::LEFT) * 0.5 / 16.,
            r.y() + roll::TOP + (r.height() - roll::TOP) * 12.5 / 13.,
        )?)?;
        reveal(&mut lab, "embedded-roll-bar")?;
        reveal(&mut lab, "embedded-roll-inspect")?;
        lab.click("embedded-roll-inspect")?;
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        Driver::new(&mut lab.ui).settle()?;
        reveal(&mut lab, "embedded-roll-note-pitch")?;
        stripe(&mut lab, layout, "stripe-bottom")?;
        let grid = open(&mut lab, Workspace::Patterns, "note-editor")?;
        stripe(&mut lab, "patterns-panels", "stripe-left")?;
        assert!(panel_bounds(&lab, "patterns-panels", "note-editor")?.width() > grid.width());
        let full = open(&mut lab, Workspace::Arrangement, "timeline")?;
        assert_eq!(full.width(), timeline.width());
        if !small {
            assert!(full.height() > timeline.height());
        }
        stripe(&mut lab, layout, "stripe-bottom")?;
        assert_eq!(
            panel_bounds(&lab, layout, "timeline")?.height(),
            timeline.height()
        );
        assert_eq!(
            lab.session.nav.objects.current(Workspace::Arrangement)?,
            placement
        );
        assert!(lab.session.audition.playing_arrangement());
        lab.session.audition.stop()?;
        // Editing the reopened inspector must target the original note ID.
        let pitch = reveal(&mut lab, "embedded-roll-note-pitch")?;
        let start = Point::new(pitch.x() + pitch.width() - 12., pitch.center().y())?;
        Driver::new(&mut lab.ui).drag(start, start.offset(24., 0.)?)?;
        let after = Bar::read(&lab.snapshot(), pattern)?;
        let changed = after
            .notes
            .iter()
            .find(|(id, _)| *id == expected)
            .ok_or("original note")?;
        assert_ne!(changed.1.pitch, tone.pitch);
    }
    Ok(())
}

#[test]
fn compact_grids_and_side_panels_remain_reachable() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    compact(&mut lab)?;
    let layout = "arrangement-panels";
    let timeline = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let expanded = panel_bounds(&lab, "arrangement-viewport", "editor-minimum")?.height();
    stripe(&mut lab, layout, "stripe-bottom")?;
    let collapsed = panel_bounds(&lab, "arrangement-viewport", "editor-minimum")?.height();
    assert!(expanded - collapsed >= roll::TOP + 48.);
    let full = panel_bounds(&lab, layout, "timeline")?;
    let stripe_height = panel_bounds(&lab, layout, "stripe-bottom")?.height();
    let area = panel_bounds(&lab, "arrange", layout)?;
    assert_eq!(full.height(), area.height() - stripe_height);
    stripe(&mut lab, layout, "stripe-bottom")?;
    assert_eq!(
        panel_bounds(&lab, "arrangement-viewport", "editor-minimum")?.height(),
        expanded
    );
    assert!(timeline.height() >= arrangement::TOP + 36.);
    for keys in [
        ["embedded-roll-bar", "embedded-roll-extend"],
        ["remove-placement", "clip-louder"],
    ] {
        for key in keys {
            reveal(&mut lab, key)?;
        }
        // Closes the toolbar's overflow menu.
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    for (view, prefix, key, grid) in [
        (
            Workspace::Arrangement,
            "arrangement",
            "timeline",
            "embedded-roll",
        ),
        (
            Workspace::Patterns,
            "patterns",
            "note-editor",
            "note-editor",
        ),
    ] {
        let layout = format!("{prefix}-panels");
        open(&mut lab, view, key)?;
        stripe(&mut lab, &layout, "stripe-left")?;
        let initial = panel_bounds(&lab, &layout, key)?;
        stripe(&mut lab, &layout, "stripe-left")?;
        let narrow = panel_bounds(&lab, &layout, key)?;
        assert!(narrow.width() < initial.width());
        if view == Workspace::Arrangement {
            assert!(narrow.width() >= arrangement::LEFT + 240.);
        } else {
            assert!(narrow.width() > 240.);
            assert!(panel_bounds(&lab, &layout, "pattern-scroll")?.width() >= 180.);
        }
        stripe(&mut lab, &layout, "stripe-left")?;
        assert_eq!(panel_bounds(&lab, &layout, key)?.width(), initial.width());
        stripe(&mut lab, &layout, "stripe-left")?;
        assert_eq!(panel_bounds(&lab, &layout, key)?.width(), narrow.width());
        let viewport = format!("{grid}-viewport");
        assert!(reveal(&mut lab, &viewport)?.height() > roll::TOP + 48.);
        let toggle = format!("{grid}-velocities");
        reveal(&mut lab, &format!("{grid}-bar"))?;
        reveal(&mut lab, &toggle)?;
        lab.click(&toggle)?;
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        Driver::new(&mut lab.ui).settle()?;
        let visible = reveal(&mut lab, &viewport)?;
        assert!(visible.height() > roll::TOP + 48., "{grid} {visible:?}");
        // Scroll to the bottom and edit velocity through the visible lane.
        pointer(
            &mut lab.ui,
            visible.center(),
            PointerKind::Scroll(Point::new(0., 54.)?),
        )?;
        Driver::new(&mut lab.ui).settle()?;
        let body = panel_bounds(&lab, &layout, grid)?;
        let at = Point::new(body.x() + roll::LEFT + 6., body.y() + body.height() - 27.)?;
        assert!(visible.contains(at), "{grid} {body:?} {visible:?}");
        let id = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
        let dy = if view == Workspace::Patterns {
            10.
        } else {
            -10.
        };
        Driver::new(&mut lab.ui).drag(at, at.offset(0., dy)?)?;
        let bar = Bar::read(&lab.snapshot(), id)?;
        let value = bar.notes[0].1.velocity.as_unit().as_normalized().as_f32();
        assert!((value - (27. - dy) / 54.).abs() < 0.001, "{grid} {value}");
    }
    Ok(())
}

#[test]
fn restore_resized_roll_and_independent_zoom() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    lab.ui.set_viewport(Viewport::new(1440., 1050., 1.)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("new-bar")?;
    let Some(Object::Pattern(id)) = lab.session.nav.objects.current(Workspace::Patterns)? else {
        return Err("pattern".into());
    };
    let layout = "arrangement-panels";
    let initial = open(&mut lab, Workspace::Arrangement, "embedded-roll")?;
    let divider = panel_bounds(&lab, layout, "divider-bottom")?.center();
    Driver::new(&mut lab.ui).drag(divider, divider.offset(0., -40.)?)?;
    let resized = panel_bounds(&lab, layout, "embedded-roll")?;
    assert!(resized.height() > initial.height());
    let cell = |grid: pert_ui::Rect, fraction: f32| {
        Point::new(
            grid.x() + roll::LEFT + (grid.width() - roll::LEFT) * fraction,
            grid.y() + roll::TOP + 12.,
        )
    };
    pointer(
        &mut lab.ui,
        cell(resized, 0.5)?,
        PointerKind::Pinch(pert_ui::Magnification::new(2.)?),
    )?;
    stripe(&mut lab, layout, "stripe-bottom")?;
    let grid = open(&mut lab, Workspace::Patterns, "note-editor")?;
    Driver::new(&mut lab.ui).click_at(cell(grid, 0.02)?)?;
    let first = Bar::read(&lab.snapshot(), id)?;
    assert_eq!(first.notes[0].1.start.as_u64(), 0);
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    stripe(&mut lab, layout, "stripe-bottom")?;
    let restored = panel_bounds(&lab, layout, "embedded-roll")?;
    assert_eq!(restored.height(), resized.height());
    Driver::new(&mut lab.ui).click_at(cell(restored, 0.02)?)?;
    let edited = Bar::read(&lab.snapshot(), id)?;
    assert_eq!(edited.notes[1].1.start.as_u64(), 4 * STEP.as_u64());
    Ok(())
}

#[test]
fn browse_patterns_without_switching_tabs() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let revision = lab.revision();
    let snapshot = lab.snapshot();
    let patterns = &snapshot.document().data().patterns;
    for (view, prefix, pattern) in [
        (Workspace::Arrangement, "arrangement", patterns[1].id),
        (Workspace::Patterns, "patterns", patterns[0].id),
    ] {
        let layout = format!("{prefix}-panels");
        open(&mut lab, view, &layout)?;
        let key = format!("{prefix}-pattern-{}", pattern.as_u64());
        let row = lab
            .ui
            .find_descendant(&lab.root, &key)?
            .ok_or("pattern row")?;
        let button = lab
            .ui
            .find_descendant(&row, "select")?
            .ok_or("select button")?;
        let name = panel_bounds(&lab, &key, "name")?;
        let usage = panel_bounds(&lab, &key, "usage")?;
        assert!(
            name.width() > 50. && usage.width() > 30.,
            "{name:?} {usage:?}"
        );
        assert!(name.x() + name.width() <= usage.x());
        assert!((name.center().y() - usage.center().y()).abs() < 1.);
        assert_eq!(
            lab.ui.find_descendant(&row, "grip")?.is_some(),
            prefix == "arrangement"
        );
        Driver::new(&mut lab.ui).click(&button)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(
            lab.session.nav.objects.current(Workspace::Patterns)?,
            Some(Object::Pattern(pattern))
        );
        assert!(crate::app::tests::ui_pilot::inspect(&lab.ui, &row)?.visible);
    }
    assert_eq!(lab.revision(), revision);
    Ok(())
}

fn selected_row(lab: &mut Lab, key: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let row = lab.ui.find_descendant(&lab.root, key)?.ok_or("row")?;
    let select = lab.ui.find_descendant(&row, "select")?.ok_or("select")?;
    Ok(Driver::new(&mut lab.ui)
        .semantics(&select)?
        .description
        .as_deref()
        == Some("Selected"))
}

fn label(lab: &mut Lab, parent: &str, key: &str) -> Result<String, Box<dyn std::error::Error>> {
    let root = lab
        .ui
        .find_descendant(&lab.root, parent)?
        .ok_or("list or row")?;
    let item = lab.ui.find_descendant(&root, key)?.ok_or("label")?;
    Ok(Driver::new(&mut lab.ui)
        .semantics(&item)?
        .name
        .ok_or("label text")?)
}

#[test]
fn browser_tracks_placement_changes_and_keeps_clip_selection() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    compact(&mut lab)?;
    let snapshot = lab.snapshot();
    let patterns = &snapshot.document().data().patterns;
    let rise = format!("arrangement-pattern-{}", patterns[0].id.as_u64());
    let answer = format!("arrangement-pattern-{}", patterns[1].id.as_u64());
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    assert_eq!(label(&mut lab, &rise, "usage")?, "1 bar  ×0");
    let r = reveal(&mut lab, "timeline")?;
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?)?;
    Driver::new(&mut lab.ui).settle()?;
    let selected = lab.session.nav.objects.current(Workspace::Arrangement)?;
    assert!(selected.is_some());
    assert_eq!(label(&mut lab, &rise, "usage")?, "1 bar  ×1");
    let row = lab
        .ui
        .find_descendant(&lab.root, &answer)?
        .ok_or("answer")?;
    let button = lab
        .ui
        .find_descendant(&row, "select")?
        .ok_or("pattern button")?;
    lab.ui.reveal(&button)?;
    Driver::new(&mut lab.ui).click(&button)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(selected_row(&mut lab, &answer)?);
    assert!(!selected_row(&mut lab, &rise)?);
    assert_eq!(
        lab.session.nav.objects.current(Workspace::Arrangement)?,
        selected
    );
    reveal(&mut lab, "remove-placement")?;
    lab.click("remove-placement")?;
    assert_eq!(label(&mut lab, &rise, "usage")?, "1 bar  ×0");
    Ok(())
}

#[test]
fn empty_browser_tracks_new_patterns_length_and_undo() -> TestResult {
    let mut lab = Lab::mount(Song::phrase_lab().map_err(app_error)?)?;
    compact(&mut lab)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    assert_eq!(
        label(&mut lab, "patterns-panels", "empty")?,
        "Create a bar in Patterns"
    );
    reveal(&mut lab, "new-bar")?;
    lab.click("new-bar")?;
    let id = lab
        .session
        .nav
        .objects
        .pattern()?
        .get()?
        .ok_or("new pattern")?;
    let row = format!("patterns-pattern-{}", id.as_u64());
    assert_eq!(label(&mut lab, &row, "usage")?, "1 bar  ×0");
    reveal(&mut lab, "note-editor-extend")?;
    lab.click("note-editor-extend")?;
    assert_eq!(label(&mut lab, &row, "usage")?, "2 bars  ×0");
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(label(&mut lab, &row, "usage")?, "1 bar  ×0");
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(
        label(&mut lab, "patterns-panels", "empty")?,
        "Create a bar in Patterns"
    );
    Ok(())
}

#[test]
fn wheel_zoom_survives_tab_switches_in_both_editors() -> TestResult {
    use pert_ui::KeyAction;
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    compact(&mut lab)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("new-bar")?;
    let id = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let views = [
        (Workspace::Patterns, "note-editor", -400.),
        (Workspace::Arrangement, "embedded-roll", -200.),
    ];
    for (view, key, delta) in views {
        open(&mut lab, view, key)?;
        let r = reveal(&mut lab, &format!("{key}-viewport"))?;
        let anchor = Point::new(
            r.x() + roll::LEFT + (r.width() - roll::LEFT) / 2.,
            r.y() + roll::TOP + 12.,
        )?;
        lab.ui.key_input(KeyCode::primary(), KeyAction::Press)?;
        pointer(
            &mut lab.ui,
            anchor,
            PointerKind::Scroll(Point::new(0., delta)?),
        )?;
        lab.ui.key_input(KeyCode::primary(), KeyAction::Release)?;
    }
    // A 4x zoom around the midpoint starts at step 6, a 2x zoom at step 4.
    for ((view, key, _), step) in views.into_iter().zip([6, 4]) {
        open(&mut lab, view, key)?;
        let r = reveal(&mut lab, &format!("{key}-viewport"))?;
        Driver::new(&mut lab.ui).click_at(Point::new(
            r.x() + roll::LEFT + 5.,
            r.y() + roll::TOP + 12.,
        )?)?;
        let bar = Bar::read(&lab.snapshot(), id)?;
        assert!(
            bar.notes
                .iter()
                .any(|(_, tone)| tone.start.as_u64() == step * STEP.as_u64()),
            "{key} {:?}",
            bar.notes
        );
    }
    Ok(())
}

#[test]
fn panel_heights_follow_density_and_reset_restores_panels() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    compact(&mut lab)?;
    for (view, prefix) in [
        (Workspace::Arrangement, "arrangement"),
        (Workspace::Patterns, "patterns"),
    ] {
        let layout = format!("{prefix}-panels");
        let viewport = format!("{prefix}-viewport");
        open(&mut lab, view, &layout)?;
        let mut previous = 0.;
        for density in [
            pert_ui::Density::Compact,
            pert_ui::Density::Standard,
            pert_ui::Density::Comfortable,
        ] {
            lab.ui.theme().set_density(density)?;
            Driver::new(&mut lab.ui).settle()?;
            let height = panel_bounds(&lab, &viewport, "editor-minimum")?.height();
            assert!(height > previous);
            previous = height;
        }
        let width = panel_bounds(&lab, &layout, "pattern-scroll")?.width();
        stripe(&mut lab, &layout, "stripe-left")?;
        if view == Workspace::Arrangement {
            stripe(&mut lab, &layout, "stripe-bottom")?;
        }
        lab.session
            .nav
            .defaults
            .reset(&mut lab.ui, &lab.root)
            .map_err(app_error)?;
        Driver::new(&mut lab.ui).settle()?;
        let grid = if view == Workspace::Arrangement {
            "embedded-roll"
        } else {
            "note-editor"
        };
        assert!(reveal(&mut lab, &format!("{grid}-viewport"))?.height() > roll::TOP + 48.);
        assert!((panel_bounds(&lab, &layout, "pattern-scroll")?.width() - width).abs() < 1.);
    }
    Ok(())
}

#[test]
fn restored_browser_projects_current_document() -> TestResult {
    use crate::app::{layout, phrase};
    use perty_project::{authoring::operations::ProjectOperation, patterns::ClipLength};
    let mut previous = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut previous, Workspace::Patterns, "note-editor")?;
    stripe(&mut previous, "patterns-panels", "stripe-left")?;
    stripe(&mut previous, "patterns-panels", "stripe-left")?;
    let saved = layout::capture(&previous.ui, &previous.root);
    let mut song = Song::phrase_lab().map_err(app_error)?;
    let mut draft = phrase::empty().map_err(app_error)?;
    draft.length = ClipLength::try_from(1234)?;
    song.apply(ProjectOperation::CreatePattern(draft))
        .map_err(app_error)?;
    let mut lab = Lab::mount(song)?;
    lab.session
        .nav
        .defaults
        .mount(&mut lab.ui, &lab.root, Some(saved))
        .map_err(app_error)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let id = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let row = format!("patterns-pattern-{}", id.as_u64());
    assert_eq!(label(&mut lab, &row, "usage")?, "1234 ticks  ×0");
    Ok(())
}

fn grip(lab: &Lab, key: &str) -> Result<Point, Box<dyn std::error::Error>> {
    Ok(panel_bounds(lab, key, "grip")?.center())
}

fn instruments(lab: &mut Lab, layout: &str) -> TestResult {
    let panels = lab.ui.find_descendant(&lab.root, layout)?.ok_or("panels")?;
    let stripe = lab
        .ui
        .find_descendant(&panels, "stripe-left")?
        .ok_or("stripe")?;
    let mut driver = Driver::new(&mut lab.ui);
    let index = driver
        .semantics(&stripe)?
        .items
        .iter()
        .position(|item| item.name.as_deref() == Some("Instruments"))
        .ok_or("Instruments button")?;
    driver.click_item(&stripe, index)?;
    driver.settle()?;
    assert_eq!(driver.semantics(&stripe)?.items[index].expanded, Some(true));
    Ok(())
}

#[test]
fn slight_browser_motion_selects_without_dragging() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    let pattern = lab.snapshot().document().data().patterns[1].id;
    let key = format!("arrangement-pattern-{}", pattern.as_u64());
    let start = panel_bounds(&lab, &key, "name")?.center();
    let end = start.offset(1., 0.)?;
    let button = PointerButton::Primary;
    assert!(!selected_row(&mut lab, &key)?);
    pointer(&mut lab.ui, start, PointerKind::Press(button))?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    assert!(!lab.ui.drag_active());
    pointer(&mut lab.ui, end, PointerKind::Release(button))?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(selected_row(&mut lab, &key)?);
    Ok(())
}

#[test]
fn browser_pattern_drag_links_copies_and_rejects_overlap() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let before = lab.snapshot();
    let pattern = before.document().data().patterns[1].id;
    let key = format!("arrangement-pattern-{}", pattern.as_u64());
    let place = Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?;
    let start = panel_bounds(&lab, &key, "name")?.center();
    Driver::new(&mut lab.ui).drag(start, place)?;
    Driver::new(&mut lab.ui).settle()?;
    let linked = lab.snapshot();
    let [Placement::Pattern(clip)] = linked.document().data().placements.as_slice() else {
        return Err("linked pattern".into());
    };
    assert_eq!(clip.pattern, pattern);
    assert_eq!(clip.start.as_u64(), 0);
    assert_eq!(
        lab.session.nav.objects.current(Workspace::Arrangement)?,
        Some(Object::Placement(clip.id))
    );
    assert_eq!(
        lab.session.nav.objects.current(Workspace::Patterns)?,
        Some(Object::Pattern(pattern))
    );
    let revision = lab.revision();
    let start = panel_bounds(&lab, &key, "usage")?.center();
    Driver::new(&mut lab.ui).drag(start, place)?;
    assert_eq!(lab.revision(), revision);
    lab.click("independent")?;
    let next = place.offset((r.width() - arrangement::LEFT) / 4., 0.)?;
    Driver::new(&mut lab.ui).drag(start, next)?;
    Driver::new(&mut lab.ui).settle()?;
    let copy = lab.snapshot();
    assert_eq!(copy.document().data().patterns.len(), 3);
    assert_eq!(copy.document().data().placements.len(), 2);
    let copied = copy
        .document()
        .data()
        .placements
        .iter()
        .find_map(|placement| match placement {
            Placement::Pattern(p) if p.start.as_u64() == BAR.as_u64() => Some(p),
            _ => None,
        })
        .ok_or("copy on the second bar")?;
    assert_eq!(copied.track, clip.track);
    assert!(
        copy.document()
            .data()
            .patterns
            .iter()
            .any(|p| p.id == copied.pattern)
    );
    assert!(
        !linked
            .document()
            .data()
            .patterns
            .iter()
            .any(|p| p.id == copied.pattern)
    );
    // Undo retains the allocation high-water mark to prevent ID reuse.
    for expected in [linked.document(), before.document()] {
        lab.history(pert_ui::KeyChord::primary('z'))?;
        let mut restored = expected.candidate();
        restored.allocation = copy.document().data().allocation.clone();
        assert_eq!(lab.snapshot().document().data(), &restored);
    }
    Ok(())
}

#[test]
fn browser_instrument_drag_only_rebinds_the_target_track() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    instruments(&mut lab, "arrangement-panels")?;
    let before = lab.snapshot();
    let mut expected = before.document().candidate();
    let instrument = expected.instruments[1].id;
    let key = format!("arrangement-instrument-{}", instrument.as_u64());
    let start = panel_bounds(&lab, &key, "name")?.center();
    let target = Point::new(r.x() + 24., r.y() + arrangement::TOP + 12.)?;
    Driver::new(&mut lab.ui).drag(start, target.offset(arrangement::LEFT, 0.)?)?;
    assert_eq!(lab.snapshot().revision(), before.revision());
    Driver::new(&mut lab.ui).drag(start, target)?;
    Driver::new(&mut lab.ui).settle()?;
    let perty_project::document::Track::Instrument(track) = &mut expected.tracks[0] else {
        return Err("instrument track".into());
    };
    track.instrument = Some(instrument);
    assert_eq!(lab.snapshot().document().data(), &expected);
    let revision = lab.revision();
    Driver::new(&mut lab.ui).drag(start, target)?;
    assert_eq!(lab.revision(), revision);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), before.document());
    Ok(())
}

#[test]
fn instrument_buttons_follow_the_keyboard_pin_in_both_editors() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let snapshot = lab.snapshot();
    let first = snapshot.document().data().instruments[0].id;
    let second = snapshot.document().data().instruments[1].id;
    let target = lab.session.instruments.target();
    for (view, prefix, id) in [
        (Workspace::Patterns, "patterns", second),
        (Workspace::Arrangement, "arrangement", first),
    ] {
        let layout = format!("{prefix}-panels");
        open(&mut lab, view, &layout)?;
        instruments(&mut lab, &layout)?;
        let key = format!("{prefix}-instrument-{}", id.as_u64());
        let row = lab
            .ui
            .find_descendant(&lab.root, &key)?
            .ok_or("instrument row")?;
        let select = lab
            .ui
            .find_descendant(&row, "select")?
            .ok_or("instrument button")?;
        let previous = target.get()?;
        assert_ne!(previous, Some(id));
        lab.session.instruments.set_pinned(true)?;
        Driver::new(&mut lab.ui).settle()?;
        Driver::new(&mut lab.ui).click(&select)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(target.get()?, previous);
        // The list marks the edited instrument, not the pinned one.
        assert!(selected_row(&mut lab, &key)?);
        lab.session.instruments.set_pinned(false)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(target.get()?, Some(id));
        // Patch Editor shows the same instrument.
        let shown = lab.session.projection.active.get()?;
        assert_eq!(lab.session.instruments.resolve(shown.as_deref()), Some(id));
        assert!(selected_row(&mut lab, &key)?);
    }
    assert_eq!(lab.snapshot().revision(), snapshot.revision());
    Ok(())
}

#[test]
fn cancelled_and_stale_drags_leave_the_timeline_untouched() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    instruments(&mut lab, "arrangement-panels")?;
    let snapshot = lab.snapshot();
    let data = snapshot.document().data();
    let pattern = format!("arrangement-pattern-{}", data.patterns[1].id.as_u64());
    let instrument = format!("arrangement-instrument-{}", data.instruments[1].id.as_u64());
    let header = Point::new(r.x() + 24., r.y() + arrangement::TOP + 12.)?;
    let place = header.offset(arrangement::LEFT, 0.)?;
    let selected = lab.session.nav.objects.pattern()?.get()?;
    enum Interrupt {
        Escape,
        EditOnPress,
        EditOnHover,
    }
    for (key, destination) in [(pattern, place), (instrument, header)] {
        for interrupt in [
            Interrupt::Escape,
            Interrupt::EditOnPress,
            Interrupt::EditOnHover,
        ] {
            let start = panel_bounds(&lab, &key, "name")?.center();
            let button = PointerButton::Primary;
            pointer(&mut lab.ui, start, PointerKind::Press(button))?;
            let edit = |lab: &mut Lab| -> TestResult {
                let draft = crate::app::phrase::empty().map_err(app_error)?;
                lab.session
                    .owner
                    .borrow_mut()
                    .apply(
                        perty_project::authoring::operations::ProjectOperation::CreatePattern(
                            draft,
                        ),
                    )
                    .map_err(app_error)?;
                Driver::new(&mut lab.ui).settle()?;
                Ok(())
            };
            let before = lab.revision();
            if matches!(interrupt, Interrupt::EditOnPress) {
                edit(&mut lab)?;
            }
            pointer(&mut lab.ui, start.offset(18., 0.)?, PointerKind::Move)?;
            pointer(&mut lab.ui, destination, PointerKind::Move)?;
            assert!(lab.ui.drag_active());
            match interrupt {
                Interrupt::Escape => {
                    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
                    assert!(!lab.ui.drag_active());
                }
                Interrupt::EditOnHover => edit(&mut lab)?,
                Interrupt::EditOnPress => {}
            }
            let expected = lab.revision();
            assert_eq!(expected == before, matches!(interrupt, Interrupt::Escape));
            pointer(&mut lab.ui, destination, PointerKind::Release(button))?;
            Driver::new(&mut lab.ui).settle()?;
            assert_eq!(expected, lab.revision());
            assert_eq!(lab.session.nav.objects.pattern()?.get()?, selected);
            assert!(lab.snapshot().document().data().placements.is_empty());
            assert_eq!(lab.snapshot().document().data().tracks, data.tracks);
        }
    }
    Ok(())
}

#[test]
fn browser_drag_pauses_clip_follow_until_escape() -> TestResult {
    drag_during_playback(true)
}

#[test]
fn browser_drop_stays_on_the_original_bar_during_playback() -> TestResult {
    drag_during_playback(false)
}

fn drag_during_playback(cancel: bool) -> TestResult {
    use perty_project::automation::SongTick;
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let width = (r.width() - arrangement::LEFT) / 4.;
    let first = Point::new(
        r.x() + arrangement::LEFT + width * 0.5,
        r.y() + arrangement::TOP + 12.,
    )?;
    Driver::new(&mut lab.ui).click_at(first)?;
    let initial = lab.session.nav.objects.current(Workspace::Arrangement)?;
    lab.click("cycle-pattern")?;
    Driver::new(&mut lab.ui).click_at(first.offset(2. * width, 0.)?)?;
    let last = lab.session.nav.objects.current(Workspace::Arrangement)?;
    assert_ne!(initial, last);
    // Zoom to bars 1–2. Following playback into bar 3 would change the drop to bar 4.
    pointer(
        &mut lab.ui,
        Point::new(r.x() + arrangement::LEFT, first.y())?,
        PointerKind::Pinch(pert_ui::Magnification::new(2.)?),
    )?;
    lab.click("follow-song")?;
    lab.click("follow-clips")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    let wait_for = |lab: &mut Lab, expected| -> TestResult {
        let until = Instant::now() + Duration::from_secs(2);
        while lab.session.nav.objects.current(Workspace::Arrangement)? != expected {
            assert!(Instant::now() < until, "waiting for {expected:?}");
            Driver::new(&mut lab.ui).settle()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    wait_for(&mut lab, initial)?;
    let pattern = lab.snapshot().document().data().patterns[1].id;
    let start = grip(&lab, &format!("arrangement-pattern-{}", pattern.as_u64()))?;
    pointer(
        &mut lab.ui,
        start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, start.offset(18., 0.)?, PointerKind::Move)?;
    let destination = first.offset(if cancel { 0. } else { 2.5 * width }, 0.)?;
    pointer(&mut lab.ui, destination, PointerKind::Move)?;
    assert!(lab.ui.drag_active());
    let at = SongTick::new(2 * BAR.as_u64());
    assert!(lab.session.audition.seek_song(at)?);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !lab
        .session
        .audition
        .position()
        .get()?
        .is_some_and(|p| p.as_u64() >= at.as_u64())
    {
        assert!(Instant::now() < deadline, "seek during drag");
        Driver::new(&mut lab.ui).settle()?;
        std::thread::sleep(Duration::from_millis(5));
    }
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(
        lab.session.nav.objects.current(Workspace::Arrangement)?,
        initial
    );
    if cancel {
        // Even over an occupied bar the viewport should stay still.
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        wait_for(&mut lab, last)?;
    } else {
        pointer(
            &mut lab.ui,
            destination,
            PointerKind::Release(PointerButton::Primary),
        )?;
        Driver::new(&mut lab.ui).settle()?;
        let snapshot = lab.snapshot();
        assert!(snapshot.document().data().placements.iter().any(|clip| {
            matches!(clip, Placement::Pattern(p)
                if p.start.as_u64() == BAR.as_u64() && p.pattern == pattern)
        }));
    }
    assert!(!lab.ui.drag_active());
    lab.session.audition.stop()?;
    Ok(())
}

#[test]
fn browser_emphasis_keeps_long_names_and_usage_in_place() -> TestResult {
    let mut project = arrangement::lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    for pattern in &mut project.patterns {
        pattern.name = "Long pattern name for an orchestral arrangement".into();
    }
    for instrument in &mut project.instruments {
        instrument.name = "Long instrument name for an orchestral arrangement".into();
    }
    let mut lab = Lab::mount(Song::of(project).map_err(app_error)?)?;
    lab.ui.set_viewport(Viewport::new(1600., 1024., 1.)?)?;
    let snapshot = lab.snapshot();
    let data = snapshot.document().data();
    for (view, prefix) in [
        (Workspace::Arrangement, "arrangement"),
        (Workspace::Patterns, "patterns"),
    ] {
        let layout = format!("{prefix}-panels");
        open(&mut lab, view, &layout)?;
        instruments(&mut lab, &layout)?;
        for zoom in [1., 1.25] {
            lab.ui.ui_settings().set_zoom(pert_ui::UiZoom::new(zoom)?)?;
            Driver::new(&mut lab.ui).settle()?;
            for index in [1, 0] {
                for (kind, id) in [
                    ("pattern", data.patterns[index].id.as_u64()),
                    ("instrument", data.instruments[index].id.as_u64()),
                ] {
                    let key = format!("{prefix}-{kind}-{id}");
                    let geometry = |lab: &Lab| -> Result<_, Box<dyn std::error::Error>> {
                        let name = panel_bounds(lab, &key, "name")?;
                        let row = panel_bounds(lab, &key, "select")?;
                        assert!(name.width() > 0. && name.width() <= row.width());
                        let usage = (kind == "pattern")
                            .then(|| panel_bounds(lab, &key, "usage"))
                            .transpose()?;
                        Ok((name, row, usage))
                    };
                    let before = geometry(&lab)?;
                    Driver::new(&mut lab.ui).click_at(before.0.center())?;
                    Driver::new(&mut lab.ui).settle()?;
                    assert!(selected_row(&mut lab, &key)?, "{key} at {zoom}");
                    assert_eq!(geometry(&lab)?, before);
                }
            }
        }
    }
    assert_eq!(lab.revision(), snapshot.revision());
    Ok(())
}

#[test]
fn scrolled_instruments_button_stays_under_pointer_until_release() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    compact(&mut lab)?;
    let panels = lab
        .ui
        .find_descendant(&lab.root, "arrangement-panels")?
        .ok_or("panels")?;
    let stripe = lab
        .ui
        .find_descendant(&panels, "stripe-left")?
        .ok_or("stripe")?;
    let button =
        |lab: &mut Lab| -> Result<pert_ui::testing::SemanticItem, Box<dyn std::error::Error>> {
            Driver::new(&mut lab.ui)
                .semantics(&stripe)?
                .items
                .into_iter()
                .find(|item| item.name.as_deref() == Some("Instruments"))
                .ok_or("missing Instruments button".into())
        };
    for expanded in [false, true] {
        // The button is at the end of the stripe, below the visible part. The
        // editor scrolls first and then the view around it.
        for _ in 0..2 {
            let over = reveal(&mut lab, "timeline")?.center();
            pointer(
                &mut lab.ui,
                over,
                PointerKind::Scroll(Point::new(0., 1000.)?),
            )?;
            Driver::new(&mut lab.ui).settle()?;
        }
        let before = button(&mut lab)?;
        assert_eq!(before.expanded, Some(expanded));
        let [x, y, w, h] = before.bounds.ok_or("instruments bounds")?;
        let point = pert_ui::Rect::new(x, y, w, h)?.center();
        pointer(
            &mut lab.ui,
            point,
            PointerKind::Press(PointerButton::Primary),
        )?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(button(&mut lab)?.bounds, before.bounds);
        pointer(
            &mut lab.ui,
            point,
            PointerKind::Release(PointerButton::Primary),
        )?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(button(&mut lab)?.expanded, Some(!expanded));
    }
    Ok(())
}

#[test]
fn narrow_browser_keeps_names_and_keyboard_activation() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    compact(&mut lab)?;
    // The column hides usage only in a window this narrow.
    lab.ui.set_viewport(Viewport::new(640., 600., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    let panels = lab
        .ui
        .find_descendant(&lab.root, "arrangement-panels")?
        .ok_or("panels")?;
    let stripe = lab
        .ui
        .find_descendant(&panels, "stripe-left")?
        .ok_or("stripe")?;
    lab.ui.reveal_and_focus(&stripe)?;
    Driver::new(&mut lab.ui).key(KeyCode::End)?;
    Driver::new(&mut lab.ui).key(KeyCode::Enter)?;
    Driver::new(&mut lab.ui).settle()?;
    let snapshot = lab.snapshot();
    let data = snapshot.document().data();
    let pattern = format!("arrangement-pattern-{}", data.patterns[1].id.as_u64());
    assert_eq!(panel_bounds(&lab, &pattern, "usage")?.width(), 0.);
    assert!(panel_bounds(&lab, &pattern, "name")?.width() > 0.);
    let instrument = format!("arrangement-instrument-{}", data.instruments[1].id.as_u64());
    for (key, code) in [(pattern, KeyCode::Enter), (instrument, KeyCode::Space)] {
        let row = lab.ui.find_descendant(&lab.root, &key)?.ok_or("row")?;
        let select = lab.ui.find_descendant(&row, "select")?.ok_or("selection")?;
        assert!(!selected_row(&mut lab, &key)?);
        lab.ui.reveal_and_focus(&select)?;
        Driver::new(&mut lab.ui).key(code)?;
        Driver::new(&mut lab.ui).settle()?;
        assert!(selected_row(&mut lab, &key)?);
    }
    assert_eq!(lab.snapshot().revision(), snapshot.revision());
    Ok(())
}

mod inspector;
mod note_list;
mod transform;

#[test]
fn a_maximized_panel_fits_the_editor_and_returns() -> TestResult {
    for (view, layout, key) in [
        (Workspace::Arrangement, "arrangement", "piano-roll-panel"),
        (Workspace::Arrangement, "arrangement", "automation-panel"),
        (Workspace::Patterns, "patterns", "automation-panel"),
    ] {
        let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
        let (panels, viewport) = (format!("{layout}-panels"), format!("{layout}-viewport"));
        open(&mut lab, view, &panels)?;
        let tools = lab
            .ui
            .find_descendant(&lab.root, &panels)?
            .ok_or("panels")?;
        if key != "piano-roll-panel" {
            automation::panel(&mut lab, &panels, "Automation")?;
        }
        let space = |lab: &Lab| panel_bounds(lab, &viewport, "editor-minimum");
        let (panel, all) = (panel_bounds(&lab, &panels, key)?, space(&lab)?);
        let press = |lab: &mut Lab| -> TestResult {
            let id = lab.ui.find_descendant(&tools, key)?.ok_or("panel")?;
            let id = lab.ui.find_descendant(&id, "maximize")?.ok_or("maximize")?;
            lab.ui.reveal(&id)?;
            Driver::new(&mut lab.ui).click(&id)?;
            Driver::new(&mut lab.ui).settle()?;
            Ok(())
        };
        press(&mut lab)?;
        let filled = panel_bounds(&lab, &panels, key)?;
        assert!(space(&lab)?.height() < all.height(), "{view:?} {key}");
        assert!(filled.width() > panel.width() && filled.height() > panel.height());
        press(&mut lab)?;
        assert_eq!(panel_bounds(&lab, &panels, key)?, panel);
        assert_eq!(space(&lab)?, all);
    }
    Ok(())
}

#[test]
fn a_command_shows_its_panel_from_behind_a_maximized_one() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let global = lab.session.nav.defaults.global.clone();
    global.expand("keyboard")?;
    global.set_maximized("console", true)?;
    Driver::new(&mut lab.ui).settle()?;
    let shown = |lab: &Lab, key: &str| -> Result<bool, Box<dyn std::error::Error>> {
        let id = lab.ui.find_descendant(&lab.root, key)?.ok_or("panel")?;
        Ok(ui_pilot::inspect(&lab.ui, &id)?.visible)
    };
    assert!(!shown(&lab, "piano-keys")?);
    crate::app::keyboard::show(&global, pert_ui::ToolWindowMode::Docked)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(shown(&lab, "piano-keys")?);
    assert!(!global.is_maximized("console")?);
    Ok(())
}

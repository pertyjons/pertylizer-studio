//! Automation lanes, drawn by hand in their panel.
use super::*;
use pert_ui::InspectValue as Value;
use perty_project::automation::{AutomationCurve, TrackAutomationLane};

mod rows;
mod selection;

pub(super) type Failure = Box<dyn std::error::Error>;

/// Something in the tab that is open.
fn part(lab: &Lab, tab: &str, key: &str) -> Result<WidgetId, Failure> {
    let tab = lab.ui.find_descendant(&lab.root, tab)?.ok_or("tab")?;
    (lab.ui.find_descendant(&tab, key)?).ok_or_else(|| format!("missing {key}").into())
}

/// Opens or closes a panel in the bottom stripe by its name.
pub(super) fn panel(lab: &mut Lab, tab: &str, name: &str) -> TestResult {
    panel_in(lab, tab, "stripe-bottom", name)
}

fn panel_in(lab: &mut Lab, tab: &str, stripe: &str, name: &str) -> TestResult {
    let stripe = part(lab, tab, stripe)?;
    let mut driver = Driver::new(&mut lab.ui);
    let items = driver.semantics(&stripe)?.items;
    let item = items
        .into_iter()
        .find(|item| item.name.as_deref() == Some(name));
    let [x, y, w, h] = item.and_then(|item| item.bounds).ok_or("stripe button")?;
    driver.click_at(pert_ui::Rect::new(x, y, w, h)?.center())?;
    driver.settle()?;
    Ok(())
}

/// Opens the menu that adds a lane, and gives the names of a section's rows.
fn section(
    lab: &mut Lab,
    tab: &str,
    (key, name): (&str, &str),
) -> Result<(WidgetId, Vec<String>), Failure> {
    let menu = part(lab, tab, "add-lane")?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    driver.click(&trigger)?;
    driver.settle()?;
    let items = driver.exposed_part(&menu, "items")?;
    let index = (driver.semantics(&items)?.items.iter())
        .position(|item| item.name.as_deref() == Some(name))
        .ok_or("section")?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    let level = driver.exposed_part(&menu, &format!("submenu/{key}"))?;
    let items = driver.exposed_part(&level, "items")?;
    let names = (driver.semantics(&items)?.items.into_iter())
        .filter_map(|item| item.name)
        .collect();
    Ok((items, names))
}

fn add(lab: &mut Lab, tab: &str, at: (&str, &str), label: &str) -> TestResult {
    let (items, names) = section(lab, tab, at)?;
    let index = (names.iter().position(|name| name == label))
        .ok_or_else(|| format!("{label} is not in {names:?}"))?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

/// Chooses from a dropdown in the panel's toolbar.
fn choose(lab: &mut Lab, tab: &str, key: &str, name: &str) -> TestResult {
    let select = part(lab, tab, key)?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&select, "control")?;
    driver.click(&trigger)?;
    driver.settle()?;
    let items = driver.exposed_part(&select, "options")?;
    let index = (driver.semantics(&items)?.items.iter())
        .position(|item| item.name.as_deref() == Some(name))
        .ok_or("choice")?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

/// A place on the curve, by its share of the visible time and by its value.
fn at(lab: &Lab, tab: &str, left: f32, across: f32, value: f32) -> Result<Point, Failure> {
    let curve = part(lab, tab, "automation-curve")?;
    let r = lab.ui.bounds(&curve)?.ok_or("curve bounds")?;
    let top = crate::components::interval::HEADER + 9.;
    let height = r.height() - top - 9.;
    Ok(Point::new(
        r.x() + left + across * (r.width() - left),
        r.y() + top + (1. - value) * height,
    )?)
}

/// What the curve shows of each point under `field`.
fn shown(lab: &Lab, tab: &str, field: &str) -> Result<Vec<Value>, Failure> {
    let curve = part(lab, tab, "automation-curve")?;
    let details = ui_pilot::inspect(&lab.ui, &curve)?.details;
    let Some(Value::Object(state)) = details.properties.get("automation") else {
        return Err("no curve".into());
    };
    let Some(Value::List(points)) = state.get("points") else {
        return Err("no points".into());
    };
    Ok(points
        .iter()
        .filter_map(|point| match point {
            Value::Object(point) => point.get(field).cloned(),
            _ => None,
        })
        .collect())
}

pub(super) const SONG: &str = "arrange";

/// The lab with one clip on its first track and the panel open.
fn arranged() -> Result<Lab, Failure> {
    arranged_in(arrangement::lab().map_err(app_error)?)
}

fn arranged_in(song: Song) -> Result<Lab, Failure> {
    let mut lab = Lab::mount(song)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?)?;
    Driver::new(&mut lab.ui).settle()?;
    panel(&mut lab, SONG, "Automation")?;
    Ok(lab)
}

fn lanes(lab: &Lab, track: usize) -> Result<Vec<TrackAutomationLane>, Failure> {
    match &lab.snapshot().document().data().tracks[track] {
        perty_project::document::Track::Instrument(track) => Ok(track.automation.clone()),
        perty_project::document::Track::Automation(_) => Err("instrument track".into()),
    }
}

fn values(lane: &TrackAutomationLane) -> Vec<(u64, f32)> {
    lane.points
        .iter()
        .map(|point| (point.at.as_u64(), point.value.as_normalized().as_f32()))
        .collect()
}

#[test]
fn a_drawn_volume_lane_is_heard_and_undone() -> TestResult {
    let mut lab = arranged()?;
    let plain = arranged_audio(&lab).map_err(app_error)?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    assert_eq!(lanes(&lab, 0)?.len(), 1);
    let place = |lab: &Lab, x, v| at(lab, SONG, arrangement::LEFT, x, v);

    // A click adds a point, and a press that moves places it in one edit.
    let first = place(&lab, 0.001, 0.)?;
    Driver::new(&mut lab.ui).click_at(first)?;
    let before = lab.revision();
    let (from, to) = (place(&lab, 0.25, 0.3)?, place(&lab, 0.5, 0.5)?);
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    let drawn = values(&lanes(&lab, 0)?[0]);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert_eq!((drawn[0].0, drawn[1].0), (0, 2 * BAR.as_u64()));
    assert!(
        drawn[0].1 < 0.02 && (drawn[1].1 - 0.5).abs() < 0.02,
        "{drawn:?}"
    );
    let faded = arranged_audio(&lab).map_err(app_error)?;
    assert_ne!(plain, faded, "the lane is heard");

    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_ne!(lab.revision(), before);
    assert_eq!(
        values(&lanes(&lab, 0)?[0]).len(),
        1,
        "one step undoes the drag"
    );
    Ok(())
}

#[test]
fn points_are_moved_bent_and_removed() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("instrument", "Instrument"), "Pan")?;
    let place = |lab: &Lab, x, v| at(lab, SONG, arrangement::LEFT, x, v);
    for (x, v) in [(0.25, 0.), (0.5, 1.)] {
        let at = place(&lab, x, v)?;
        Driver::new(&mut lab.ui).click_at(at)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    let bar = BAR.as_u64();
    let state = |lab: &Lab| -> Result<_, Failure> { Ok(lanes(lab, 0)?.remove(0)) };
    assert_eq!(values(&state(&lab)?), [(bar, 0.), (2 * bar, 1.)]);
    assert_eq!(
        shown(&lab, SONG, "value")?,
        [Value::Text("100% L".into()), Value::Text("100% R".into())]
    );

    // Escape gives up a drag. A drag cannot pass the next point.
    let (from, past) = (place(&lab, 0.25, 0.)?, place(&lab, 0.75, 0.5)?);
    let before = lab.revision();
    pointer(
        &mut lab.ui,
        from,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, past, PointerKind::Move)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    pointer(
        &mut lab.ui,
        past,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(lab.revision(), before);
    Driver::new(&mut lab.ui).drag(from, past)?;
    Driver::new(&mut lab.ui).settle()?;
    let moved = values(&state(&lab)?);
    assert_eq!(moved[0].0, 2 * bar - STEP.as_u64());
    lab.history(pert_ui::KeyChord::primary('z'))?;

    // The hollow handle in the middle bends the line.
    let (middle, up) = (place(&lab, 0.375, 0.5)?, place(&lab, 0.375, 0.7)?);
    Driver::new(&mut lab.ui).drag(middle, up)?;
    Driver::new(&mut lab.ui).settle()?;
    let bent = state(&lab)?;
    assert!(
        matches!(bent.points[0].curve, AutomationCurve::Exponential(s) if s.as_i8() < 0),
        "{bent:?}"
    );

    // The shape menu changes the selected point.
    let first = place(&lab, 0.25, 0.)?;
    Driver::new(&mut lab.ui).click_at(first)?;
    Driver::new(&mut lab.ui).settle()?;
    choose(&mut lab, SONG, "point-shape", "Smooth")?;
    assert_eq!(state(&lab)?.points[0].curve, AutomationCurve::SCurve);

    // The selected point follows the arrow keys, but not those that change view.
    let last = place(&lab, 0.5, 1.)?;
    Driver::new(&mut lab.ui).click_at(last)?;
    Driver::new(&mut lab.ui).settle()?;
    let before = lab.revision();
    let forward = pert_ui::KeyChord::navigate_forward();
    Driver::new(&mut lab.ui).chord(forward, KeyCode::ArrowRight)?;
    assert_eq!(lab.revision(), before);
    Driver::new(&mut lab.ui).key(KeyCode::ArrowRight)?;
    Driver::new(&mut lab.ui).key(KeyCode::ArrowDown)?;
    Driver::new(&mut lab.ui).settle()?;
    let nudged = values(&state(&lab)?);
    assert_eq!(nudged[1].0, 2 * bar + STEP.as_u64());
    assert!((nudged[1].1 - 0.99).abs() < 1e-4);
    assert_eq!(
        shown(&lab, SONG, "selected")?,
        [Value::Bool(false), Value::Bool(true)]
    );
    Driver::new(&mut lab.ui).key(KeyCode::Delete)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(state(&lab)?.points.len(), 1);
    let first = place(&lab, 0.25, 0.)?;
    pointer(
        &mut lab.ui,
        first,
        PointerKind::Press(PointerButton::Secondary),
    )?;
    pointer(
        &mut lab.ui,
        first,
        PointerKind::Release(PointerButton::Secondary),
    )?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(state(&lab)?.points.is_empty());
    let remove = part(&lab, SONG, "remove-lane")?;
    Driver::new(&mut lab.ui).click(&remove)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(lanes(&lab, 0)?.is_empty());
    Ok(())
}

/// A new point follows the pointer, not the place it was first snapped to.
#[test]
fn a_new_point_follows_the_pointer() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Mute")?;
    let place = |lab: &Lab, x, v| at(lab, SONG, arrangement::LEFT, x, v);
    let step = 1. / 64.;
    let (from, to) = (
        place(&lab, 0.25 + 0.4 * step, 0.7)?,
        place(&lab, 0.25 + 0.8 * step, 0.3)?,
    );
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    let bar = BAR.as_u64();
    let sixteenth = STEP.as_u64();
    assert_eq!(values(&lanes(&lab, 0)?[0]), [(bar + sixteenth, 0.)]);
    // A switch that is already there turns over in the middle as well.
    let (from, to) = (
        place(&lab, 0.25 + step, 0.1)?,
        place(&lab, 0.25 + step, 0.6)?,
    );
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(values(&lanes(&lab, 0)?[0]), [(bar + sixteenth, 1.)]);
    Ok(())
}

/// The panel follows the clip when something else than the timeline selects it.
#[test]
fn the_panel_follows_the_selected_clip() -> TestResult {
    let mut lab = arranged()?;
    let timeline = part(&lab, SONG, "timeline")?;
    let r = lab.ui.bounds(&timeline)?.ok_or("timeline")?;
    let row = ((r.height() - arrangement::TOP) / 4.).max(36.);
    let y = r.y() + arrangement::TOP + 8.;
    // A clip on the second track as well, and then the header of the first.
    for at in [
        Point::new(r.x() + arrangement::LEFT + 12., y + row)?,
        Point::new(r.x() + 20., y)?,
    ] {
        Driver::new(&mut lab.ui).click_at(at)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    assert_eq!((lanes(&lab, 0)?.len(), lanes(&lab, 1)?.len()), (1, 0));
    let next = part(&lab, SONG, "next-object")?;
    Driver::new(&mut lab.ui).click(&next)?;
    Driver::new(&mut lab.ui).settle()?;
    add(&mut lab, SONG, ("track", "Track"), "Pan")?;
    assert_eq!((lanes(&lab, 0)?.len(), lanes(&lab, 1)?.len()), (1, 1));
    // Muting a track chooses it beside the selected clip, until another clip is
    // selected. Coming back to the first clip does not bring the track back.
    let mute = Point::new(r.x() + arrangement::LEFT - 20., y)?;
    Driver::new(&mut lab.ui).click_at(mute)?;
    Driver::new(&mut lab.ui).settle()?;
    add(&mut lab, SONG, ("track", "Track"), "Pan")?;
    assert_eq!((lanes(&lab, 0)?.len(), lanes(&lab, 1)?.len()), (2, 1));
    for key in ["next-object", "previous-object"] {
        let step = part(&lab, SONG, key)?;
        Driver::new(&mut lab.ui).click(&step)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    add(&mut lab, SONG, ("track", "Track"), "Mute")?;
    assert_eq!((lanes(&lab, 0)?.len(), lanes(&lab, 1)?.len()), (2, 2));
    Ok(())
}

#[test]
fn each_track_has_its_own_lanes() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Mute")?;
    // A switch takes no value in between, and holds until the next point.
    let place = at(&lab, SONG, arrangement::LEFT, 0.25, 0.7)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    let lane = lanes(&lab, 0)?.remove(0);
    assert_eq!(values(&lane), [(BAR.as_u64(), 1.)]);
    assert_eq!(lane.points[0].curve, AutomationCurve::Step);
    let (_, names) = section(&mut lab, SONG, ("track", "Track"))?;
    assert!(names.contains(&"Mute · has a lane".to_owned()), "{names:?}");
    for _ in 0..2 {
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    }

    // The second track has no clip, so the arrangement cannot play a lane there.
    let timeline = part(&lab, SONG, "timeline")?;
    let r = lab.ui.bounds(&timeline)?.ok_or("timeline")?;
    let row = ((r.height() - arrangement::TOP) / 4.).max(36.);
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + 20.,
        r.y() + arrangement::TOP + row + 8.,
    )?)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(shown(&lab, SONG, "value").is_err(), "no lane yet");
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    assert_eq!((lanes(&lab, 0)?.len(), lanes(&lab, 1)?.len()), (1, 1));
    let note = |lab: &mut Lab| -> Result<Option<String>, Failure> {
        let line = part(lab, SONG, "automation-note-line")?;
        let Some(note) = lab.ui.find_descendant(&line, "automation-note")? else {
            return Ok(None);
        };
        Ok(Driver::new(&mut lab.ui).semantics(&note)?.name)
    };
    assert_eq!(note(&mut lab)?, None, "an empty lane stops nothing");
    let place = at(&lab, SONG, arrangement::LEFT, 0.25, 0.7)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    let note = note(&mut lab)?.ok_or("warning")?;
    assert!(note.contains("does not play in the arrangement"), "{note}");
    let log = lab.commands.console.entries()?;
    assert_eq!(
        log.iter()
            .filter(|entry| entry.message == note
                && entry.level == crate::console::Level::Warning
                && entry.source == crate::console::Source::Project)
            .count(),
        1
    );
    Ok(())
}

/// The curve has the bars of the timeline above it, and points fall on their beats.
#[test]
fn a_curve_follows_the_meter_of_the_song() -> TestResult {
    let song = arrangement::lab().map_err(app_error)?;
    let mut project = song.core.snapshot().document().candidate();
    project.transport.default_meter = arrangement::meter::parse("7/8").map_err(app_error)?;
    let mut lab = arranged_in(Song::of(project).map_err(app_error)?)?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    // Just before the second bar.
    let place = at(&lab, SONG, arrangement::LEFT, 3300. / 15_360., 0.5)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(values(&lanes(&lab, 0)?[0])[0].0, 3360);
    Ok(())
}

const NOTES: &str = "roll";

/// The lab with its first pattern, a clip of it, and the panel open below the notes.
fn patterned() -> Result<Lab, Failure> {
    let mut lab = arranged()?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    panel(&mut lab, NOTES, "Automation")?;
    let curve = part(&lab, NOTES, "automation-curve")?;
    lab.ui.reveal(&curve)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(lab)
}

fn status(lab: &mut Lab, tab: &str) -> Result<String, Failure> {
    status_of(lab, tab, "automation-note")
}

/// What a status line says, also when that is only its hint.
pub(super) fn status_of(lab: &mut Lab, tab: &str, key: &str) -> Result<String, Failure> {
    let line = part(lab, tab, &format!("{key}-line"))?;
    let help = lab.ui.find_descendant(&line, key)?;
    let label = match help {
        Some(label) => label,
        None => lab.ui.find_descendant(&line, "hint")?.ok_or("status")?,
    };
    let name = Driver::new(&mut lab.ui).semantics(&label)?.name;
    Ok(name.unwrap_or_default())
}

/// A pattern carries its curve to every clip, and the song plays it.
#[test]
fn a_pattern_lane_is_drawn_and_heard() -> TestResult {
    let mut lab = patterned()?;
    let plain = arranged_audio(&lab).map_err(app_error)?;
    let pattern = |lab: &Lab| lab.snapshot().document().data().patterns[0].clone();
    let length = pattern(&lab).length.as_u64();
    add(&mut lab, NOTES, ("track", "Track"), "Volume")?;
    let line = status(&mut lab, NOTES)?;
    assert!(line.contains("Listen with Loop pattern"), "{line}");
    assert!(lanes(&lab, 0)?.is_empty());
    for (across, value) in [(0.002, 0.), (0.5, 0.25)] {
        let place = at(&lab, NOTES, crate::app::roll::LEFT, across, value)?;
        Driver::new(&mut lab.ui).click_at(place)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    // A point can be put on the very end, but not after it.
    let from = at(&lab, NOTES, crate::app::roll::LEFT, 0.8, 0.5)?;
    let to = at(&lab, NOTES, crate::app::roll::LEFT, 1.2, 0.5)?;
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    let lane = pattern(&lab).automation[0].clone();
    let times: Vec<_> = lane.points.iter().map(|point| point.at.as_u64()).collect();
    assert_eq!(times, [0, length / 2, length]);
    assert_ne!(arranged_audio(&lab).map_err(app_error)?, plain);
    Ok(())
}

/// What a pattern cannot change is shown with its reason.
#[test]
fn a_pattern_says_what_it_cannot_change() -> TestResult {
    let mut lab = patterned()?;
    let (items, names) = section(&mut lab, NOTES, ("track", "Track"))?;
    let pitch = names
        .iter()
        .position(|name| name == "Pitch")
        .ok_or("pitch")?;
    assert!(names[pitch - 1].contains("pitch automation"), "{names:?}");
    let before = lab.revision();
    assert!(
        Driver::new(&mut lab.ui).click_item(&items, pitch).is_err() || lab.revision() == before
    );
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Ok(())
}

/// A lane for a module comes with a slot, and goes with it.
#[test]
fn a_pattern_lane_changes_a_module() -> TestResult {
    let mut lab = patterned()?;
    let preview = |lab: &Lab| -> Result<_, Failure> {
        let snapshot = lab.snapshot();
        let data = snapshot.document().data();
        let mut player =
            perty_render::owned_patch::jobs::pattern_loop::PatternLoopPlayback::prepare_pattern(
                &snapshot,
                data.patterns[0].id,
                data.instruments[0].id,
                perty_core::units::DeviceSampleRate::new(48000)?,
            )?;
        let mut audio = vec![0.; 48000];
        assert!(player.render(&mut audio)?.event_diagnostics.is_empty());
        Ok((audio, player.parameter_warnings().to_vec()))
    };
    let (dry, warning) = preview(&lab)?;
    assert!(warning.is_empty());
    let plain = arranged_audio(&lab).map_err(app_error)?;
    let pattern = |lab: &Lab| lab.snapshot().document().data().patterns[0].clone();
    let before = pattern(&lab);
    let filter = {
        let snapshot = lab.snapshot();
        let nodes = &snapshot.document().data().instruments[0].patch.graph.nodes;
        let filter = (nodes.iter())
            .find(|node| {
                matches!(
                    node.definition,
                    perty_project::graph::NodeDefinition::Filter(_)
                )
            })
            .ok_or("filter")?;
        format!("node-{}", filter.id.as_u64())
    };
    add(&mut lab, NOTES, (&filter, "Filter 1"), "Cutoff")?;
    let place = at(&lab, NOTES, crate::app::roll::LEFT, 0.002, 0.1)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    enter(&mut lab, NOTES, "point-value", "200")?;
    let after = pattern(&lab);
    let cutoff = after.automation[0].points[0].value.as_normalized().as_f32();
    assert!((cutoff - 1. / 3.).abs() < 0.00001);
    assert_eq!(
        (after.node_slots.len(), after.automation[0].points.len()),
        (1, 1)
    );
    assert_eq!(after.notes, before.notes);
    let (filtered, warning) = preview(&lab)?;
    assert!(warning.is_empty());
    assert!(filtered != dry, "the loop must play the filter lane");
    assert_ne!(arranged_audio(&lab).map_err(app_error)?, plain);

    points(&mut lab, NOTES, "Remove all points")?;
    let cleared = pattern(&lab);
    assert_eq!(cleared.node_slots, after.node_slots);
    assert!(cleared.automation[0].points.is_empty());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(pattern(&lab), after);

    // The clip can open the slot, which stops the arrangement, and bind it again.
    let bound = |lab: &Lab| {
        let snapshot = lab.snapshot();
        let placement = &snapshot.document().data().placements[0];
        placement.bindings()[0].node
    };
    let first = bound(&lab);
    assert!(first.is_some());
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    panel_in(&mut lab, SONG, "stripe-right", "Inspector")?;
    let pages = part(&lab, SONG, "music-tabs")?;
    lab.ui.reveal_child(&pages, "automation")?;
    Driver::new(&mut lab.ui).settle()?;
    let slot = format!("music-slot-{}", after.node_slots[0].id.as_u64());
    choose(&mut lab, SONG, &slot, "Unbound")?;
    assert_eq!(bound(&lab), None);
    let (unbound, warning) = preview(&lab)?;
    assert!(warning.iter().any(|s| s.contains("Loop skips lane")));
    assert!(unbound == dry, "an unbound filter lane should be skipped");
    let line = status_of(&mut lab, SONG, "placement-status")?;
    assert!(line.contains("has no module for Filter 1"), "{line}");
    choose(&mut lab, SONG, &slot, "Filter 1")?;
    assert_eq!(bound(&lab), first);
    let line = part(&lab, SONG, "placement-status-line")?;
    assert!(lab.ui.find_descendant(&line, "placement-status")?.is_none());

    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let remove = part(&lab, NOTES, "remove-lane")?;
    Driver::new(&mut lab.ui).click(&remove)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(pattern(&lab), before);
    Ok(())
}

/// Replaces what a field in the panel's toolbar holds.
fn enter(lab: &mut Lab, tab: &str, key: &str, text: &str) -> TestResult {
    let field = part(lab, tab, key)?;
    let bar = part(lab, tab, "automation-bar")?;
    lab.ui.reveal(&bar)?;
    Driver::new(&mut lab.ui).settle()?;
    // A narrow toolbar keeps the field in its overflow menu.
    crate::app::tests::unfold(&mut lab.ui, &field)?;
    lab.ui.reveal(&field)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    driver.click(&field)?;
    driver.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.type_text(text)?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

/// A point can be given its exact time and value.
#[test]
fn a_point_is_typed_in_place() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    for across in [0.25, 0.5] {
        let place = at(&lab, SONG, arrangement::LEFT, across, 0.5)?;
        Driver::new(&mut lab.ui).click_at(place)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    let read = |lab: &Lab| Ok::<_, Failure>(values(&lanes(lab, 0)?[0]));
    let bar = BAR.as_u64();
    enter(&mut lab, SONG, "point-value", "12.5")?;
    assert_eq!(read(&lab)?[1], (2 * bar, 0.125));
    // The time can pass another point, and the same point stays selected.
    enter(&mut lab, SONG, "point-time", "7")?;
    assert_eq!(read(&lab)?[0], (7, 0.125));
    enter(&mut lab, SONG, "point-value", "100")?;
    assert_eq!(read(&lab)?[0], (7, 1.));
    // The field shows tenths. Leaving it alone keeps the rest, typing them does not.
    enter(&mut lab, SONG, "point-value", "49.96")?;
    assert_eq!(read(&lab)?[0], (7, 0.4996));
    let before = lab.revision();
    let field = part(&lab, SONG, "point-value")?;
    Driver::new(&mut lab.ui).click(&field)?;
    Driver::new(&mut lab.ui).key(KeyCode::Enter)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.revision(), before);
    // Editing starts from every digit, not from the tenths.
    let field = part(&lab, SONG, "point-value")?;
    Driver::new(&mut lab.ui).click(&field)?;
    for key in [KeyCode::End, KeyCode::Backspace, KeyCode::Enter] {
        Driver::new(&mut lab.ui).key(key)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(read(&lab)?[0], (7, 0.499));
    enter(&mut lab, SONG, "point-value", "50")?;
    assert_eq!(read(&lab)?[0], (7, 0.5));
    enter(&mut lab, SONG, "point-value", "100")?;
    // Two points cannot share a time.
    let before = lab.revision();
    enter(&mut lab, SONG, "point-time", &bar.to_string())?;
    assert_eq!(lab.revision(), before);
    enter(&mut lab, SONG, "point-value", "100")?;
    assert_eq!(lab.revision(), before);
    Ok(())
}

/// A switch is set by the names of its two values.
#[test]
fn a_switch_is_set_by_name() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Mute")?;
    let place = at(&lab, SONG, arrangement::LEFT, 0.25, 0.1)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(values(&lanes(&lab, 0)?[0])[0].1, 0.);
    choose(&mut lab, SONG, "point-switch", "Muted")?;
    assert_eq!(values(&lanes(&lab, 0)?[0])[0].1, 1.);
    Ok(())
}

/// The smallest window that Studio is made for still has room for a curve.
#[test]
fn a_small_window_keeps_the_curve_within_reach() -> TestResult {
    for (tab, patterns) in [(SONG, false), (NOTES, true)] {
        let mut lab = if patterns { patterned()? } else { arranged()? };
        add(&mut lab, tab, ("track", "Track"), "Volume")?;
        lab.ui.set_viewport(Viewport::new(900., 600., 1.)?)?;
        lab.ui.ui_settings().set_zoom(pert_ui::UiZoom::new(1.25)?)?;
        Driver::new(&mut lab.ui).settle()?;
        let curve = part(&lab, tab, "automation-curve")?;
        lab.ui.reveal(&curve)?;
        Driver::new(&mut lab.ui).settle()?;
        let height = lab.ui.bounds(&curve)?.ok_or("curve")?.height();
        assert!(
            height >= crate::app::curves::HEIGHT,
            "{tab}: {height} of {}",
            crate::app::curves::HEIGHT
        );
        let left = if patterns {
            crate::app::roll::LEFT
        } else {
            arrangement::LEFT
        };
        let place = at(&lab, tab, left, 0.1, 0.5)?;
        Driver::new(&mut lab.ui).click_at(place)?;
        Driver::new(&mut lab.ui).settle()?;
        // The fields have the longest text now, and still leave the curve its room.
        enter(&mut lab, tab, "point-time", "480")?;
        enter(&mut lab, tab, "point-value", "25")?;
        let curve = part(&lab, tab, "automation-curve")?;
        let height = lab.ui.bounds(&curve)?.ok_or("curve")?.height();
        assert!(height >= crate::app::curves::HEIGHT, "{tab}: {height}");
        let points = shown(&lab, tab, "value")?;
        assert_eq!(points, [Value::Text("25%".to_owned())], "{tab}");
        // The menu opens from the part of the toolbar that is folded away.
        self::points(&mut lab, tab, "Copy all points")?;
        let line = if patterns {
            "roll-help"
        } else {
            "placement-status"
        };
        assert_eq!(status_of(&mut lab, tab, line)?, "Copied 1 point");
        let snapshot = lab.snapshot();
        let data = snapshot.document().data();
        let times: Vec<_> = if patterns {
            let lanes = data.patterns.iter().flat_map(|pattern| &pattern.automation);
            lanes
                .flat_map(|lane| &lane.points)
                .map(|point| point.at.as_u64())
                .collect()
        } else {
            values(&lanes(&lab, 0)?[0])
                .into_iter()
                .map(|(at, _)| at)
                .collect()
        };
        assert_eq!(times, [480], "{tab}");
    }
    Ok(())
}

/// Picks an entry of the menu for all points of the lane.
fn points(lab: &mut Lab, tab: &str, name: &str) -> TestResult {
    let menu = part(lab, tab, "lane-points")?;
    crate::app::tests::unfold(&mut lab.ui, &menu)?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    driver.click(&trigger)?;
    driver.settle()?;
    let items = driver.exposed_part(&menu, "items")?;
    let index = (driver.semantics(&items)?.items.iter())
        .position(|item| item.name.as_deref() == Some(name))
        .ok_or("entry")?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

/// A curve goes from a track to a pattern, whose panel shares what was copied.
#[test]
fn all_points_of_a_lane_are_copied_to_another() -> TestResult {
    const PASTE: &str = "Replace all with copied points";
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    let length = BAR.as_u64();
    for (at_tick, value) in [(0., 0.2), (0.125, 0.8)] {
        let place = at(&lab, SONG, arrangement::LEFT, at_tick, value)?;
        Driver::new(&mut lab.ui).click_at(place)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    let from = lanes(&lab, 0)?[0].clone();
    assert_eq!(from.points.len(), 2);
    let revision = lab.revision();
    points(&mut lab, SONG, "Copy all points")?;
    points(&mut lab, SONG, PASTE)?;
    assert_eq!(lab.revision(), revision);

    // A switch cannot hold them.
    add(&mut lab, SONG, ("track", "Track"), "Mute")?;
    let revision = lab.revision();
    points(&mut lab, SONG, PASTE)?;
    assert_eq!(lab.revision(), revision);
    let line = status_of(&mut lab, SONG, "placement-status")?;
    assert!(line.contains("switch"), "{line}");

    open(&mut lab, Workspace::Patterns, "note-editor")?;
    panel(&mut lab, NOTES, "Automation")?;
    let curve = part(&lab, NOTES, "automation-curve")?;
    lab.ui.reveal(&curve)?;
    Driver::new(&mut lab.ui).settle()?;
    add(&mut lab, NOTES, ("track", "Track"), "Pan")?;
    let lane = |lab: &Lab| {
        let snapshot = lab.snapshot();
        snapshot.document().data().patterns[0].automation[0].clone()
    };
    // What the lane had goes away.
    let place = at(&lab, NOTES, crate::app::roll::LEFT, 0.6, 0.4)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    let own = lane(&lab);
    assert_eq!(own.points.len(), 1);
    points(&mut lab, NOTES, PASTE)?;
    let pasted = lane(&lab);
    let read: Vec<_> = (pasted.points.iter())
        .map(|point| (point.at.as_u64(), point.value, point.curve))
        .collect();
    let copied: Vec<_> = (from.points.iter())
        .map(|point| (point.at.as_u64(), point.value, point.curve))
        .collect();
    assert_eq!(read, copied);
    assert!(read[1].0 <= length);
    points(&mut lab, NOTES, "Remove all points")?;
    assert!(lane(&lab).points.is_empty());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lane(&lab), pasted);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lane(&lab), own);

    // A song goes on after the pattern does.
    open(&mut lab, Workspace::Arrangement, "timeline")?;
    choose(&mut lab, SONG, "automation-lane", "Track → Volume")?;
    let place = at(&lab, SONG, arrangement::LEFT, 0.9, 0.5)?;
    Driver::new(&mut lab.ui).click_at(place)?;
    Driver::new(&mut lab.ui).settle()?;
    points(&mut lab, SONG, "Copy all points")?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let revision = lab.revision();
    points(&mut lab, NOTES, PASTE)?;
    assert_eq!(lab.revision(), revision);
    let line = status_of(&mut lab, NOTES, "roll-help")?;
    assert!(line.contains("end of the pattern"), "{line}");
    Ok(())
}

#[test]
fn automation_reverses_outside_the_plot_and_can_start_in_fine_mode() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("instrument", "Instrument"), "Pan")?;
    let place = |value| at(&lab, SONG, arrangement::LEFT, 0.25, value);
    let (start, beyond, back) = (place(0.5)?, place(2.)?, place(1.5)?);
    let primary = PointerButton::Primary;
    Driver::new(&mut lab.ui).click_at(start)?;
    Driver::new(&mut lab.ui).settle()?;
    let before = lab.revision();
    pointer(&mut lab.ui, start, PointerKind::Press(primary))?;
    pointer(&mut lab.ui, beyond, PointerKind::Move)?;
    lab.ui.native_modifiers(pert_ui::Modifiers {
        shift: true,
        ..Default::default()
    })?;
    pointer(&mut lab.ui, back, PointerKind::Move)?;
    lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
    assert_eq!(before, lab.revision());
    pointer(&mut lab.ui, back, PointerKind::Release(primary))?;
    Driver::new(&mut lab.ui).settle()?;
    let value = values(&lanes(&lab, 0)?[0])[0].1;
    assert!((value - 0.95).abs() < 0.001, "{value}");
    lab.history(pert_ui::KeyChord::primary('z'))?;
    lab.ui.native_modifiers(pert_ui::Modifiers {
        shift: true,
        ..Default::default()
    })?;
    let upper = at(&lab, SONG, arrangement::LEFT, 0.25, 1.)?;
    Driver::new(&mut lab.ui).drag(start, upper)?;
    lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
    Driver::new(&mut lab.ui).settle()?;
    let value = values(&lanes(&lab, 0)?[0])[0].1;
    assert!((value - 0.55).abs() < 0.001, "{value}");
    Ok(())
}

#[test]
fn shift_click_becomes_a_drag_with_mixed_precision() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("instrument", "Instrument"), "Pan")?;
    let start = at(&lab, SONG, arrangement::LEFT, 0.25, 0.5)?;
    let top = at(&lab, SONG, arrangement::LEFT, 0.25, 1.)?;
    Driver::new(&mut lab.ui).click_at(start)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.ui.native_modifiers(pert_ui::Modifiers {
        shift: true,
        ..Default::default()
    })?;
    pointer(
        &mut lab.ui,
        start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, start.offset(0., -2.)?, PointerKind::Move)?;
    lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
    pointer(
        &mut lab.ui,
        start.offset(0., -4.)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    Driver::new(&mut lab.ui).settle()?;
    let value = values(&lanes(&lab, 0)?[0])[0].1;
    let height = (start.y() - top.y()) * 2.;
    assert!(((value - 0.5) * height - 2.2).abs() < 0.01, "{value}");
    Ok(())
}

#[test]
fn master_lane_changes_export_and_undo_preserves_the_track() -> TestResult {
    let mut lab = arranged()?;
    let plain = arranged_audio(&lab).map_err(app_error)?;
    choose(&mut lab, SONG, "automation-scope", "Master & returns")?;
    add(&mut lab, SONG, ("master", "Master"), "Volume")?;
    let first = at(&lab, SONG, arrangement::LEFT, 0.001, 0.)?;
    Driver::new(&mut lab.ui).click_at(first)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(
        lab.snapshot().document().data().automation[0].points.len(),
        1
    );
    assert_ne!(plain, arranged_audio(&lab).map_err(app_error)?);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert!(
        lab.snapshot().document().data().automation[0]
            .points
            .is_empty()
    );
    assert_eq!(plain, arranged_audio(&lab).map_err(app_error)?);
    let menu = part(&lab, SONG, "add-lane")?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    driver.click(&trigger)?;
    driver.settle()?;
    let items = driver.exposed_part(&menu, "items")?;
    let index = driver
        .semantics(&items)?
        .items
        .iter()
        .position(|item| item.name.as_deref() == Some("Track lanes"))
        .ok_or("scope")?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    assert!(lanes(&lab, 0)?.is_empty());
    Ok(())
}

#[test]
fn timeline_zoom_moves_the_automation_ruler() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    let timeline = part(&lab, SONG, "timeline")?;
    let rect = lab.ui.bounds(&timeline)?.ok_or("timeline")?;
    let anchor = Point::new(
        rect.x() + arrangement::LEFT + (rect.width() - arrangement::LEFT) * 0.5,
        rect.y() + arrangement::TOP + 12.,
    )?;
    lab.ui
        .key_input(KeyCode::primary(), pert_ui::KeyAction::Press)?;
    pointer(
        &mut lab.ui,
        anchor,
        PointerKind::Scroll(Point::new(0., -200.)?),
    )?;
    lab.ui
        .key_input(KeyCode::primary(), pert_ui::KeyAction::Release)?;
    Driver::new(&mut lab.ui).settle()?;
    let first = at(&lab, SONG, arrangement::LEFT, 0.001, 0.5)?;
    Driver::new(&mut lab.ui).click_at(first)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(values(&lanes(&lab, 0)?[0])[0].0, BAR.as_u64());
    Ok(())
}

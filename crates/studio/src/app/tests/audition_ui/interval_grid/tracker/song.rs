//! The Tracker over every track in Arrangement.
mod edit;
mod select;
use super::{
    super::automation::{Failure, SONG, status_of},
    *,
};
use pert_ui::InspectValue as Value;
use perty_project::automation::SongTick;

const EDITOR: &str = "embedded-roll";

/// Two tracks with a clip each, in the second and the first bar, with all tracks shown.
fn all_tracks() -> Result<(Lab, WidgetId), Failure> {
    mounted(clips(&[(0, 1, 0), (1, 0, 1)])?)
}

/// The arrangement lab with clips, each by its track, bar and pattern.
fn clips(clips: &[(usize, u64, usize)]) -> Result<Song, Failure> {
    let mut song = arrangement::lab().map_err(app_error)?;
    let snapshot = song.core.snapshot();
    let tracks: Vec<_> = arrangement::tracks(&snapshot)
        .map(|track| track.id)
        .collect();
    let patterns = &snapshot.document().data().patterns;
    for &(track, bar, pattern) in clips {
        let at = SongTick::new(bar * phrase::BAR.as_u64());
        let _clip = arrangement::place_link(&mut song, tracks[track], at, patterns[pattern].id)
            .map_err(app_error)?;
    }
    Ok(song)
}

fn mounted(song: Song) -> Result<(Lab, WidgetId), Failure> {
    let mut lab = Lab::mount(song)?;
    open(&mut lab, Workspace::Arrangement, EDITOR)?;
    lab.edit_as(EDITOR, "Tracker")?;
    lab.click("embedded-roll-all-tracks")?;
    let node = lab.ui.find_descendant(&lab.root, "song-tracker")?;
    let node = node.ok_or("song tracker")?;
    lab.ui.focus(&node)?;
    Ok((lab, node))
}

fn told(lab: &Lab, node: &WidgetId, name: &str) -> Result<Value, Failure> {
    let details = crate::app::tests::ui_pilot::inspect(&lab.ui, node)?.details;
    let Some(Value::Object(song)) = details.properties.get("song") else {
        return Err("song".into());
    };
    Ok(song.get(name).ok_or("entry")?.clone())
}

fn entries(value: Value, name: &str) -> Result<Vec<Value>, Failure> {
    let Value::List(entries) = value else {
        return Err("list".into());
    };
    let read = entries.into_iter().map(|entry| match entry {
        Value::Object(fields) => fields.get(name).cloned().ok_or_else(|| "field".into()),
        _ => Err("object".into()),
    });
    read.collect()
}

#[test]
fn every_track_is_shown_and_enter_selects_a_clip() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = all_tracks()?;
    let before = lab.revision();
    let text = |value: &str| Value::Text(value.to_owned());
    // Answer is in the first bar, on the second track.
    let notes = entries(told(&lab, &node, "cells")?, "note")?;
    assert_eq!(notes.first(), Some(&text("C5")));
    assert_eq!(
        entries(told(&lab, &node, "clips")?, "text")?,
        [text("Answer")]
    );
    Driver::new(&mut lab.ui).key(Tab)?;
    Driver::new(&mut lab.ui).key(Enter)?;
    Driver::new(&mut lab.ui).settle()?;
    let objects = &lab.session.nav.objects;
    let Some(Object::Placement(first)) = objects.current(Workspace::Arrangement)? else {
        return Err("no clip".into());
    };
    let snapshot = lab.snapshot();
    let answer = snapshot.document().data().patterns[1].id;
    assert_eq!(objects.pattern()?.get()?, Some(answer));
    // The other clip starts in the next bar.
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::named(Tab).shifted(), Tab)?;
    let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
        return Err("row length".into());
    };
    let bar = phrase::BAR.as_u64() / step as u64;
    for _ in 0..bar {
        Driver::new(&mut lab.ui).key(ArrowDown)?;
    }
    Driver::new(&mut lab.ui).key(Enter)?;
    Driver::new(&mut lab.ui).settle()?;
    let second = lab.session.nav.objects.current(Workspace::Arrangement)?;
    assert!(second.is_some() && second != Some(Object::Placement(first)));
    assert_eq!(lab.revision(), before);
    let line = status_of(&mut lab, SONG, "placement-status")?;
    assert_eq!(line, "Rise · Selected clip");

    // The pattern comes back with the switch, and the song keeps its row.
    lab.click("embedded-roll-all-tracks")?;
    let shown = |lab: &Lab, key: &str| {
        let components = lab.ui.inspect().components;
        components.iter().any(|c| c.visible && c.key == key)
    };
    assert!(shown(&lab, EDITOR) && !shown(&lab, "song-tracker"));
    lab.click("embedded-roll-all-tracks")?;
    let Value::Object(cursor) = told(&lab, &node, "cursor")? else {
        return Err("cursor".into());
    };
    assert_eq!(cursor["row"], Value::Number(bar as f64));
    Ok(())
}

#[test]
fn shared_automation_moves_once_in_song_time_and_can_be_cancelled() -> TestResult {
    use perty_project::{
        authoring::operations::{AutomationEdit, AutomationLaneDraft, ProjectOperation as Op},
        automation::AutomationCurve,
        notes::ClipTick,
        sampling::UnitValue,
        timeline::{ClipPoint, MixParameter, RelativeTarget},
    };
    let mut song = clips(&[(0, 0, 0), (0, 1, 0)])?;
    let pattern = song.core.snapshot().document().data().patterns[0].id;
    let draft = AutomationLaneDraft::Pattern {
        pattern,
        target: RelativeTarget::ThisTrackPerformanceMix(MixParameter::Pan),
        points: vec![ClipPoint {
            at: ClipTick::new(0),
            value: UnitValue::try_from(0.5)?,
            curve: AutomationCurve::Linear,
        }],
    };
    song.apply(Op::Automation(AutomationEdit::Create(draft)))
        .map_err(app_error)?;
    let (mut lab, node) = mounted(song)?;
    let columns = |lab: &Lab| entries(told(lab, &node, "columns")?, "shows");
    let pan = Value::Text(format!("P{} · Pan (%)", pattern.as_u64()));
    assert!(columns(&lab)?.contains(&pan));
    lab.click("embedded-roll-automation")?;
    assert!(!columns(&lab)?.contains(&pan));
    lab.click("embedded-roll-automation")?;
    assert!(columns(&lab)?.contains(&pan));
    let bounds = lab.ui.bounds(&node)?.ok_or("song")?;
    let start = Point::new(bounds.x() + 338., bounds.y() + 57.5)?;
    let end = start.offset(23., 23.)?;
    let before = lab.revision();
    pointer(
        &mut lab.ui,
        start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(lab.revision(), before);
    Driver::new(&mut lab.ui).drag(start, end)?;
    Driver::new(&mut lab.ui).settle()?;
    let read = |lab: &Lab| {
        lab.snapshot().document().data().patterns[0].automation[0]
            .points
            .clone()
    };
    let points = read(&lab);
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].value, UnitValue::try_from(0.75)?);
    assert!(points[0].at.as_u64() > 0);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(read(&lab)[0].at.as_u64(), 0);
    Ok(())
}

#[test]
fn track_curve_uses_song_time_before_the_first_clip() -> TestResult {
    use perty_project::{
        authoring::operations::{
            AutomationEdit, AutomationLaneDraft, ProjectOperation as Op, TrackTarget,
        },
        automation::{
            AbsoluteTarget, AutomationCurve, AutomationPoint, TargetOwner, TrackLaneTarget,
        },
        sampling::UnitValue,
        values::ParameterKey,
    };
    let mut song = clips(&[(0, 1, 0)])?;
    let track = arrangement::tracks(&song.core.snapshot())
        .next()
        .ok_or("track")?
        .id;
    let draft = AutomationLaneDraft::Track {
        track: TrackTarget::Existing(track),
        target: TrackLaneTarget::Absolute(AbsoluteTarget {
            owner: TargetOwner::Track(track),
            parameter: ParameterKey::try_from("volume".to_owned())?.into(),
        }),
        points: vec![AutomationPoint {
            at: SongTick::new(0),
            value: UnitValue::try_from(0.5)?,
            curve: AutomationCurve::Linear,
        }],
    };
    song.apply(Op::Automation(AutomationEdit::Create(draft)))
        .map_err(app_error)?;
    let (mut lab, node) = mounted(song)?;
    let bounds = lab.ui.bounds(&node)?.ok_or("song")?;
    let start = Point::new(bounds.x() + 338., bounds.y() + 57.5)?;
    Driver::new(&mut lab.ui).drag(start, start.offset(23., 23.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    let snapshot = lab.snapshot();
    let track = arrangement::tracks(&snapshot).next().ok_or("track")?;
    let point = &track.automation[0].points[0];
    assert_eq!(point.value, UnitValue::try_from(0.75)?);
    assert!((1..phrase::BAR.as_u64()).contains(&point.at.as_u64()));
    assert!(snapshot.document().data().patterns[0].automation.is_empty());
    Ok(())
}

#[test]
fn all_tracks_scrolls_in_both_directions_without_editing() -> TestResult {
    let mut project = clips(&[(0, 0, 0), (1, 0, 1), (0, 4, 0)])?
        .core
        .snapshot()
        .document()
        .candidate();
    // A four-note chord makes the columns wider than the viewport.
    for note in &mut project.patterns[0].notes {
        note.start = perty_project::notes::ClipTick::new(0);
    }
    let (mut lab, node) = mounted(Song::of(project).map_err(app_error)?)?;
    let revision = lab.revision();
    let cursor = told(&lab, &node, "cursor")?;
    let first = |lab: &Lab| entries(told(lab, &node, "columns")?, "column");
    let r = lab.ui.bounds(&node)?.ok_or("tracker")?;
    let y = r.y() + r.height() - 4.;
    let left = Point::new(r.x() + 85., y)?;
    let right = Point::new(r.x() + r.width() - 30., y)?;
    let columns = first(&lab)?;
    Driver::new(&mut lab.ui).drag(left, right)?;
    assert_ne!(first(&lab)?, columns);
    Driver::new(&mut lab.ui).drag(right, left)?;
    assert_eq!(first(&lab)?, columns);
    let at = Point::new(r.x() + 120., r.y() + 65.)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.pointer(at, PointerKind::Scroll(Point::new(0., 20.)?))?;
    driver.advance(std::time::Duration::from_millis(120))?;
    assert_eq!(told(&lab, &node, "first_row")?, Value::Number(1.));
    assert_eq!(told(&lab, &node, "first_row_y")?, Value::Number(34.5));
    assert_eq!(told(&lab, &node, "cursor")?, cursor);
    assert_eq!(lab.revision(), revision);
    Ok(())
}

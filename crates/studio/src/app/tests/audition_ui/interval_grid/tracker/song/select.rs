//! Which notes are selected, and which clip keys write in.
use super::*;
use edit::{ids, note, press, status, to_answer};
use pert_ui::KeyChord;
use perty_project::{
    notes::{ClipTick, TickSpan},
    timeline::Placement,
};

fn count(lab: &Lab, node: &WidgetId) -> Result<Value, Failure> {
    told(lab, node, "selected_notes")
}

/// The clips of one track, after a change of the document.
fn changed(
    placed: &[(usize, u64, usize)],
    change: impl FnOnce(&mut perty_project::document::ProjectCandidate) -> TestResult,
) -> Result<(Lab, WidgetId), Failure> {
    let mut project = clips(placed)?.core.snapshot().document().candidate();
    change(&mut project)?;
    mounted(Song::of(project).map_err(app_error)?)
}

#[test]
fn notes_selected_in_the_pattern_are_marked_until_the_cursor_moves() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = all_tracks()?;
    to_answer(&mut lab)?;
    lab.click("embedded-roll-all-tracks")?;
    let roll = lab.ui.find_descendant(&lab.root, EDITOR)?.ok_or("roll")?;
    lab.edit_as(EDITOR, "Piano Roll")?;
    lab.ui.focus(&roll)?;
    Driver::new(&mut lab.ui).chord(KeyChord::primary('a'), KeyA)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.edit_as(EDITOR, "Tracker")?;
    lab.click("embedded-roll-all-tracks")?;
    lab.ui.focus(&node)?;
    assert_eq!(count(&lab, &node)?, Value::Number(4.));
    let before = lab.revision();
    press(&mut lab, &[Minus])?;
    assert_eq!(lab.revision(), before);
    assert_eq!(
        status(&mut lab)?,
        "Move the cursor to select notes here first"
    );
    press(&mut lab, &[ArrowRight])?;
    assert_eq!(count(&lab, &node)?, Value::Number(1.));
    Ok(())
}

#[test]
fn several_selected_clips_are_not_written_in() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = mounted(clips(&[(1, 0, 1), (1, 1, 1)])?)?;
    lab.click("embedded-roll-step-record")?;
    let timeline = lab.ui.find_descendant(&lab.root, "timeline")?;
    let r = lab
        .ui
        .bounds(&timeline.ok_or("timeline")?)?
        .ok_or("bounds")?;
    let track = r.y() + arrangement::TOP + (r.height() - arrangement::TOP) * 0.75;
    Driver::new(&mut lab.ui).click_at(Point::new(r.x() + 20., track)?)?;
    lab.ui.focus(&node)?;
    to_answer(&mut lab)?;
    // Between the first two notes, where the clip is one of two that are selected.
    press(
        &mut lab,
        &[ArrowDown, ArrowDown, ArrowDown, ArrowDown, ArrowDown],
    )?;
    let before = ids(&lab, 1).len();
    press(&mut lab, &[KeyZ])?;
    assert_eq!(ids(&lab, 1).len(), before);
    // Enter selects only the one at the cursor.
    press(&mut lab, &[Enter, KeyZ])?;
    assert_eq!(ids(&lab, 1).len(), before + 1);
    Ok(())
}

#[test]
fn a_row_where_two_clips_meet_belongs_to_the_one_it_names() -> TestResult {
    use KeyCode::*;
    let bar = phrase::BAR.as_u64();
    let (mut lab, node) = changed(&[(1, 0, 1), (1, 1, 0)], |project| {
        for placement in &mut project.placements {
            if let Placement::Pattern(clip) = placement {
                if clip.start.as_u64() == 0 {
                    clip.length_override = Some(TickSpan::new(bar - 60));
                } else {
                    clip.start = SongTick::new(bar - 60);
                }
            }
        }
        Ok(())
    })?;
    lab.click("embedded-roll-step-record")?;
    lab.ui.focus(&node)?;
    to_answer(&mut lab)?;
    press(&mut lab, &[Enter])?;
    let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
        return Err("row length".into());
    };
    for _ in 0..bar / step as u64 - 1 {
        press(&mut lab, &[ArrowDown])?;
    }
    let before = lab.revision();
    press(&mut lab, &[KeyZ])?;
    assert_eq!(lab.revision(), before);
    assert!(status(&mut lab)?.starts_with("Keys only sound here"));
    // The clip that the row names starts after the row does.
    press(&mut lab, &[Enter, KeyZ])?;
    assert_eq!(lab.revision(), before);
    assert!(status(&mut lab)?.starts_with("The clip is not heard where this row starts"));
    Ok(())
}

#[test]
fn a_step_shorter_than_a_row_goes_on_inside_it() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = changed(&[(1, 0, 1)], |project| {
        project.editor.row_grid.ticks_per_row =
            perty_project::editor::EditorTicksPerRow::try_from(960)?;
        Ok(())
    })?;
    lab.click("embedded-roll-step-record")?;
    lab.ui.focus(&node)?;
    to_answer(&mut lab)?;
    press(&mut lab, &[Enter, KeyZ, KeyZ])?;
    let written = [note(&lab, 1, 0)?, note(&lab, 1, 2)?];
    assert_eq!(
        written.map(|n| (n.pitch.as_u8(), n.start)),
        [(60, ClipTick::new(0)), (60, ClipTick::new(240)),]
    );
    Ok(())
}

#[test]
fn a_block_of_several_patterns_is_forgotten_when_the_song_is_left() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = mounted(clips(&[(0, 0, 0), (1, 0, 1)])?)?;
    press(&mut lab, &[ArrowRight])?;
    let right = KeyChord::named(ArrowRight).shifted();
    for _ in 0..6 {
        Driver::new(&mut lab.ui).chord(right, ArrowRight)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(count(&lab, &node)?, Value::Number(2.));
    lab.click("embedded-roll-all-tracks")?;
    lab.click("embedded-roll-all-tracks")?;
    lab.ui.focus(&node)?;
    assert_eq!(count(&lab, &node)?, Value::Number(0.));
    let before = lab.revision();
    press(&mut lab, &[Delete])?;
    assert_eq!(lab.revision(), before);
    Ok(())
}

#[test]
fn a_note_selected_in_the_song_is_let_go_when_its_pattern_is_shown() -> TestResult {
    let (mut lab, node) = all_tracks()?;
    to_answer(&mut lab)?;
    assert_eq!(count(&lab, &node)?, Value::Number(1.));
    // Twice, since the pattern is already in the editor the second time.
    for _ in 0..2 {
        lab.click("embedded-roll-all-tracks")?;
        lab.click("embedded-roll-all-tracks")?;
        assert_eq!(count(&lab, &node)?, Value::Number(0.));
        lab.ui.focus(&node)?;
        press(&mut lab, &[KeyCode::ArrowDown, KeyCode::ArrowUp])?;
        assert_eq!(count(&lab, &node)?, Value::Number(1.));
    }
    Ok(())
}

//! Edits of notes where clips play them.
use super::*;
use perty_project::{
    identity::NoteId,
    notes::{ClipTick, Note},
    timeline::Placement,
};

pub(super) fn note(lab: &Lab, pattern: usize, at: usize) -> Result<Note, Failure> {
    let snapshot = lab.snapshot();
    let pattern = &snapshot.document().data().patterns[pattern];
    let mut notes: Vec<_> = pattern.notes.iter().collect();
    notes.sort_by_key(|note| (note.start, note.pitch));
    Ok((*notes.get(at).ok_or("note")?).clone())
}

pub(super) fn ids(lab: &Lab, pattern: usize) -> Vec<NoteId> {
    let snapshot = lab.snapshot();
    let pattern = &snapshot.document().data().patterns[pattern];
    pattern.notes.iter().map(|note| note.id).collect()
}

pub(super) fn press(lab: &mut Lab, keys: &[KeyCode]) -> TestResult {
    for key in keys {
        Driver::new(&mut lab.ui).key(*key)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

/// Moves the cursor to the first note of the second track, which is in the first bar.
pub(super) fn to_answer(lab: &mut Lab) -> TestResult {
    press(lab, &[KeyCode::Tab, KeyCode::ArrowRight])
}

pub(super) fn status(lab: &mut Lab) -> Result<String, Failure> {
    status_of(lab, SONG, "placement-status")
}

#[test]
fn typing_changes_the_note_of_the_pattern_in_one_undo() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = all_tracks()?;
    to_answer(&mut lab)?;
    let before = note(&lab, 1, 0)?;
    assert_eq!(told(&lab, &node, "selected_notes")?, Value::Number(1.));
    let answer = lab.snapshot().document().data().patterns[1].id;
    assert_eq!(lab.session.nav.objects.pattern()?.get()?, Some(answer));

    // Velocity 40 in hex, from the next column.
    let start = lab.revision();
    press(&mut lab, &[ArrowRight, Digit4, Digit0])?;
    assert_eq!(told(&lab, &node, "typed")?, Value::Text("40".into()));
    assert_eq!(lab.revision(), start);
    press(&mut lab, &[Enter])?;
    let level = note(&lab, 1, 0)?
        .velocity
        .as_unit()
        .as_normalized()
        .as_f32();
    assert!((level - 64. / 127.).abs() < 1e-6);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(note(&lab, 1, 0)?, before);

    // The pitch goes up with plus, and Delete removes the note.
    lab.ui.focus(&node)?;
    press(&mut lab, &[ArrowLeft, Equal])?;
    assert_eq!(note(&lab, 1, 0)?.pitch.as_u8(), before.pitch.as_u8() + 1);
    let count = ids(&lab, 1).len();
    press(&mut lab, &[Delete])?;
    assert_eq!(ids(&lab, 1).len(), count - 1);
    assert!(!ids(&lab, 1).contains(&before.id));
    Ok(())
}

#[test]
fn a_block_over_two_tracks_is_one_edit() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = all_tracks()?;
    // Both patterns are in the second bar when Answer is there too.
    let snapshot = lab.snapshot();
    let data = snapshot.document().data();
    let tracks: Vec<_> = arrangement::tracks(&snapshot).map(|t| t.id).collect();
    let bar = SongTick::new(phrase::BAR.as_u64());
    let _clip = arrangement::place_link(
        &mut lab.session.owner.borrow_mut(),
        tracks[1],
        bar,
        data.patterns[1].id,
    )
    .map_err(app_error)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.ui.focus(&node)?;
    let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
        return Err("row length".into());
    };
    press(&mut lab, &[ArrowRight, ArrowRight])?;
    for _ in 0..phrase::BAR.as_u64() / step as u64 {
        press(&mut lab, &[ArrowDown])?;
    }
    for _ in 0..6 {
        Driver::new(&mut lab.ui)
            .chord(pert_ui::KeyChord::named(ArrowRight).shifted(), ArrowRight)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    let marked = told(&lab, &node, "selected_notes")?;
    assert_eq!(marked, Value::Number(2.));
    let old = (note(&lab, 0, 0)?, note(&lab, 1, 0)?);
    let start = lab.revision();
    // The cursor came to the velocity.
    press(&mut lab, &[Minus])?;
    assert_ne!(lab.revision(), start);
    let new = (note(&lab, 0, 0)?, note(&lab, 1, 0)?);
    assert!(new.0 != old.0 && new.1 != old.1);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!((note(&lab, 0, 0)?, note(&lab, 1, 0)?), old);
    Ok(())
}

#[test]
fn keys_write_only_in_the_selected_clip() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = all_tracks()?;
    lab.click("embedded-roll-step-record")?;
    lab.ui.focus(&node)?;
    to_answer(&mut lab)?;
    // An empty row in the clip, which is not selected yet.
    let empty = |lab: &Lab| -> Result<bool, Failure> {
        Ok(told(lab, &node, "selected_notes")? == Value::Number(0.))
    };
    let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
        return Err("row length".into());
    };
    let mut row = 0;
    while !empty(&lab)? {
        press(&mut lab, &[ArrowDown])?;
        row += step as u64;
    }
    let count = ids(&lab, 1).len();
    press(&mut lab, &[KeyZ])?;
    assert_eq!(ids(&lab, 1).len(), count);
    assert!(status(&mut lab)?.starts_with("Keys only sound here"));

    press(&mut lab, &[Enter, KeyZ])?;
    assert_eq!(ids(&lab, 1).len(), count + 1);
    // It is where the cursor was, in the time of the pattern.
    let added = note(&lab, 1, 1)?;
    assert_eq!((added.pitch.as_u8(), added.start), (60, ClipTick::new(row)));
    Ok(())
}

#[test]
fn a_note_that_two_clips_play_is_changed_once_or_not_at_all() -> TestResult {
    use KeyCode::*;
    // Answer is in the first bar and in the third, there 30 ticks late.
    let mut project = clips(&[(1, 0, 1), (1, 2, 1)])?
        .core
        .snapshot()
        .document()
        .candidate();
    for placement in &mut project.placements {
        if let Placement::Pattern(clip) = placement
            && clip.start.as_u64() > 0
        {
            clip.start = SongTick::new(clip.start.as_u64() + 30);
        }
    }
    let (mut lab, node) = mounted(Song::of(project).map_err(app_error)?)?;
    to_answer(&mut lab)?;
    let old = note(&lab, 1, 0)?;
    let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
        return Err("row length".into());
    };
    // From the first note of the first clip to the first note of the second.
    let down = pert_ui::KeyChord::named(ArrowDown).shifted();
    for _ in 0..phrase::BAR.as_u64() * 2 / step as u64 {
        Driver::new(&mut lab.ui).chord(down, ArrowDown)?;
    }
    assert_eq!(told(&lab, &node, "selected_notes")?, Value::Number(4.));
    // The same change for both is one change.
    press(&mut lab, &[Minus])?;
    assert_eq!(note(&lab, 1, 0)?.pitch.as_u8(), old.pitch.as_u8() - 1);
    // 50 ticks after the row is another time in the pattern for each clip.
    let right = pert_ui::KeyChord::named(ArrowRight).shifted();
    for _ in 0..3 {
        Driver::new(&mut lab.ui).chord(right, ArrowRight)?;
    }
    let before = lab.revision();
    press(&mut lab, &[Digit3, Digit2, Enter])?;
    assert_eq!(lab.revision(), before);
    assert!(status(&mut lab)?.starts_with("This would give one note different times"));
    // Back on the row, it would come before the start of the second clip.
    press(&mut lab, &[Delete])?;
    assert_eq!(lab.revision(), before);
    assert_eq!(status(&mut lab)?, "The note would start before its clip");
    Ok(())
}

#[test]
fn copied_notes_become_new_ones_only_where_a_clip_is_heard() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = all_tracks()?;
    to_answer(&mut lab)?;
    let start = ids(&lab, 1).len();
    let down = pert_ui::KeyChord::named(ArrowDown).shifted();
    for _ in 0..8 {
        Driver::new(&mut lab.ui).chord(down, ArrowDown)?;
    }
    assert_eq!(told(&lab, &node, "selected_notes")?, Value::Number(2.));
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('c'), KeyC)?;
    // Two rows on there are none yet.
    press(&mut lab, &[Home, ArrowDown, ArrowDown])?;
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('v'), KeyV)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(ids(&lab, 1).len(), start + 2);
    assert_eq!(status(&mut lab)?, "Pasted 2 notes");
    let added = note(&lab, 1, 1)?;
    assert_eq!(
        (added.start, added.pitch),
        (ClipTick::new(240), note(&lab, 1, 0)?.pitch)
    );
    // A new note can be deleted with its voice.
    lab.ui.focus(&node)?;
    press(&mut lab, &[Home, ArrowDown, ArrowDown, Delete])?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(ids(&lab, 1).len(), start + 1);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(ids(&lab, 1).len(), start);

    // The second track has no clip in the second bar.
    lab.ui.focus(&node)?;
    press(&mut lab, &[End])?;
    let before = lab.revision();
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('v'), KeyV)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.revision(), before);
    assert_eq!(
        status(&mut lab)?,
        "Notes can only be pasted where a clip is heard"
    );
    Ok(())
}

#[test]
fn clips_of_one_pattern_get_the_same_new_notes_once() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = mounted(clips(&[(0, 0, 1), (1, 0, 1), (1, 1, 1)])?)?;
    to_answer(&mut lab)?;
    let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
        return Err("row length".into());
    };
    let bar = phrase::BAR.as_u64() / step as u64;
    let start = ids(&lab, 1).len();
    let down = pert_ui::KeyChord::named(ArrowDown).shifted();
    let key = |lab: &mut Lab, letter, code| -> TestResult {
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary(letter), code)?;
        Driver::new(&mut lab.ui).settle()?;
        Ok(())
    };
    // The same notes in both clips are one set of new notes.
    for _ in 0..2 * bar - 1 {
        Driver::new(&mut lab.ui).chord(down, ArrowDown)?;
    }
    key(&mut lab, 'c', KeyC)?;
    press(&mut lab, &[Home, ArrowDown])?;
    let before = lab.revision();
    key(&mut lab, 'v', KeyV)?;
    assert_ne!(lab.revision(), before, "{}", status(&mut lab)?);
    assert_eq!(ids(&lab, 1).len(), 2 * start);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    Ok(())
}

#[test]
fn clips_of_one_pattern_do_not_get_different_new_notes_in_a_row() -> TestResult {
    use KeyCode::*;
    for late in [0, 10] {
        // Two patterns, and then one of them twice.
        let song = clips(&[(1, 0, 1), (1, 1, 0), (1, 2, 1), (1, 3, 1)])?;
        let mut project = song.core.snapshot().document().candidate();
        for note in &mut project.patterns[0].notes {
            note.start = ClipTick::new(note.start.as_u64() + late);
        }
        let (mut lab, node) = mounted(Song::of(project).map_err(app_error)?)?;
        to_answer(&mut lab)?;
        let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
            return Err("row length".into());
        };
        let bar = phrase::BAR.as_u64() / step as u64;
        for _ in 0..2 * bar - 1 {
            let down = pert_ui::KeyChord::named(ArrowDown).shifted();
            Driver::new(&mut lab.ui).chord(down, ArrowDown)?;
        }
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('c'), KeyC)?;
        press(&mut lab, &[ArrowDown, ArrowDown])?;
        let before = lab.revision();
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('v'), KeyV)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(lab.revision(), before);
        assert!(
            status(&mut lab)?.starts_with("These clips share a pattern"),
            "{late}"
        );
    }
    Ok(())
}

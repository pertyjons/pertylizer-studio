use super::*;
use crate::song::Song;
use perty_project::{authoring::operations::AtomicEdit, editor::NoteLaneIntent};

type Checked<T = ()> = Result<T, Error>;
const ROW: TickSpan = TickSpan::new(240);

/// The first pattern with notes given as a start and a length in rows and a stored voice.
fn song(notes: &[(u64, u64, Option<u8>)]) -> Checked<Song> {
    let mut data = crate::app::arrangement::lab()?
        .core
        .snapshot()
        .document()
        .candidate();
    let pattern = &mut data.patterns[0];
    assert!(pattern.notes.len() >= notes.len());
    pattern.notes.truncate(notes.len());
    pattern.note_order = pattern.notes.iter().map(|note| note.id).collect();
    for (note, (start, length, voice)) in pattern.notes.iter_mut().zip(notes) {
        note.start = ClipTick::new(start * ROW.as_u64());
        note.duration = Some(TickSpan::new(length * ROW.as_u64()));
        let lane = voice.map(VoiceLaneIndex::new);
        let stored = lane.map(|lane| NoteLaneIntent {
            note: note.id,
            lane,
        });
        data.editor.note_lanes.extend(stored);
    }
    Song::of(data)
}

fn bar(song: &Song) -> Checked<Bar> {
    let snapshot = song.core.snapshot();
    let id = snapshot.document().data().patterns[0].id;
    let mut bar = Bar::grid(&snapshot, id)?;
    bar.poly = true;
    Ok(bar)
}

/// The voice of each note, in the order that they were added.
fn shown(song: &Song) -> Checked<Vec<usize>> {
    let bar = bar(song)?;
    let voices = Voices::build(&bar, ROW);
    let data = bar.source.document().data();
    let shown = data.patterns[0].note_order.iter();
    let shown = shown.map(|id| Some(voices.locate(&bar, *id, ROW)?.1 + 1));
    Ok(shown.collect::<Option<_>>().ok_or("A note is not shown")?)
}

fn stored_count(song: &Song) -> usize {
    let snapshot = song.core.snapshot();
    snapshot.document().data().editor.note_lanes.len()
}

/// Pastes notes given as a start and a length in rows and a voice from 1.
fn paste(song: &mut Song, notes: &[(u64, u64, usize)]) -> Checked {
    let bar = bar(song)?;
    let source = perty_project::authoring::operations::NoteDraft::from(bar.note(bar.notes[0].0)?);
    let notes = notes.iter().map(|(start, length, voice)| {
        let draft = NoteDraft {
            start: ClipTick::new(start * ROW.as_u64()),
            duration: Some(TickSpan::new(length * ROW.as_u64())),
            ..source.clone()
        };
        (draft, voice - 1)
    });
    let ops = copies(&bar, ROW, &notes.collect::<Vec<_>>())?;
    song.apply_all(AtomicEdit::new(ops))
}

fn step(song: &mut Song, note: usize, forward: bool) -> Checked {
    let bar = bar(song)?;
    let id = bar.source.document().data().patterns[0].note_order[note];
    song.apply_all(AtomicEdit::new(moved(&bar, ROW, id, forward)?))
}

#[test]
fn pasted_notes_are_in_the_voice_where_they_are_pasted() -> Checked {
    // Voice 2 sounds all along, with a stored voice or without one.
    for stored in [None, Some(1)] {
        let mut song = song(&[(0, 8, None), (0, 8, stored)])?;
        paste(&mut song, &[(2, 1, 2), (4, 2, 2), (5, 2, 2)])?;
        assert_eq!(shown(&song)?, [1, 2, 2, 2, 2], "{stored:?}");
        // Only the note in the way got a voice.
        assert_eq!(stored_count(&song), 4);
    }
    // A long one goes over the start of another.
    let mut song = song(&[(0, 1, None), (4, 1, None), (4, 1, None)])?;
    paste(&mut song, &[(2, 4, 2)])?;
    assert_eq!(shown(&song)?, [1, 1, 2, 2]);
    Ok(())
}

#[test]
fn a_note_that_stays_does_not_push_the_next_one_away() -> Checked {
    let mut song = song(&[(0, 4, None), (1, 6, None), (2, 6, None), (5, 3, None)])?;
    assert_eq!(shown(&song)?, [1, 2, 3, 1]);
    paste(&mut song, &[(3, 1, 1), (3, 1, 2), (3, 1, 3), (6, 1, 1)])?;
    assert_eq!(shown(&song)?, [1, 2, 3, 1, 1, 2, 3, 1]);
    Ok(())
}

#[test]
fn a_note_moves_into_a_voice_that_sounds_and_no_other_note_moves() -> Checked {
    let mut song = song(&[(0, 8, None), (0, 8, None), (4, 1, None)])?;
    assert_eq!(shown(&song)?, [1, 2, 3]);
    step(&mut song, 2, false)?;
    assert_eq!(shown(&song)?, [1, 2, 2]);
    step(&mut song, 2, false)?;
    assert_eq!(shown(&song)?, [1, 2, 1]);
    assert!(step(&mut song, 2, false).is_err());
    Ok(())
}

#[test]
fn notes_on_one_row_change_places() -> Checked {
    for stored in [None, Some(1)] {
        let mut song = song(&[(0, 2, None), (0, 2, stored), (0, 2, None)])?;
        step(&mut song, 0, true)?;
        assert_eq!(shown(&song)?, [2, 1, 3], "{stored:?}");
        step(&mut song, 0, true)?;
        assert_eq!(shown(&song)?, [3, 1, 2], "{stored:?}");
        // The voice that it leaves stays empty.
        step(&mut song, 0, true)?;
        assert_eq!(shown(&song)?, [4, 1, 2], "{stored:?}");
    }
    Ok(())
}

#[test]
fn a_longer_or_later_note_moves_no_other_note() -> Checked {
    use crate::app::roll::properties::{NoteValue, changes};
    let change = |song: &mut Song, note: usize, value| -> Checked {
        let bar = bar(song)?;
        let id = bar.source.document().data().patterns[0].note_order[note];
        let ids = BTreeSet::from([id]);
        let ops = changes(&bar.source, bar.id, &ids, value, true, Some(ROW))?;
        song.apply_all(AtomicEdit::new(ops))
    };
    let length = |rows: u64| NoteValue::Length(TickSpan::new(rows * ROW.as_u64()));
    // The first note grows over the next one in its voice, and shrinks again.
    let mut song = song(&[(0, 2, None), (0, 2, None), (4, 2, None), (8, 1, None)])?;
    for rows in [6, 1] {
        change(&mut song, 0, length(rows))?;
        assert_eq!(shown(&song)?, [1, 2, 1, 1]);
    }
    // It also stays when it starts later, under a note in another voice or its own.
    change(&mut song, 1, length(6))?;
    change(
        &mut song,
        2,
        NoteValue::Start(ClipTick::new(5 * ROW.as_u64())),
    )?;
    change(
        &mut song,
        1,
        NoteValue::Start(ClipTick::new(3 * ROW.as_u64())),
    )?;
    assert_eq!(shown(&song)?, [1, 2, 1, 1]);
    // A pitch stores no voices.
    let count = stored_count(&song);
    change(&mut song, 3, NoteValue::Pitch(MidiNote::C4))?;
    assert_eq!(stored_count(&song), count);
    Ok(())
}

#[test]
fn a_chord_from_the_keys_starts_in_the_voice_of_the_cursor() -> Checked {
    let enter = |song: &mut Song, row: u64, pitches: &[u8], voice: usize| -> Checked {
        let bar = bar(song)?;
        let velocity = bar.notes[0].1.velocity;
        let tones = pitches.iter().map(|pitch| {
            Ok(Tone {
                start: ClipTick::new(row * ROW.as_u64()),
                length: ROW,
                pitch: MidiNote::new(*pitch)?,
                velocity,
            })
        });
        let tones = tones.collect::<Checked<Vec<_>>>()?;
        let ops = entered(&bar, ROW, &tones, voice - 1)?;
        song.apply_all(AtomicEdit::new(ops))
    };
    // Voices 1 and 3 sound all along, and voice 3 because it is stored.
    let mut song = song(&[(0, 8, None), (0, 8, Some(2))])?;
    enter(&mut song, 2, &[20], 3)?;
    enter(&mut song, 4, &[20, 24, 27], 1)?;
    assert_eq!(shown(&song)?, [1, 3, 3, 1, 2, 3]);
    // More notes on the row go to the next voices without a start there.
    enter(&mut song, 2, &[24, 27], 2)?;
    assert_eq!(shown(&song)?, [1, 3, 3, 1, 2, 3, 2, 4]);
    assert!(enter(&mut song, 6, &[30, 31], 256).is_err());
    Ok(())
}

#[test]
fn a_note_sounds_on_under_later_ones_in_its_voice() -> Checked {
    let song = song(&[(0, 6, Some(0)), (2, 1, Some(0)), (4, 1, Some(0))])?;
    let voices = Voices::build(&bar(&song)?, ROW);
    let row = |row: u64| ClipTick::new(row * ROW.as_u64());
    let held: Vec<_> = (0..8).filter(|i| voices.held(0, row(*i))).collect();
    assert_eq!(held, [1, 2, 3, 4, 5]);
    let covered: Vec<_> = (0..8)
        .filter(|i| voices.covered(0, row(*i), row(*i)))
        .collect();
    assert_eq!(covered, [2, 3, 4, 5]);
    let bar = bar(&song)?;
    // Rows without a start of their own, where the line is drawn.
    let last: Vec<_> = [1, 3, 5, 6, 7]
        .into_iter()
        .filter(|i| voices.last_sounds(&bar, 0, row(*i)))
        .collect();
    assert_eq!(last, [1]);
    assert_eq!(voices.first_heard(0, row(5)), row(0));
    assert_eq!(voices.first_heard(0, row(6)), row(6));
    Ok(())
}

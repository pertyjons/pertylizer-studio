use super::*;
#[test]
fn viewport_respects_pattern_and_voice_edges() -> Result<(), crate::document::Error> {
    let snapshot = crate::app::arrangement::lab()?.core.snapshot();
    let bar = Bar::grid(&snapshot, snapshot.document().data().patterns[0].id)?;
    let mut t = Tracker::default();
    t.rows.set(t.count(&bar));
    t.follow(t.tick(t.count(&bar) - 1));
    assert_eq!(t.top(&bar), 0);
    t.rows.set(4);
    t.follow(t.tick(t.count(&bar) - 1));
    assert_eq!(t.top(&bar), t.count(&bar) - 4);
    t.columns.set(4);
    t.folded.extend([0, 1]);
    assert_eq!(t.visible().count(), 5);
    t.voice = 4;
    t.reveal();
    assert_eq!(t.leftmost(), 0);
    assert_eq!(t.visible().nth(2), Some((2, GUTTER + 124., VOICE)));
    t.folded.clear();
    t.voice = t.max_voice();
    t.reveal();
    assert_eq!(t.leftmost() + 4, 256);
    t.width.set(100.);
    assert!(t.field_x(0, 3) < 100.);
    assert_eq!(t.field_x(0, FIELDS), 100.);
    Ok(())
}

#[test]
fn played_keys_take_the_voices_that_are_silent() -> Result<(), crate::document::Error> {
    use crate::app::playback::Part;
    use perty_render::owned_patch::jobs::LoopPassIndex;
    let snapshot = crate::app::tracker_lab()?.core.snapshot();
    let bar = Bar::grid(&snapshot, snapshot.document().data().patterns[0].id)?;
    let t = Tracker {
        lanes: Voices::build(&bar, STEP),
        ..Default::default()
    };
    let part = |start: u64, length: u64| Part {
        tone: Tone {
            start: ClipTick::new(start),
            length: TickSpan::new(length),
            pitch: MidiNote::C4,
            velocity: NoteVelocity::new(UnitValue::MAX),
        },
        pass: LoopPassIndex::new(0),
        latest: true,
        held: false,
        continued: false,
        recorded: false,
    };
    // Row 4 starts a chord in the first three voices, and the first two last into row 5.
    let voices = |take: &[Part]| {
        let cells = t.take_cells(take);
        (0..take.len()).map(|i| cells.voice(i)).collect::<Vec<_>>()
    };
    assert_eq!(voices(&[part(10, 100), part(970, 100)]), [Some(0), Some(3)]);
    // Two keys in one row stand side by side, and a held key keeps its column as it grows.
    assert_eq!(voices(&[part(0, 1), part(20, 1)]), [Some(0), Some(1)]);
    assert_eq!(voices(&[part(0, 2000), part(300, 1)]), [Some(0), Some(1)]);
    let take = [part(10, 500)];
    let cells = t.take_cells(&take);
    let at = |row| {
        cells
            .at(&take, 0, ClipTick::new(row))
            .map(|(_, first)| first)
    };
    assert_eq!(
        [at(0), at(240), at(480), at(720)],
        [Some(true), Some(false), Some(false), None]
    );
    Ok(())
}

#[test]
fn follow_moves_between_rows_and_stops_at_the_last_page() {
    let mut scroll = Scroll::default();
    let step = TickSpan::new(240);
    scroll.follow(1320, step, 6);
    assert_eq!(scroll.first(), 2);
    assert_eq!(scroll.y(ROW), ROW * 0.5);
    assert_eq!(scroll.y(2. * ROW), ROW * 1.5);
    assert_eq!(scroll.limited(2, 0).y(ROW), ROW);
}

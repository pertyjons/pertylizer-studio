use super::*;
use perty_core::midi::MidiNote;
use perty_project::{notes::NoteVelocity, sampling::UnitValue};

type TestResult = Result<(), crate::document::Error>;

fn heard(
    key: u8,
    pass: u64,
    start: u64,
    held: Option<u64>,
) -> Result<Heard, crate::document::Error> {
    Ok(Heard {
        key: MidiNote::new(key)?,
        velocity: NoteVelocity::new(UnitValue::MAX),
        pass: LoopPassIndex::new(pass),
        start: ClipTick::new(start),
        held: held.map(TickSpan::new),
    })
}

/// Start, length, whether it is from the latest pass and whether it is a continuation.
fn drawn(
    take: &Take,
    now: Option<(u64, u64)>,
) -> Result<Vec<(u64, u64, bool, bool)>, crate::document::Error> {
    let now = now.map(|(pass, at)| (LoopPassIndex::new(pass), ClipTick::new(at)));
    Ok(take
        .parts(PatternId::try_from(7)?, TickSpan::new(1000), now)
        .iter()
        .map(|p| {
            (
                p.tone.start.as_u64(),
                p.tone.length.as_u64(),
                p.latest,
                p.continued,
            )
        })
        .collect())
}

#[test]
fn a_held_key_grows_and_continues_across_the_wrap() -> TestResult {
    let id = PatternId::try_from(7)?;
    let mut take = Take::default();
    take.hear(id, heard(60, 2, 800, None)?);
    // The position can be older than the press.
    assert_eq!(drawn(&take, Some((2, 790)))?, [(800, 1, true, false)]);
    assert_eq!(drawn(&take, Some((2, 900)))?, [(800, 100, true, false)]);
    let wrapped = [(800, 200, true, false), (0, 50, true, true)];
    assert_eq!(drawn(&take, Some((3, 50)))?, wrapped);
    // Longer than the whole loop fills it once.
    let full = [(800, 200, true, false), (0, 800, true, true)];
    assert_eq!(drawn(&take, Some((5, 50)))?, full);
    take.hear(id, heard(60, 2, 800, Some(250))?);
    assert_eq!(drawn(&take, None)?, wrapped);
    // Another pattern shows nothing of it.
    let other = PatternId::try_from(8)?;
    assert!(take.parts(other, TickSpan::new(1000), None).is_empty());
    take.hear(other, heard(60, 0, 0, None)?);
    assert_eq!(drawn(&take, None)?, []);
    Ok(())
}

#[test]
fn only_the_two_latest_played_passes_stay() -> TestResult {
    let id = PatternId::try_from(7)?;
    let mut take = Take::default();
    take.hear(id, heard(60, 0, 100, Some(10))?);
    take.hear(id, heard(62, 0, 200, None)?);
    take.hear(id, heard(64, 3, 300, Some(10))?);
    let two = [
        (100, 10, false, false),
        (200, 1, false, false),
        (300, 10, true, false),
    ];
    assert_eq!(drawn(&take, None)?, two);
    // A key that is still down stays, whatever pass it began in.
    take.hear(id, heard(65, 4, 400, Some(10))?);
    let held = [
        (200, 1, false, false),
        (300, 10, false, false),
        (400, 10, true, false),
    ];
    assert_eq!(drawn(&take, None)?, held);
    // Pressing it again replaces a press whose release was lost.
    take.hear(id, heard(62, 4, 500, None)?);
    let again = [
        (300, 10, false, false),
        (400, 10, true, false),
        (500, 1, true, false),
    ];
    assert_eq!(drawn(&take, None)?, again);
    for n in 0..300 {
        take.hear(id, heard(70, 4, n, Some(1))?);
    }
    assert_eq!(drawn(&take, None)?.len(), CAPACITY);
    Ok(())
}

use super::*;
fn sample() -> Result<Bar, Error> {
    let snapshot = crate::app::arrangement::lab()?.core.snapshot();
    Ok(Bar::grid(
        &snapshot,
        snapshot.document().data().patterns[0].id,
    )?)
}

#[test]
fn stretch_preserves_auto_length() -> Result<(), Error> {
    let mut data = sample()?.source.document().candidate();
    let pattern = &mut data.patterns[0];
    let id = pattern.id;
    let first = pattern.notes[0].id;
    let second = pattern.notes[1].id;
    pattern.notes[1].duration = None;
    let snapshot = crate::song::Song::of(data)?.core.snapshot();
    let bar = Bar::grid(&snapshot, id)?;
    let changes = Settings::new(Tool::Stretch, STEP, [150, 0, 0, 0])?
        .changes(&bar, &BTreeSet::from([first, second]))?;
    let draft = bar.replacement(second, changes[&second])?;
    assert_eq!(draft.duration, None);
    assert_eq!(draft.start.as_u64(), 1440);
    Ok(())
}

#[test]
fn timing_respects_selection_edges_and_swing() -> Result<(), Error> {
    let mut bar = sample()?;
    let (first, second) = (bar.notes[0].0, bar.notes[1].0);
    let ids = BTreeSet::from([first, second]);
    bar.notes[0].1.start = ClipTick::new(220);
    bar.notes[0].1.length = TickSpan::new(100);
    let quantized = Settings::new(Tool::Quantize, STEP, [50, 50, 0, 0])?.changes(&bar, &ids)?;
    assert_eq!(quantized[&first].start.as_u64(), 260);
    assert!(!quantized.contains_key(&second));
    let reversed = Settings::new(Tool::Reverse, STEP, [0; 4])?.changes(&bar, &ids)?;
    assert_eq!(reversed[&first].start.as_u64(), 1340);
    assert_eq!(reversed[&second].start.as_u64(), 220);
    let scaled = Settings::new(Tool::Stretch, STEP, [50, 0, 0, 0])?.changes(&bar, &ids)?;
    assert_eq!(scaled[&second].start.as_u64(), 590);
    assert_eq!(scaled[&second].length.as_u64(), 240);
    assert_eq!(scaled[&first].start.as_u64(), 220);
    Ok(())
}

#[test]
fn repeatable_variation_and_velocity_ramp() -> Result<(), Error> {
    let bar = sample()?;
    let ids = bar.notes.iter().map(|(id, _)| *id).collect();
    let humanize =
        |seed| Settings::new(Tool::Humanize, STEP, [20, 10, 20, seed])?.changes(&bar, &ids);
    assert_eq!(humanize(1)?, humanize(1)?);
    assert_ne!(humanize(1)?, humanize(2)?);
    let levels = Settings::new(Tool::Velocity, STEP, [0, 20, 60, 0])?.changes(&bar, &ids)?;
    for ((id, _), expected) in bar.notes.iter().zip([20., 40., 60., 80.]) {
        assert!(
            (levels[id].velocity.as_unit().as_normalized().as_f32() * 127. - expected).abs()
                < 0.001
        );
    }
    Ok(())
}

#[test]
fn invalid_edits_and_no_ops_are_refused() -> Result<(), Error> {
    let mut bar = sample()?;
    let ids = bar.notes.iter().map(|(id, _)| *id).collect();
    for (tool, values) in [
        (Tool::Quantize, [100, 0, 0, 0]),
        (Tool::Transpose, [0, 6, 0, 0]),
        (Tool::Stretch, [200, 0, 0, 0]),
    ] {
        assert!(
            Settings::new(tool, STEP, values)?
                .changes(&bar, &ids)
                .is_err()
        );
    }
    assert!(Settings::new(Tool::Stretch, STEP, [0; 4]).is_err());
    bar.poly = true;
    bar.notes[1].1.start = ClipTick::new(0);
    let transpose = Settings::new(Tool::Transpose, STEP, [4, 0, 0, 0])?;
    assert!(
        transpose
            .changes(&bar, &BTreeSet::from([bar.notes[0].0]))
            .is_err()
    );
    Ok(())
}

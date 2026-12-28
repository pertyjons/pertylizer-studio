use super::*;
use crate::song::Song;
use perty_project::authoring::operations::AtomicEdit;

fn first_pattern(song: &Song) -> (ProjectSnapshot, PatternId, Vec<NoteId>) {
    let snapshot = song.core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    let (id, notes) = (pattern.id, pattern.notes.iter().map(|n| n.id).collect());
    (snapshot, id, notes)
}

fn seedless() -> Result<Song, Error> {
    let mut data = crate::app::arrangement::lab()?
        .core
        .snapshot()
        .document()
        .candidate();
    data.seed = None;
    Song::of(data)
}

fn levels(song: &Song, shade: Shade) -> Vec<Option<String>> {
    let snapshot = song.core.snapshot();
    let notes = &snapshot.document().data().patterns[0].notes;
    notes
        .iter()
        .map(|n| shade.read(n).map(|v| v.to_string()))
        .collect()
}

#[test]
fn switching_a_mixed_selection_keeps_the_levels_that_exist() -> Result<(), Error> {
    for shade in [Shade::Accent, Shade::Gate, Shade::Probability] {
        let mut song = seedless()?;
        let (start, pattern, notes) = first_pattern(&song);
        let pair = BTreeSet::from([notes[0], notes[1]]);
        let one = BTreeSet::from([notes[0]]);
        song.apply_all(AtomicEdit::new(shade.set(
            &start,
            pattern,
            &one,
            Some(Percent(30.)),
        )?))?;
        let mixed = song.core.snapshot();
        song.apply_all(AtomicEdit::new(shade.switch(&mixed, pattern, &pair, true)?))?;
        let first = shade.first().to_string();
        assert_eq!(levels(&song, shade)[..2], [Some("30".into()), Some(first)]);
        // The others are as they were, and so is everything else about the two.
        let on = song.core.snapshot();
        assert_eq!(levels(&song, shade)[2..], vec![None; notes.len() - 2]);
        assert!(shade.switch(&on, pattern, &pair, true)?.is_empty());
        song.apply_all(AtomicEdit::new(shade.switch(&on, pattern, &pair, false)?))?;
        let off = song.core.snapshot();
        assert_eq!(
            off.document().data().patterns,
            start.document().data().patterns
        );
    }
    Ok(())
}

#[test]
fn only_a_first_probability_brings_the_seed() -> Result<(), Error> {
    let mut song = seedless()?;
    let (start, pattern, notes) = first_pattern(&song);
    let ids = BTreeSet::from([notes[0]]);
    let seeds = |ops: &[Op]| {
        ops.iter()
            .filter(|op| matches!(op, Op::SetProjectSeed(_)))
            .count()
    };
    assert_eq!(seeds(&Shade::Gate.switch(&start, pattern, &ids, true)?), 0);
    assert!(
        Shade::Probability
            .switch(&start, pattern, &ids, false)?
            .is_empty()
    );
    let ops = Shade::Probability.switch(&start, pattern, &ids, true)?;
    assert_eq!(seeds(&ops), 1);
    song.apply_all(AtomicEdit::new(ops))?;
    let on = song.core.snapshot();
    let others = Shade::Probability.switch(&on, pattern, &notes.iter().copied().collect(), true)?;
    assert!(!others.is_empty());
    assert_eq!(seeds(&others), 0);
    Ok(())
}

#[test]
fn a_level_reads_as_typed_and_out_of_range_is_refused() -> Result<(), Error> {
    let song = seedless()?;
    let (start, pattern, notes) = first_pattern(&song);
    let ids = BTreeSet::from([notes[0]]);
    for text in ["0", "7", "70 %", "33.3", "100"] {
        let level = Percent::parse(text)?;
        for shade in [Shade::Accent, Shade::Gate, Shade::Probability] {
            let ops = shade.set(&start, pattern, &ids, Some(level))?;
            let mut song = seedless()?;
            song.apply_all(AtomicEdit::new(ops))?;
            assert_eq!(
                levels(&song, shade)[0].as_deref(),
                Some(text.trim_end_matches(" %"))
            );
        }
    }
    for text in ["", "-1", "nan", "inf", "x"] {
        assert!(Percent::parse(text).is_err(), "{text}");
    }
    let high = Some(Percent::parse("250")?);
    assert!(Shade::Accent.set(&start, pattern, &ids, high).is_ok());
    assert!(Shade::Gate.set(&start, pattern, &ids, high).is_err());
    assert!(Shade::Probability.set(&start, pattern, &ids, high).is_err());
    for (text, accent) in [("1e300", false), ("1e-50", false), ("100.000001", true)] {
        let level = Some(Percent::parse(text)?);
        let accepted = |shade: Shade| shade.set(&start, pattern, &ids, level).is_ok();
        assert_eq!(accepted(Shade::Accent), accent, "{text}");
        assert!(
            !accepted(Shade::Gate) && !accepted(Shade::Probability),
            "{text}"
        );
    }
    assert_eq!(Percent::parse("-0")?.to_string(), "0");
    // A step from a whole percentage stores the same as the next one typed.
    let stored = |n: u32| -> Result<f32, Error> {
        Ok(Percent::parse(&n.to_string())?.factor().ok_or("level")?)
    };
    for n in 0..100 {
        let up = Percent(Percent::of(stored(n)?).shown().0 + 1.);
        let down = Percent(Percent::of(stored(n + 1)?).shown().0 - 1.);
        assert_eq!(up.factor(), Some(stored(n + 1)?));
        assert_eq!(down.factor(), Some(stored(n)?));
    }
    // Neighbouring stored values read as different numbers, and each reads back as itself.
    for stored in [0.7_f32, 1.25, 1e-6, 0.333] {
        let next = f32::from_bits(stored.to_bits() + 1);
        assert_ne!(
            Percent::of(stored).to_string(),
            Percent::of(next).to_string()
        );
        for value in [stored, next] {
            let shown = Percent::of(value).to_string();
            assert_eq!(Percent::parse(&shown)?.factor(), Some(value));
        }
    }
    Ok(())
}

/// An expression with nothing in it is stored as none, so switching on and off leaves no trace.
#[test]
fn every_switch_undoes_itself() -> Result<(), Error> {
    type Switch = fn(&mut NoteDraft, bool) -> Result<(), Error>;
    let switches: [Switch; 4] = [
        switch_glide,
        switch_vibrato,
        ornament::switch,
        |draft, on| {
            set_ghost(draft, on);
            Ok(())
        },
    ];
    for switch in switches {
        let mut song = seedless()?;
        let (start, pattern, notes) = first_pattern(&song);
        let ids = BTreeSet::from([notes[0]]);
        for on in [true, false] {
            let now = song.core.snapshot();
            let ops = edits(&now, pattern, &ids, |_, draft| switch(draft, on))?;
            assert_eq!(ops.len(), 1);
            song.apply_all(AtomicEdit::new(ops))?;
        }
        let end = song.core.snapshot();
        assert_eq!(
            end.document().data().patterns,
            start.document().data().patterns
        );
    }
    Ok(())
}

#[test]
fn hits_are_split_at_the_edges_of_the_pattern() -> Result<(), Error> {
    use perty_project::notes::{OrnamentHitCount, OrnamentPlacement};
    let song = seedless()?;
    let (snapshot, pattern, notes) = first_pattern(&song);
    let bar = phrase::Bar::grid(&snapshot, pattern)?;
    let mut draft = phrase::note_draft(bar.note(notes[0])?);
    let figure = ornament::of(&mut draft)?;
    figure.count = OrnamentHitCount::new(4);
    figure.spacing = TickSpan::new(100);
    let mut tone = bar.notes[0].1;
    let mut hits = |placement, start| {
        figure.placement = placement;
        tone.start = ClipTick::new(start);
        let mut hits = ornament::Hits::default();
        hits.add(figure, tone, TickSpan::new(1000));
        let heard: Vec<_> = hits.heard.iter().map(|hit| hit.start.as_u64()).collect();
        (heard, hits.early.len())
    };
    // The note itself is not one of them.
    assert_eq!(hits(OrnamentPlacement::OnBeat, 0), (vec![100, 200, 300], 0));
    assert_eq!(hits(OrnamentPlacement::OnBeat, 800), (vec![900], 0));
    assert_eq!(hits(OrnamentPlacement::LeadIn, 0), (vec![], 1));
    assert_eq!(hits(OrnamentPlacement::LeadIn, 150), (vec![50], 1));
    // A hit too late for any pattern is not an early one.
    figure.count = OrnamentHitCount::new(2);
    figure.spacing = TickSpan::new(u64::MAX);
    figure.placement = OrnamentPlacement::OnBeat;
    let mut late = ornament::Hits::default();
    late.add(figure, tone, TickSpan::new(1000));
    assert!(late.heard.is_empty() && late.early.is_empty());
    figure.count = OrnamentHitCount::new(1);
    let mut none = ornament::Hits::default();
    none.add(figure, tone, TickSpan::new(1000));
    assert!(none.heard.is_empty() && none.early.is_empty());
    Ok(())
}

#[test]
fn an_ornament_that_cannot_play_is_refused_also_when_the_pitch_moves() -> Result<(), Error> {
    use perty_project::notes::OrnamentHitCount;
    let mut song = seedless()?;
    let (start, pattern, notes) = first_pattern(&song);
    let ids = BTreeSet::from([notes[0]]);
    let set = |count: u32, offset: f32| {
        edits(&start, pattern, &ids, |_, draft| {
            let figure = ornament::of(draft)?;
            figure.count = OrnamentHitCount::new(count);
            figure.pitch_offset = PitchOffset::try_from(Semitones::new(offset)?)?;
            Ok(())
        })
    };
    assert!(set(65, 0.).is_err());
    for count in [0, 1, 64] {
        let mut song = seedless()?;
        song.apply_all(AtomicEdit::new(set(count, 0.)?))?;
        let (now, _, _) = first_pattern(&song);
        let stored = now.document().data().patterns[0].notes[0].ornament.clone();
        assert_eq!(stored.map(|o| o.count.as_u32()), Some(count));
    }
    song.apply_all(AtomicEdit::new(set(2, 12.)?))?;
    let bar = phrase::Bar::grid(&song.core.snapshot(), pattern)?;
    let (_, tone) = bar.notes[0];
    let at = |pitch| -> Result<bool, Error> {
        let pitch = MidiNote::new(pitch)?;
        Ok(bar.replacement(notes[0], Tone { pitch, ..tone }).is_ok())
    };
    assert!(at(115)?);
    assert!(!at(116)?);
    Ok(())
}

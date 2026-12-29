//! Every expression and ornament is heard in the loop as it is in the arrangement.
use super::*;
use perty_core::{Gain, Milliseconds, Semitones};
use perty_project::{
    authoring::operations::{
        AtomicEdit, ClipSource, InstrumentEdit, InstrumentProperty, NoteDraft, PlaceClip,
        TrackTarget,
    },
    automation::SongTick,
    notes::{
        GlideFrom, GlideInterpolation, NoteExpression, NoteGlide, Ornament, OrnamentDynamics,
        OrnamentHitCount, OrnamentPlacement, OrnamentSpacing, Vibrato, VibratoShape,
    },
    sampling::UnitValue,
    timeline::LoopMode,
    values::{LinearGain, Transpose},
};
use perty_render::owned_patch::jobs::ArrangementPlayback;

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;
/// One bar at 120 BPM.
pub(super) const FRAMES: usize = 96_000;

pub(super) fn note(start: u64, length: u64, pitch: u8, level: f32) -> Result<NoteDraft, Error> {
    Ok(Tone {
        start: ClipTick::new(start),
        length: TickSpan::new(length),
        pitch: MidiNote::new(pitch)?,
        velocity: NoteVelocity::new(UnitValue::try_from(level)?),
    }
    .draft())
}

fn expressive(
    mut draft: NoteDraft,
    change: impl FnOnce(&mut NoteExpression) -> Result<(), Error>,
) -> Result<NoteDraft, Error> {
    let mut expression = NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: false,
        probability: None,
    };
    change(&mut expression)?;
    draft.expression = Some(expression);
    Ok(draft)
}

fn ornament(count: u32, offset: f32) -> Result<Ornament, Error> {
    Ok(Ornament {
        count: OrnamentHitCount::new(count),
        spacing: TickSpan::new(240),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Flat,
        placement: OrnamentPlacement::OnBeat,
        pitch_offset: Semitones::new(offset)?.try_into()?,
        grace_gate: UnitValue::try_from(0.5)?,
    })
}

/// A song with one clip that holds `notes` and starts at the beginning.
pub(super) fn song(notes: Vec<NoteDraft>) -> Result<Song, Error> {
    let snapshot = crate::app::arrangement::lab()?.core.snapshot();
    let mut project = snapshot.document().candidate();
    let pattern = project.patterns[0].id;
    project.transport.default_tempo = 120.0.try_into()?;
    project.transport.tempo_changes.clear();
    project.patterns[0].notes.clear();
    project.patterns[0].note_order.clear();
    project.editor.note_lanes.clear();
    let track = project.tracks[0].id();
    let mut song = Song::of(project)?;
    song.apply(Op::PlaceClip(PlaceClip {
        source: ClipSource::Pattern {
            pattern,
            transpose: Transpose::try_from(Semitones::ZERO)?,
            gain: LinearGain::try_from(Gain::UNITY)?,
        },
        track: TrackTarget::Existing(track),
        start: SongTick::new(0),
        length_override: None,
        loop_mode: LoopMode::Clip,
        node_bindings: Vec::new(),
    }))?;
    for draft in notes {
        song.apply(Op::AddNote {
            pattern: PatternTarget::Existing(pattern),
            draft,
        })?;
    }
    Ok(song)
}

pub(super) fn running(
    snapshot: &ProjectSnapshot,
) -> Result<(Sequence, Cursor, PatternLoopPlayback), Error> {
    let data = snapshot.document().data();
    let id = data.patterns[0].id;
    let source = Sequence::new(
        Bar::read(snapshot, id)?,
        snapshot.revision(),
        None,
        Default::default(),
    );
    let plan = PatternLoopPlayback::prepare_pattern(snapshot, id, data.instruments[0].id, RATE)?;
    Ok((source, Cursor::new(snapshot), plan))
}

pub(super) fn looped(snapshot: &ProjectSnapshot) -> Result<Vec<f32>, Error> {
    let (source, mut cursor, mut plan) = running(snapshot)?;
    let mut pcm = vec![0.; FRAMES * 2];
    for block in pcm.chunks_mut(512) {
        cursor.render(&source, &mut plan, block)?;
    }
    Ok(pcm)
}

pub(super) fn arranged(snapshot: &ProjectSnapshot) -> Result<Vec<f32>, Error> {
    let mut playback = ArrangementPlayback::prepare(snapshot, RATE)?;
    let mut pcm = vec![0.; FRAMES * 2];
    for block in pcm.chunks_mut(1024) {
        let _progress = playback.render(block, false)?;
    }
    Ok(pcm)
}

pub(super) fn power(pcm: &[f32]) -> f64 {
    pcm.iter().map(|v| f64::from(v * v)).sum()
}

/// How far `a` is from the nearest scaled copy of `b`, from 0 to 1.
pub(super) fn distance(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(a, b)| f64::from(a * b)).sum();
    1. - dot * dot / (power(a) * power(b))
}

/// Notes that are written out plainly must sound the same as the values that make them.
#[test]
fn loop_expression_sounds_like_the_notes_it_stands_for() -> Result<(), Error> {
    let plain = || note(960, 960, 60, 0.5);
    let ghost = expressive(note(960, 960, 60, 1.)?, |e| {
        e.ghost = true;
        Ok(())
    })?;
    let accent = expressive(plain()?, |e| {
        e.accent = Some(Gain::new(1.5)?.try_into()?);
        Ok(())
    })?;
    let gate = expressive(plain()?, |e| {
        e.gate = Some(UnitValue::try_from(0.5)?);
        Ok(())
    })?;
    let mut automatic = plain()?;
    automatic.duration = None;
    let mut decorated = plain()?;
    decorated.ornament = Some(ornament(2, 12.)?);
    let neutral = looped(&song(vec![plain()?])?.core.snapshot())?;
    for (name, draft, written) in [
        ("ghost", ghost, vec![note(960, 960, 60, 0.4)?]),
        ("accent", accent, vec![note(960, 960, 60, 0.75)?]),
        ("gate", gate, vec![note(960, 480, 60, 0.5)?]),
        ("automatic", automatic, vec![note(960, 2880, 60, 0.5)?]),
        (
            "ornament",
            decorated,
            vec![plain()?, note(1200, 120, 72, 0.5)?],
        ),
    ] {
        let heard = looped(&song(vec![draft])?.core.snapshot())?;
        assert!(power(&heard) > 0.1, "{name} is silent");
        assert!(heard != neutral, "{name} has no effect");
        assert!(
            heard == looped(&song(written)?.core.snapshot())?,
            "{name} differs from its notes"
        );
    }
    Ok(())
}

/// Counts how often the left channel rises through zero between two frames.
fn cycles(pcm: &[f32], from: usize, to: usize) -> usize {
    let left: Vec<_> = pcm[from * 2..to * 2].iter().step_by(2).collect();
    left.windows(2)
        .filter(|v| *v[0] <= 0. && *v[1] > 0.)
        .count()
}

#[test]
fn loop_pitch_expression_matches_the_arrangement() -> Result<(), Error> {
    let plain = || note(0, 1920, 69, 1.);
    let mut glide = plain()?;
    glide.glide = Some(NoteGlide {
        from: GlideFrom::Semitones(Semitones::new(-12.)?.try_into()?),
        time: Milliseconds::new(500.)?.try_into()?,
        interpolation: GlideInterpolation::Continuous,
    });
    let vibrato = expressive(plain()?, |e| {
        e.vibrato = Some(Vibrato {
            depth: Semitones::new(2.)?.try_into()?,
            rate: perty_core::Hertz::new(5.)?.try_into()?,
            delay: Milliseconds::new(0.)?.try_into()?,
            shape: VibratoShape::Square,
        });
        Ok(())
    })?;
    // Half a second of this key is not a whole number of cycles, so a new start is heard.
    let first = || note(0, 960, 68, 1.);
    let mut tied = note(960, 960, 72, 1.)?;
    tied.legato = true;
    let neutral = looped(&song(vec![plain()?])?.core.snapshot())?;
    let separate = looped(
        &song(vec![first()?, note(960, 960, 72, 1.)?])?
            .core
            .snapshot(),
    )?;
    for (name, notes, control) in [
        ("neutral", vec![plain()?], None),
        ("glide", vec![glide], Some(&neutral)),
        ("vibrato", vec![vibrato], Some(&neutral)),
        ("legato", vec![first()?, tied], Some(&separate)),
    ] {
        let snapshot = song(notes)?.core.snapshot();
        let heard = looped(&snapshot)?;
        let other = arranged(&snapshot)?;
        // The second of two joined notes may start at another phase. Its level and
        // pitch must agree, so compare those for every twentieth of a second.
        assert!(
            power(&heard) > 0.1 && power(&other) > 0.1,
            "{name} is silent"
        );
        let scale = (power(&heard) / power(&other)).sqrt();
        for from in (0..FRAMES / 2).step_by(2400) {
            let window = from * 2..(from + 2400) * 2;
            let (a, b) = (power(&heard[window.clone()]), power(&other[window]));
            assert!(
                (a.sqrt() - scale * b.sqrt()).abs() <= 0.02 * power(&heard).sqrt(),
                "{name} has another level than the arrangement at frame {from}"
            );
            let (a, b) = (
                cycles(&heard, from, from + 2400),
                cycles(&other, from, from + 2400),
            );
            assert!(a.abs_diff(b) <= 1, "{name} at frame {from}: {a} and {b}");
        }
        if name != "legato" {
            let apart = distance(&heard, &other);
            assert!(
                apart < 0.01,
                "{name} differs from the arrangement by {apart}"
            );
        }
        if let Some(control) = control {
            let effect = distance(&heard, control);
            assert!(effect > 0.05, "{name} has an effect of only {effect}");
        }
        if name == "glide" {
            // It starts an octave below and has arrived after half a second.
            let (low, high) = (cycles(&heard, 480, 5280), cycles(&heard, 28_800, 33_600));
            assert!((22..=26).contains(&low), "{low}");
            assert!((43..=45).contains(&high), "{high}");
        }
    }
    Ok(())
}

pub(super) fn replaced(song: &mut Song, draft: NoteDraft) -> Result<ProjectSnapshot, Error> {
    let snapshot = song.core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    song.apply(Op::Musical(MusicalEdit::ReplaceNote {
        pattern: PatternTarget::Existing(pattern.id),
        note: pattern.notes[0].id,
        draft,
    }))?;
    Ok(song.core.snapshot())
}

#[test]
fn the_loop_goes_on_when_a_change_cannot_be_played() -> Result<(), Error> {
    let mut song = song(vec![note(0, 960, 120, 1.)?])?;
    let before = song.core.snapshot();
    let (source, mut cursor, mut plan) = running(&before)?;
    let mut block = [0.; 512];
    cursor.render(&source, &mut plan, &mut block)?;

    // The grace notes would lie above the highest MIDI note.
    let mut draft = note(0, 960, 120, 1.)?;
    draft.ornament = Some(ornament(3, 12.)?);
    let refused = replaced(&mut song, draft.clone())?;
    source.update(&before, &refused)?;
    let mut sounded = false;
    for _ in 0..8 {
        cursor.render(&source, &mut plan, &mut block)?;
        sounded |= block.iter().any(|v| v.abs() > 0.001);
        assert_eq!(plan.snapshot_revision(), before.revision());
    }
    assert!(sounded, "the notes from before play on");
    let standing = cursor.standing(&plan);
    assert_eq!(standing.refused, Some(refused.revision()));
    let Event::BarRefused(revision, reason, _) = cursor.event(&standing) else {
        return Err("not refused".into());
    };
    assert_eq!(revision, refused.revision());
    assert!(reason.contains("MIDI range"), "{reason}");
    // A silent pass is told once, so it must outlive the refusal it came with.
    cursor.failed.insert("Too many notes".into());
    let mut silent = standing.clone();
    silent.silent = Some("Too many notes".into());
    let Event::BarRefused(_, _, Some(news)) = cursor.event(&silent) else {
        return Err("not refused with news".into());
    };
    assert!(news.contains("Too many notes"), "{news}");
    cursor.told();

    draft.ornament = Some(ornament(3, -12.)?);
    let playable = replaced(&mut song, draft)?;
    source.update(&refused, &playable)?;
    cursor.render(&source, &mut plan, &mut block)?;
    assert_eq!(plan.snapshot_revision(), playable.revision());
    let standing = cursor.standing(&plan);
    assert_eq!(standing.refused, None);
    let event = cursor.event(&standing);
    assert!(matches!(event, Event::Bar(revision, _) if revision == playable.revision()));
    Ok(())
}

#[test]
fn a_pattern_with_expression_is_not_recorded_over() -> Result<(), Error> {
    let plain = || note(0, 960, 60, 1.);
    let mut automatic = plain()?;
    automatic.duration = None;
    let mut legato = plain()?;
    legato.legato = true;
    for (draft, allowed) in [
        (plain()?, true),
        (automatic, false),
        (legato.clone(), false),
    ] {
        let snapshot = song(vec![draft])?.core.snapshot();
        let id = snapshot.document().data().patterns[0].id;
        assert!(Bar::read(&snapshot, id).is_ok());
        assert_eq!(Bar::recordable(&snapshot, id).is_ok(), allowed);
    }
    // A pattern that is being recorded over keeps its plain notes.
    let mut song = song(vec![plain()?])?;
    let before = song.core.snapshot();
    let (source, _, _) = running(&before)?;
    let after = replaced(&mut song, legato)?;
    source.taking.store(true, Ordering::Release);
    assert!(source.update(&before, &after).is_err());
    source.recorded();
    assert!(source.update(&before, &after).is_ok());
    Ok(())
}

/// A take that is listened to leaves with the first note that is not plain, also after
/// an instrument edit that the loop has played by itself. Apply still replaces it.
#[test]
fn a_take_leaves_the_loop_when_it_is_applied_or_the_notes_become_expressive() -> Result<(), Error> {
    for applied in [false, true] {
        let plain = || note(0, 960, 60, 1.);
        let mut song = song(vec![plain()?])?;
        let before = song.core.snapshot();
        let (source, mut cursor, mut plan) = running(&before)?;
        let velocity = NoteVelocity::new(UnitValue::MAX);
        let taken = OverlayNote {
            start: ClipTick::new(1920),
            duration: TickSpan::new(480),
            pitch: MidiNote::new(72)?,
            velocity,
        };
        source.layer(Some(Arc::new(vec![taken])))?;
        let mut block = [0.; 512];
        cursor.render(&source, &mut plan, &mut block)?;
        assert!(cursor.layer.is_some());

        // A new name reaches the loop with the next change of the notes.
        song.apply(Op::Instrument(InstrumentEdit::SetProperty {
            instrument: before.document().data().instruments[0].id,
            property: InstrumentProperty::Name("Renamed".into()),
        }))?;
        let renamed = song.core.snapshot();

        let after = if applied {
            let pattern = renamed.document().data().patterns[0].id;
            song.apply(Op::AddNote {
                pattern: PatternTarget::Existing(pattern),
                draft: note(1920, 480, 72, 1.)?,
            })?;
            song.core.snapshot()
        } else {
            let mut draft = plain()?;
            draft.legato = true;
            replaced(&mut song, draft)?
        };
        source.settle(applied);
        source.update(&renamed, &after)?;
        source.settle(false);
        let next = source.next.lock().map_err(|_| "poisoned")?.clone();
        assert!(next.layer.is_none(), "it goes with the same change");
        assert_eq!(next.applied, applied);
        cursor.render(&source, &mut plan, &mut block)?;
        assert!(cursor.layer.is_none());
        assert!(cursor.refused.is_none());
        assert_eq!(plan.snapshot_revision(), after.revision());
    }
    Ok(())
}

#[test]
fn a_pass_that_failed_and_ended_within_one_block_is_told() -> Result<(), Error> {
    let snapshot = song(vec![note(0, 960, 60, 1.)?])?.core.snapshot();
    let (_, mut cursor, plan) = running(&snapshot)?;
    let failed = [PatternPlaybackDiagnostic::PassPreparationFailed {
        pass: perty_render::owned_patch::jobs::LoopPassIndex::new(3),
        message: "too many notes".into(),
    }];
    cursor.passes(&failed);
    assert!(cursor.has_news());
    let mut standing = cursor.standing(&plan);
    // While the notes are still silent, the state of the loop tells it.
    standing.silent = Some("too many notes".into());
    assert!(matches!(cursor.event(&standing), Event::Bar(_, None)));
    // It was not delivered, and the next pass sounds. The failure is told all the same.
    standing.silent = None;
    let Event::Bar(_, Some(text)) = cursor.event(&standing) else {
        return Err("nothing told".into());
    };
    assert_eq!(text, "The notes were silent in one pass · too many notes");
    cursor.told();
    assert!(!cursor.has_news());
    Ok(())
}

/// The first probability brings the seed with it, and both reach the loop as it plays.
#[test]
fn loop_probability_plays_always_never_or_by_a_repeatable_chance() -> Result<(), Error> {
    let chance = |level: f32| -> Result<NoteDraft, Error> {
        expressive(note(0, 480, 60, 1.)?, |e| {
            e.probability = Some(UnitValue::try_from(level)?);
            Ok(())
        })
    };
    // Whether the note sounds in each of twelve passes.
    let heard = |level: f32| -> Result<Vec<bool>, Error> {
        let mut seedless = song(vec![note(0, 480, 60, 1.)?])?
            .core
            .snapshot()
            .document()
            .candidate();
        seedless.seed = None;
        let mut song = Song::of(seedless)?;
        let before = song.core.snapshot();
        let pattern = before.document().data().patterns[0].clone();
        assert!(before.document().data().seed.is_none());
        let (source, mut cursor, mut plan) = running(&before)?;
        cursor.render(&source, &mut plan, &mut [0.; 512])?;
        let seed = crate::app::seed::missing(&before).ok_or("no seed to set")?;
        song.apply_all(AtomicEdit::new(vec![
            seed,
            Op::Musical(MusicalEdit::ReplaceNote {
                pattern: PatternTarget::Existing(pattern.id),
                note: pattern.notes[0].id,
                draft: chance(level)?,
            }),
        ]))?;
        let after = song.core.snapshot();
        assert!(crate::app::seed::missing(&after).is_none());
        source.update(&before, &after)?;
        let mut rest = vec![0.; FRAMES * 2 - 512];
        cursor.render(&source, &mut plan, &mut rest)?;
        assert!(cursor.refused.is_none());
        assert_eq!(plan.snapshot_revision(), after.revision());
        (0..12)
            .map(|_| {
                let mut pass = vec![0.; FRAMES * 2];
                cursor.render(&source, &mut plan, &mut pass)?;
                Ok(power(&pass) > 0.1)
            })
            .collect()
    };
    assert_eq!(heard(0.)?, [false; 12]);
    assert_eq!(heard(1.)?, [true; 12]);
    let some = heard(0.5)?;
    assert!(some.contains(&true) && some.contains(&false), "{some:?}");
    assert_eq!(heard(0.5)?, some);
    Ok(())
}

/// Apply takes over a note that sounds, also when the instrument was edited before it and
/// another change comes before the worker has seen it.
#[test]
fn applying_a_take_goes_on_with_the_note_that_sounds() -> Result<(), Error> {
    let mut song = song(vec![note(2880, 480, 60, 1.)?])?;
    let before = song.core.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let (source, mut cursor, mut plan) = running(&before)?;
    source.layer(Some(Arc::new(vec![OverlayNote {
        start: ClipTick::new(0),
        duration: TickSpan::new(1920),
        pitch: MidiNote::new(72)?,
        velocity: NoteVelocity::new(UnitValue::MAX),
    }])))?;
    cursor.render(&source, &mut plan, &mut [0.; 8192])?;
    assert_eq!(plan.active_sequenced_notes(), 1);

    song.apply(Op::Instrument(InstrumentEdit::SetProperty {
        instrument: before.document().data().instruments[0].id,
        property: InstrumentProperty::Name("Renamed".into()),
    }))?;
    let renamed = song.core.snapshot();
    let mut add = |draft: NoteDraft| -> Result<ProjectSnapshot, Error> {
        song.apply(Op::AddNote {
            pattern: PatternTarget::Existing(pattern),
            draft,
        })?;
        Ok(song.core.snapshot())
    };
    let applied = add(note(0, 1920, 72, 1.)?)?;
    let after = add(note(2400, 240, 64, 1.)?)?;
    source.settle(true);
    source.update(&renamed, &applied)?;
    source.settle(false);
    source.update(&applied, &after)?;
    let mut pcm = vec![0.; 48_000];
    cursor.render(&source, &mut plan, &mut pcm)?;
    assert!(cursor.layer.is_none() && !cursor.adopting);
    assert_eq!(plan.snapshot_revision(), after.revision());
    assert_eq!(plan.active_sequenced_notes(), 1);
    assert!(power(&pcm[40_000..]) > 0.1, "the note was cut");
    Ok(())
}

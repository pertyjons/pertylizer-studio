//! Note Grids are heard in the loop, and change while it plays.
use super::expression::{FRAMES, arranged, distance, looped, note, power, replaced, running, song};
use super::*;
use perty_project::{
    authoring::operations::{GridEdit, PatternProperties},
    identity::{GraphId, NodeId},
    note_grid::{
        ChordSelection, ChromaticInterval, NoteGridConfig, NoteGridOutput, StrumDirection,
    },
};

fn chord(interval: i8) -> Result<NoteGridConfig, Error> {
    Ok(NoteGridConfig::Chord {
        intervals: vec![ChromaticInterval::new(0), ChromaticInterval::new(interval)],
        selection: ChordSelection::All,
        strum: TickSpan::new(0),
        direction: StrumDirection::Up,
        mode: perty_project::note_grid::ChordMode::Chromatic,
        root: perty_project::note_grid::PitchClass::try_from(0)?,
        mask: perty_project::note_grid::ScaleMask::try_from(0b1010_1011_0101)?,
        inversion: perty_project::note_grid::ChordInversion::ZERO,
        out_of_range: perty_project::note_grid::NoteRangePolicy::Clamp,
    })
}

/// Adds a Note Grid with one Chord that nothing uses.
fn add_chord(song: &mut Song, interval: i8) -> Result<(GraphId, NodeId), Error> {
    song.apply(Op::Grid(GridEdit::CreateNote))?;
    let last = |song: &Song| -> Result<_, Error> {
        let snapshot = song.core.snapshot();
        let grids = &snapshot.document().data().note_graphs;
        Ok(grids.last().ok_or("grid")?.clone())
    };
    let graph = last(song)?.id;
    song.apply(Op::Grid(GridEdit::AddNote {
        graph,
        config: chord(interval)?,
        position: None,
    }))?;
    let node = last(song)?.nodes.first().ok_or("chord")?.id;
    song.apply(Op::Grid(GridEdit::Output {
        graph,
        output: NoteGridOutput::Node(node),
    }))?;
    Ok((graph, node))
}

fn bind(song: &mut Song, graph: Option<GraphId>) -> Result<(), Error> {
    let snapshot = song.core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    let op = Op::Musical(MusicalEdit::SetPatternProperties {
        pattern: PatternTarget::Existing(pattern.id),
        properties: PatternProperties {
            name: pattern.name.clone(),
            description: pattern.description.clone(),
            length: pattern.length,
            note_graph: graph,
        },
    });
    song.apply(op)
}

#[test]
fn a_grid_of_the_pattern_or_of_a_note_sounds_like_the_notes_it_makes() -> Result<(), Error> {
    let written = song(vec![note(0, 960, 60, 0.5)?, note(0, 960, 67, 0.5)?])?;
    let written = looped(&written.core.snapshot())?;
    for own in [false, true] {
        let mut song = song(vec![note(0, 960, 60, 0.5)?])?;
        let plain = looped(&song.core.snapshot())?;
        let (graph, _) = add_chord(&mut song, 7)?;
        assert!(looped(&song.core.snapshot())? == plain, "nothing uses it");
        if own {
            bind(&mut song, None)?;
            let mut draft = note(0, 960, 60, 0.5)?;
            draft.note_graph = Some(graph);
            let _bound = replaced(&mut song, draft)?;
        } else {
            bind(&mut song, Some(graph))?;
        }
        let snapshot = song.core.snapshot();
        let heard = looped(&snapshot)?;
        assert!(power(&heard) > 0.1);
        assert!(distance(&heard, &written) < 0.01, "own grid: {own}");
        assert!(
            distance(&heard, &arranged(&snapshot)?) < 0.01,
            "own grid: {own}"
        );
        assert!(distance(&heard, &plain) > 0.05, "own grid: {own}");
        // A take is recorded over plain notes only.
        let id = snapshot.document().data().patterns[0].id;
        assert!(Bar::recordable(&snapshot, id).is_err());
    }
    Ok(())
}

fn bind_note(song: &mut Song, graph: Option<GraphId>) -> Result<(), Error> {
    let mut draft = note(0, 960, 60, 0.5)?;
    draft.note_graph = graph;
    let _bound = replaced(song, draft)?;
    Ok(())
}

/// Which of the keys 60, 65 and 67 sound in the first quarter of a second. A note may start
/// at another phase in each pass, so the samples themselves cannot be compared.
fn sounding(pass: &[f32]) -> [bool; 3] {
    let level = |key: f64| {
        let step = std::f64::consts::TAU * 440. * ((key - 69.) / 12.).exp2() / 48_000.;
        let (mut re, mut im) = (0., 0.);
        for (at, frame) in pass.chunks(2).take(12_000).enumerate() {
            let (sin, cos) = (step * at as f64).sin_cos();
            re += f64::from(frame[0]) * cos;
            im += f64::from(frame[0]) * sin;
        }
        re.hypot(im)
    };
    let root = level(60.);
    [root > 1., level(65.) > root * 0.3, level(67.) > root * 0.3]
}

/// Every edit is heard from the next pass, and the loop never starts over.
#[test]
fn a_grid_changes_while_the_loop_plays() -> Result<(), Error> {
    let mut song = song(vec![note(0, 960, 60, 0.5)?])?;
    let (graph, node) = add_chord(&mut song, 7)?;
    let mut before = song.core.snapshot();
    let (source, mut cursor, mut plan) = running(&before)?;
    let mut pass = vec![0.; FRAMES * 2];
    cursor.block(&source, &mut plan, &mut pass)?;
    let mut frames = plan.clock().rendered_frames().as_u64();
    type Step = fn(&mut Song, GraphId, NodeId) -> Result<(), Error>;
    let steps: [(&str, [bool; 3], Step); 7] = [
        ("bound", [true, false, true], |song, graph, _| {
            bind(song, Some(graph))
        }),
        ("other interval", [true, true, false], |song, _, node| {
            let revision = song.core.snapshot().revision().expected();
            song.write_module_field(revision, node, "/intervals", "[0,5]")?;
            Ok(())
        }),
        ("source", [true, false, false], |song, graph, _| {
            let output = NoteGridOutput::Source;
            song.apply(Op::Grid(GridEdit::Output { graph, output }))
        }),
        ("unbound", [true, false, false], |song, _, _| {
            bind(song, None)
        }),
        ("not in use", [true, false, false], |song, graph, node| {
            let output = NoteGridOutput::Node(node);
            song.apply(Op::Grid(GridEdit::Output { graph, output }))
        }),
        ("bound note", [true, true, false], |song, graph, _| {
            bind_note(song, Some(graph))
        }),
        ("unbound note", [true, false, false], |song, _, _| {
            bind_note(song, None)
        }),
    ];
    for (name, expected, step) in steps {
        step(&mut song, graph, node)?;
        let after = song.core.snapshot();
        source.update(&before, &after)?;
        // The change may come in the middle of this pass, and is whole in the next.
        cursor.block(&source, &mut plan, &mut pass)?;
        cursor.block(&source, &mut plan, &mut pass)?;
        assert!(cursor.refused.is_none(), "{name}");
        assert_eq!(plan.snapshot_revision(), after.revision(), "{name}");
        frames += 2 * u64::try_from(FRAMES)?;
        assert_eq!(plan.clock().rendered_frames().as_u64(), frames, "{name}");
        assert_eq!(sounding(&pass), expected, "{name}");
        assert_eq!(sounding(&looped(&after)?), expected, "{name}");
        before = after;
    }
    Ok(())
}

#[test]
fn a_grid_of_another_pattern_does_not_stop_the_loop() -> Result<(), Error> {
    let mut song = song(vec![note(0, 960, 60, 0.5)?])?;
    let (graph, _) = add_chord(&mut song, 7)?;
    song.apply(Op::CreatePattern(phrase::empty()?))?;
    let other = song.core.snapshot().document().data().patterns[1].id;
    song.apply(Op::AddNote {
        pattern: PatternTarget::Existing(other),
        draft: note(0, 960, 60, 0.5)?,
    })?;
    let before = song.core.snapshot();
    let (source, mut cursor, mut plan) = running(&before)?;
    let mut block = [0.; 512];
    cursor.block(&source, &mut plan, &mut block)?;
    let pattern = &before.document().data().patterns[1];
    song.apply(Op::Musical(MusicalEdit::SetPatternProperties {
        pattern: PatternTarget::Existing(pattern.id),
        properties: PatternProperties {
            name: pattern.name.clone(),
            description: pattern.description.clone(),
            length: pattern.length,
            note_graph: Some(graph),
        },
    }))?;
    let mut draft = note(0, 960, 60, 0.5)?;
    draft.note_graph = Some(graph);
    song.apply(Op::Musical(MusicalEdit::ReplaceNote {
        pattern: PatternTarget::Existing(pattern.id),
        note: pattern.notes.last().ok_or("note")?.id,
        draft,
    }))?;
    let after = song.core.snapshot();
    source.update(&before, &after)?;
    cursor.block(&source, &mut plan, &mut block)?;
    assert!(cursor.refused.is_none());
    assert_eq!(plan.snapshot_revision(), after.revision());
    assert_eq!(plan.clock().rendered_frames().as_u64(), 512);
    Ok(())
}

/// A warning of the compiler and notes that a Script removes are told apart.
#[test]
fn a_script_is_reported_with_its_place_and_reason() -> Result<(), Error> {
    for (text, expected) in [
        (
            "arr t = [1, 2]\nout.pitch = t[99]",
            &["Script · ", "line 2, column"][..],
        ),
        ("out.vel = -1", &["Note Grid Scripts removed 1 note"][..]),
    ] {
        let mut song = song(vec![note(0, 960, 60, 0.5)?])?;
        let (graph, _) = add_chord(&mut song, 7)?;
        song.apply(Op::Grid(GridEdit::AddNote {
            graph,
            config: NoteGridConfig::Script {
                source: text.into(),
            },
            position: None,
        }))?;
        let snapshot = song.core.snapshot();
        let grids = &snapshot.document().data().note_graphs;
        let node = grids.last().and_then(|g| g.nodes.last()).ok_or("script")?;
        let output = NoteGridOutput::Node(node.id);
        song.apply(Op::Grid(GridEdit::Output { graph, output }))?;
        bind(&mut song, Some(graph))?;
        let (source, mut cursor, mut plan) = running(&song.core.snapshot())?;
        cursor.block(&source, &mut plan, &mut [0.; 512])?;
        let Event::Bar(_, told) = cursor.event(&cursor.standing(&plan)) else {
            return Err("nothing told".into());
        };
        let told = told.join(" · ");
        for part in expected {
            assert!(told.contains(part), "{told}");
        }
    }
    Ok(())
}

#[test]
fn a_module_that_cannot_play_is_named_and_the_loop_goes_on() -> Result<(), Error> {
    let mut song = song(vec![note(0, 960, 120, 1.)?])?;
    song.apply(Op::Grid(GridEdit::CreateNote))?;
    let last = |song: &Song| -> Result<_, Error> {
        let snapshot = song.core.snapshot();
        let grids = &snapshot.document().data().note_graphs;
        Ok(grids.last().ok_or("grid")?.clone())
    };
    let graph = last(&song)?.id;
    let config: NoteGridConfig = serde_json::from_value(serde_json::json!({
        "arpeggiator": {
            "mode": "custom",
            "rate": {"ticks": 240},
            "octaves": 1,
            "gate": 0.75,
            "swing": 0.0,
            "velocity": "as_played",
            "latch": false,
            "legato": false,
            "continuous_phase": false,
            "custom": [12]
        }
    }))?;
    song.apply(Op::Grid(GridEdit::AddNote {
        graph,
        config,
        position: None,
    }))?;
    let node = last(&song)?.nodes.first().ok_or("arpeggiator")?.id;
    song.apply(Op::Grid(GridEdit::Output {
        graph,
        output: NoteGridOutput::Node(node),
    }))?;
    let before = song.core.snapshot();
    let (source, mut cursor, mut plan) = running(&before)?;
    bind(&mut song, Some(graph))?;
    let refused = song.core.snapshot();
    source.update(&before, &refused)?;
    let mut block = [0.; 512];
    let mut sounded = false;
    for _ in 0..8 {
        cursor.block(&source, &mut plan, &mut block)?;
        sounded |= block.iter().any(|v| v.abs() > 0.001);
    }
    assert!(sounded);
    let Event::BarRefused(revision, reason, _) = cursor.event(&cursor.standing(&plan)) else {
        return Err("not refused".into());
    };
    let reason = reason.join(" · ");
    assert_eq!(revision, refused.revision());
    assert!(
        reason.contains("Arpeggiator") && reason.contains("MIDI range"),
        "{reason}"
    );
    // A loop that starts with it is refused for the same reason.
    let error = running(&refused).err().ok_or("started")?.to_string();
    assert!(
        error.contains("Arpeggiator") && error.contains("MIDI range"),
        "{error}"
    );
    Ok(())
}

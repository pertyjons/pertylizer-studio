//! Each Note Grid module against the same notes written out without a graph.
//! Studio's streaming renderer must produce identical samples for both.
use crate::song::{Song, saw_project};
use perty_core::units::DeviceSampleRate;
use perty_render::owned_patch::jobs::{ArrangementPlayback, PatternLoopPlayback};
use serde_json::{Value, json};

mod timeline;

/// Start tick, duration, MIDI pitch and velocity.
type Written = (u64, u64, u8, f32);
type Checked<T = ()> = Result<T, crate::document::Error>;

const SOURCE: [Written; 3] = [(0, 480, 60, 1.), (960, 480, 64, 0.5), (1920, 960, 67, 0.75)];
const BAR: u64 = 3840;
const GRAPH: u64 = 60;
const NODE: u64 = 70;

/// A chain of processors, optionally with a scalar source on one control input
/// of the last processor.
#[derive(Clone, Default)]
struct Rack {
    chain: Vec<Value>,
    control: Option<(Value, &'static str)>,
}
impl Rack {
    fn of(chain: impl IntoIterator<Item = Value>) -> Self {
        Self {
            chain: chain.into_iter().collect(),
            control: None,
        }
    }
    fn wired(mut self, source: Value, port: &'static str) -> Self {
        self.control = Some((source, port));
        self
    }
    fn graph(&self, id: u64) -> Value {
        // Every graph gets its own block of identities.
        let node = |at: usize| (NODE + (id - GRAPH) * 20 + at as u64).to_string();
        let edge = |at: usize| (NODE + (id - GRAPH) * 20 + 10 + at as u64).to_string();
        let mut nodes: Vec<_> = self
            .chain
            .iter()
            .enumerate()
            .map(|(at, config)| json!({"id":node(at),"description":"","config":config}))
            .collect();
        let mut edges: Vec<_> = (1..nodes.len())
            .map(|at| {
                json!({"id":edge(at),"from":node(at - 1),"to":node(at),
                    "signal":"notes","input":"notes"})
            })
            .collect();
        let last = nodes.len() - 1;
        if let Some((config, port)) = &self.control {
            let at = nodes.len();
            nodes.push(json!({"id":node(at),"description":"","config":config}));
            edges.push(json!({"id":edge(at),"from":node(at),"to":node(last),
                "signal":"value","input":{"control":port}}));
        }
        json!({"id":id.to_string(),"name":"Rack","description":"","color":null,
            "nodes":nodes,"edges":edges,"output":{"node":node(last)}})
    }
}

/// One bar on one track, with an optional rack for the pattern and one for its
/// first note.
fn song(notes: &[Written], pattern: Option<&Rack>, first: Option<&Rack>) -> Checked<Song> {
    let fixture = Song::fixture()?;
    let mut project = saw_project()?;
    for part in ["tracks", "placements", "patterns"] {
        project[part] = fixture[part].clone();
    }
    let graph = |rack: Option<&Rack>, at: u64| rack.map(|_| (GRAPH + at).to_string());
    project["note_graphs"] = [pattern, first]
        .into_iter()
        .zip(GRAPH..)
        .filter_map(|(rack, id)| rack.map(|rack| rack.graph(id)))
        .collect();
    let target = &mut project["patterns"][0];
    target["length"] = json!(BAR);
    target["note_graph"] = json!(graph(pattern, 0));
    target["notes"] = notes
        .iter()
        .zip(200_u64..)
        .map(|(&(start, duration, pitch, velocity), id)| {
            json!({"id":id.to_string(),"start":start,"duration":duration,"pitch":pitch,
                "velocity":velocity,"legato":false,"glide":null,"expression":null,
                "ornament":null,"note_graph":graph(first, 1).filter(|_| id == 200)})
        })
        .collect();
    target["note_order"] = (200_u64..)
        .take(notes.len())
        .map(|id| json!(id.to_string()))
        .collect();
    project["allocation"]["high_water"] = json!("400");
    // The fixture's lanes and layouts name entities that were just replaced.
    project["editor"]["layouts"] = json!([]);
    project["editor"]["note_lanes"] = json!([]);
    Song::of(serde_json::from_value(project)?)
}

fn audio(song: &Song) -> Checked<Vec<f32>> {
    // Just under the two seconds that the bar lasts at 120 beats per minute.
    audio_blocks(song, 180)
}

/// The first `blocks` blocks of 512 stereo frames.
fn audio_blocks(song: &Song, blocks: usize) -> Checked<Vec<f32>> {
    let mut playback =
        ArrangementPlayback::prepare(&song.core.snapshot(), DeviceSampleRate::DVD_QUALITY)?;
    let mut block = [0.; 1024];
    let mut audio = Vec::new();
    for _ in 0..blocks {
        let progress = playback.render(&mut block, false)?;
        assert!(
            !progress.finished,
            "the song ended before the comparison did"
        );
        audio.extend_from_slice(&block);
    }
    Ok(audio)
}

fn plays(name: &str, rack: &Rack, source: &[Written], expected: &[Written]) -> Checked {
    let actual = audio(&song(source, Some(rack), None)?).map_err(|e| format!("{name}: {e}"))?;
    let written = audio(&song(expected, None, None)?)?;
    assert_eq!(
        written.iter().any(|v| v.abs() > 1e-3),
        !expected.is_empty(),
        "{name}"
    );
    let worst = actual
        .iter()
        .zip(&written)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max);
    assert!(actual == written, "{name}: differs by up to {worst}");
    Ok(())
}

fn gate(probability: f32) -> Value {
    json!({"probability_gate":{"probability":probability,"seed":"0"}})
}
fn quantize() -> Value {
    json!({"scale_quantize":{"root":0,"mask":2741}})
}
fn chord(strum: u64) -> Value {
    json!({"chord":{"intervals":[0,4,7,0,0,0,0,0],"selection":{"prefix":3},
        "strum":strum,"direction":"up","mode":"chromatic","root":0,"mask":2741,
        "inversion":0,"out_of_range":"clamp"}})
}
fn delay(spacing: u64, repeats: u32, feedback: f32) -> Value {
    json!({"delay":{"delay":spacing,"repeats":repeats,"feedback":feedback}})
}

#[test]
fn processors_play_the_notes_they_describe() -> Checked {
    let [a, b, c] = SOURCE;
    let off_scale = [(0, 480, 61, 1.), (960, 480, 66, 0.5)];
    plays(
        "Scale Quantize",
        &Rack::of([quantize()]),
        &off_scale,
        &[(0, 480, 62, 1.), (960, 480, 67, 0.5)],
    )?;
    plays(
        "Chord",
        &Rack::of([chord(120)]),
        &[a],
        &[(0, 480, 60, 1.), (120, 480, 64, 1.), (240, 480, 67, 1.)],
    )?;
    let arpeggiator = json!({"arpeggiator":{"mode":"up","rate":"sixteenth","octaves":1,
        "gate":0.75,"swing":0.0,"velocity":"as_played","latch":false,"legato":false,
        "continuous_phase":false,"custom":[]}});
    plays(
        "Arpeggiator",
        &Rack::of([arpeggiator]),
        &[(0, 960, 60, 0.5), (0, 960, 64, 0.5), (0, 960, 67, 0.5)],
        &[
            (0, 180, 60, 0.5),
            (240, 180, 64, 0.5),
            (480, 180, 67, 0.5),
            (720, 180, 60, 0.5),
        ],
    )?;
    let script = json!({"script":{"source":"out.pitch = note_pitch + 12"}});
    plays(
        "Script",
        &Rack::of([script]),
        &SOURCE,
        &SOURCE.map(|(start, duration, pitch, velocity)| (start, duration, pitch + 12, velocity)),
    )?;
    plays(
        "Delay",
        &Rack::of([delay(480, 2, 0.5)]),
        &[a, c],
        &[
            a,
            (480, 480, 60, 0.5),
            (960, 480, 60, 0.25),
            c,
            (2400, 960, 67, 0.375),
            (2880, 960, 67, 0.1875),
        ],
    )?;
    let ratchet = json!({"ratchet":{"step_length":120,"count":4,"decay":0.5}});
    plays(
        "Ratchet",
        &Rack::of([ratchet]),
        &[a, (1920, 300, 67, 1.)],
        &[
            (0, 120, 60, 1.),
            (120, 120, 60, 0.5),
            (240, 120, 60, 0.25),
            (360, 120, 60, 0.125),
            (1920, 120, 67, 1.),
            (2040, 120, 67, 0.5),
            (2160, 60, 67, 0.25),
        ],
    )?;
    plays("Open gate", &Rack::of([gate(1.)]), &SOURCE, &[a, b, c])?;
    plays("Closed gate", &Rack::of([gate(0.)]), &SOURCE, &[])
}

#[test]
fn euclidean_plays_instead_of_the_authored_notes() -> Checked {
    let euclidean = json!({"euclidean":{"steps":16,"pulses":4,"rotation":0,
        "step_length":240,"pitch":60,"velocity":0.5}});
    plays(
        "Euclidean",
        &Rack::of([euclidean]),
        &SOURCE,
        &[
            (0, 240, 60, 0.5),
            (960, 240, 60, 0.5),
            (1920, 240, 60, 0.5),
            (2880, 240, 60, 0.5),
        ],
    )
}

#[test]
fn scalar_modules_steer_the_input_they_are_wired_to() -> Checked {
    let [a, b, c] = SOURCE;
    let steps = |steps: &[f32]| json!({"step_lfo":{"steps":steps,"step_length":960}});
    let square =
        |phase: f32| json!({"note_lfo":{"shape":"square","period":1920,"phase":phase,"depth":1.0}});
    // The stored probability would let nothing through.
    let gated = |source| Rack::of([gate(0.)]).wired(source, "threshold");
    plays("Step LFO", &gated(steps(&[1., 0.])), &SOURCE, &[a, c])?;
    plays("Note LFO", &gated(square(0.)), &SOURCE, &[a, c])?;
    plays("Shifted Note LFO", &gated(square(0.5)), &SOURCE, &[b])?;
    // The envelope follows the authored onsets, so it has closed at each echo.
    let envelope = json!({"envelope":{"attack":0,"decay":480,"peak":1.0,
        "trigger":"source_onset"}});
    plays(
        "Note Envelope",
        &Rack::of([delay(480, 1, 1.), gate(1.)]).wired(envelope, "threshold"),
        &SOURCE,
        &[a, b, c],
    )?;
    plays(
        "Script input",
        &Rack::of([json!({"script":{"source":"out.vel = in1"}})])
            .wired(steps(&[0.5, 1., 0.25]), "in1"),
        &SOURCE,
        &[(0, 480, 60, 0.5), (960, 480, 64, 1.), (1920, 960, 67, 0.25)],
    )
}

#[test]
fn processors_run_in_cable_order_and_notes_before_their_pattern() -> Checked {
    let source = [(0, 480, 61, 1.), (960, 480, 61, 0.5)];
    let triad =
        |start, velocity, pitches: [u8; 3]| pitches.map(|pitch| (start, 480, pitch, velocity));
    plays(
        "Chord, then Quantize",
        &Rack::of([chord(0), quantize()]),
        &source,
        &[triad(0, 1., [62, 65, 69]), triad(960, 0.5, [62, 65, 69])].concat(),
    )?;
    plays(
        "Quantize, then Chord",
        &Rack::of([quantize(), chord(0)]),
        &source,
        &[triad(0, 1., [62, 66, 69]), triad(960, 0.5, [62, 66, 69])].concat(),
    )?;
    // Only the first note owns the chord. The pattern's scale applies to both.
    let owned = song(
        &source,
        Some(&Rack::of([quantize()])),
        Some(&Rack::of([chord(0)])),
    )?;
    let mut expected = triad(0, 1., [62, 65, 69]).to_vec();
    expected.push((960, 480, 62, 0.5));
    assert!(audio(&owned)? == audio(&song(&expected, None, None)?)?);
    Ok(())
}

/// A clip bounds the notes that its processors create. An empty clip keeps the
/// song running, so silence after the first one is not just the song's end.
#[test]
fn echoes_stop_where_their_clip_ends() -> Checked {
    const HALF: u64 = BAR / 2;
    let echo = Rack::of([delay(480, 2, 0.5)]);
    let short = song(&[(960, 240, 60, 1.)], Some(&echo), None)?;
    let mut project = serde_json::to_value(short.core.snapshot().document().candidate())?;
    let mut rest = project["patterns"][0].clone();
    rest["id"] = json!("301");
    for part in ["notes", "note_order"] {
        rest[part] = json!([]);
    }
    rest["note_graph"] = Value::Null;
    let mut after = project["placements"][0].clone();
    after["pattern"]["id"] = json!("302");
    after["pattern"]["pattern"] = json!("301");
    after["pattern"]["start"] = json!(HALF);
    for (part, added) in [("patterns", rest), ("placements", after)] {
        project[part].as_array_mut().ok_or(part)?.push(added);
    }
    for pattern in project["patterns"].as_array_mut().ok_or("patterns")? {
        pattern["length"] = json!(HALF);
    }
    // The second echo would start exactly at the end.
    let written = [(960, 240, 60, 1.), (1440, 240, 60, 0.5)];
    let actual = audio(&Song::of(serde_json::from_value(project)?)?)?;
    assert!(actual == audio(&song(&written, None, None)?)?);
    Ok(())
}

#[test]
fn random_modules_repeat_until_their_seed_changes() -> Checked {
    let humanize = |amount: f32, seed: &str| {
        Rack::of([json!({"humanize":{"velocity":amount,"gate":amount,"seed":seed}})])
    };
    plays("Unvaried Humanize", &humanize(0., "0"), &SOURCE, &SOURCE)?;
    let chance =
        |seed: &str| Rack::of([json!({"probability_gate":{"probability":0.5,"seed":seed}})]);
    let many: Vec<_> = (0..12).map(|at| (at * 240, 120, 60, 1.)).collect();
    let render = |rack: &Rack| audio(&song(&many, Some(rack), None)?);
    let dry = audio(&song(&many, None, None)?)?;
    for [first, second] in [
        [humanize(0.5, "1"), humanize(0.5, "2")],
        [chance("1"), chance("2")],
    ] {
        let once = render(&first)?;
        assert!(once.iter().any(|v| v.abs() > 1e-3));
        assert!(once != dry);
        assert!(once == render(&first)?);
        assert!(once != render(&second)?);
    }
    Ok(())
}

/// The reason names the card and says what to change.
#[test]
fn unplayable_modules_are_refused_by_name() -> Checked {
    let ratchet = json!({"ratchet":{"step_length":10,"count":17,"decay":1.0}});
    let steps = json!({"step_lfo":{"steps":vec![1.0; 65],"step_length":240}});
    let envelope = json!({"envelope":{"attack":0,"decay":480,"peak":1.0,
        "trigger":"stream_onset"}});
    let script = json!({"script":{"source":"out.vel = 1\nout.pitch = missing"}});
    let high = json!({"arpeggiator":{"mode":"custom","rate":{"ticks":240},"octaves":1,
        "gate":0.75,"swing":0.0,"velocity":"as_played","latch":false,"legato":false,
        "continuous_phase":false,"custom":[100]}});
    let gated = |source| Rack::of([gate(0.)]).wired(source, "threshold");
    for (rack, expected) in [
        (
            Rack::of([ratchet]),
            "Ratchet · 70 in Rack: makes 17 notes from each note. The limit is 16",
        ),
        (
            gated(steps),
            "Step LFO · 71 in Rack: has 65 steps. The limit is 64",
        ),
        (
            gated(envelope),
            "Note Envelope · 71 in Rack: a stream onset trigger here listens to its own \
             result. Use source onset",
        ),
        (
            Rack::of([script]),
            "Script · 70 in Rack: line 2, column 13: ",
        ),
        (
            Rack::of([high]),
            "Arpeggiator · 70 in Rack: makes a note outside the MIDI range, 0 to 127",
        ),
    ] {
        let song = song(&SOURCE, Some(&rack), None)?;
        let snapshot = song.core.snapshot();
        let data = snapshot.document().data();
        let looped = PatternLoopPlayback::prepare_pattern(
            &snapshot,
            data.patterns[0].id,
            data.instruments[0].id,
            DeviceSampleRate::DVD_QUALITY,
        )
        .err()
        .ok_or(expected)?;
        let arranged = audio(&song).err().ok_or(expected)?;
        for error in [looped.to_string(), arranged.to_string()] {
            assert!(error.starts_with(expected), "{error}");
            assert!(!error.contains("EntityOrdinal"), "{error}");
        }
    }
    Ok(())
}

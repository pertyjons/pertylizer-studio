//! Note Grids in repeated clips and under tempo changes. The expected notes are
//! written out at their song positions, in one clip that plays once.
use super::*;

/// Song tick, beats per minute and the shape of the way to the next change.
type Tempo = (u64, f64, &'static str);

/// How the pattern is placed. `length` is the clip's own length, if it has one.
#[derive(Clone, Copy)]
struct Clip {
    period: u64,
    start: u64,
    length: Option<u64>,
    mode: &'static str,
}
impl Clip {
    const fn once(period: u64) -> Self {
        Self {
            period,
            start: 0,
            length: None,
            mode: "clip",
        }
    }
    const fn repeated(period: u64, start: u64, length: u64) -> Self {
        Self {
            period,
            start,
            length: Some(length),
            mode: "repeat",
        }
    }
    fn end(self) -> u64 {
        self.start + self.length.unwrap_or(self.period)
    }
    /// Places what one pass plays in every pass. A note must start before the
    /// pattern's and the clip's end, but it may be held past either of them.
    fn write_out(self, pass: &[Written]) -> Vec<Written> {
        let passes = if self.mode == "repeat" { u64::MAX } else { 1 };
        (0..passes)
            .map(|at| self.start + at * self.period)
            .take_while(|origin| *origin < self.end())
            .flat_map(|origin| {
                let end = (origin + self.period).min(self.end());
                pass.iter()
                    .map(move |&(at, duration, pitch, velocity)| {
                        (origin + at, duration, pitch, velocity)
                    })
                    .filter(move |note| note.0 < end)
            })
            .collect()
    }
}

fn place(song: &Song, clip: Clip, tempo: &[Tempo]) -> Checked<Song> {
    let mut project = serde_json::to_value(song.core.snapshot().document().candidate())?;
    project["patterns"][0]["length"] = json!(clip.period);
    let placed = &mut project["placements"][0]["pattern"];
    placed["start"] = json!(clip.start);
    placed["length_override"] = json!(clip.length);
    placed["loop_mode"] = json!(clip.mode);
    // An empty clip keeps the song running, so that a note which should have
    // been left out after the first clip would be heard.
    let mut rest = project["patterns"][0].clone();
    rest["id"] = json!("301");
    rest["length"] = json!(BAR);
    rest["note_graph"] = Value::Null;
    for part in ["notes", "note_order"] {
        rest[part] = json!([]);
    }
    let mut after = project["placements"][0].clone();
    let placed = &mut after["pattern"];
    placed["id"] = json!("302");
    placed["pattern"] = json!("301");
    placed["start"] = json!(clip.end());
    placed["length_override"] = Value::Null;
    placed["loop_mode"] = json!("clip");
    for (part, added) in [("patterns", rest), ("placements", after)] {
        project[part].as_array_mut().ok_or(part)?.push(added);
    }
    project["transport"]["tempo_changes"] = tempo
        .iter()
        .map(|&(at, bpm, shape)| json!({"at":at,"bpm":bpm,"shape":shape}))
        .collect();
    Song::of(serde_json::from_value(project)?)
}

/// `blocks` must reach past the clip, into the silent bar that follows it.
struct Stage<'a> {
    clip: Clip,
    tempo: &'a [Tempo],
    blocks: usize,
}
impl Stage<'_> {
    fn written(&self, notes: &[Written]) -> Checked<Vec<f32>> {
        let whole = Clip::once(self.clip.end());
        let song = place(&song(notes, None, None)?, whole, self.tempo)?;
        let audio = audio_blocks(&song, self.blocks)?;
        assert!(audio.iter().any(|v| v.abs() > 1e-3));
        Ok(audio)
    }
    fn grid(&self, rack: &Rack, source: &[Written]) -> Checked<Vec<f32>> {
        let song = place(&song(source, Some(rack), None)?, self.clip, self.tempo)?;
        audio_blocks(&song, self.blocks)
    }
    /// `expected` holds song positions.
    fn plays(&self, name: &str, rack: &Rack, source: &[Written], expected: &[Written]) -> Checked {
        let actual = self
            .grid(rack, source)
            .map_err(|e| format!("{name}: {e}"))?;
        let written = self.written(expected)?;
        let first = actual.iter().zip(&written).position(|(a, b)| a != b);
        assert!(
            actual == written,
            "{name}: differs from sample {first:?} of {}",
            written.len()
        );
        Ok(())
    }
}

fn arpeggiator(rate: Value, gate: f32, changes: &[(&str, bool)]) -> Value {
    let mut config = json!({"mode":"up","rate":rate,"octaves":1,"gate":gate,"swing":0.0,
        "velocity":"as_played","latch":false,"legato":false,"continuous_phase":false,
        "custom":[]});
    for (field, value) in changes {
        config[*field] = json!(value);
    }
    json!({"arpeggiator":config})
}
fn euclidean(steps: u32, pulses: u32, step_length: u64) -> Value {
    json!({"euclidean":{"steps":steps,"pulses":pulses,"rotation":0,
        "step_length":step_length,"pitch":60,"velocity":0.5}})
}
fn step_lfo(steps: &[f32], step_length: u64) -> Value {
    json!({"step_lfo":{"steps":steps,"step_length":step_length}})
}

/// Three eighths. The cycles of the first Euclidean, the LFOs and the continuous
/// Arpeggiator below do not fit it, so a grid that went on counting in the next
/// pass would play other notes there.
const PERIOD: u64 = 1440;
const PAIR: [Written; 2] = [(0, 480, 60, 1.), (960, 480, 64, 0.5)];

// The expected draws below use the Connection Lab seed and the note IDs from song().
const RANDOM_SOURCE: [Written; 2] = [(0, 360, 60, 0.5), (960, 240, 64, 0.5)];

type Case = (&'static str, Rack, Vec<Written>, Vec<Written>);

/// The source and what its grid makes of it. `Clip::write_out` then leaves out
/// the notes that start after the pass.
fn cases() -> Vec<Case> {
    let square = json!({"note_lfo":{"shape":"square","period":1920,"phase":0.0,"depth":1.0}});
    let envelope = json!({"envelope":{"attack":0,"decay":7680,"peak":1.0,
        "trigger":"source_onset"}});
    let gated = |source| Rack::of([gate(0.)]).wired(source, "threshold");
    let late = (960, 480, 60, 1.);
    vec![
        (
            "Euclidean",
            Rack::of([euclidean(5, 2, 240)]),
            PAIR.to_vec(),
            vec![(0, 240, 60, 0.5), (720, 240, 60, 0.5), (1200, 240, 60, 0.5)],
        ),
        (
            "Step LFO",
            gated(step_lfo(&[1., 0.], 960)),
            PAIR.to_vec(),
            vec![PAIR[0]],
        ),
        ("Note LFO", gated(square), PAIR.to_vec(), vec![PAIR[0]]),
        (
            "Humanize",
            Rack::of([json!({"humanize":{"velocity":0.5,"gate":0.5,"seed":"1"}})]),
            RANDOM_SOURCE.to_vec(),
            vec![(0, 352, 60, 0.683_915_3), (960, 154, 64, 0.488_090_04)],
        ),
        (
            "Script input",
            Rack::of([json!({"script":{"source":"out.vel = in1"}})])
                .wired(step_lfo(&[0.5, 1., 0.25], 960), "in1"),
            PAIR.to_vec(),
            vec![(0, 480, 60, 0.5), (960, 480, 64, 1.)],
        ),
        (
            "Continuous Arpeggiator",
            Rack::of([arpeggiator(
                json!("eighth"),
                0.5,
                &[("continuous_phase", true)],
            )]),
            vec![(240, 960, 60, 1.), (240, 960, 64, 1.)],
            vec![(480, 240, 64, 1.), (960, 240, 60, 1.)],
        ),
        (
            // The latch holds to the end of its pass, not into the next one.
            "Latched Arpeggiator",
            Rack::of([arpeggiator(json!("eighth"), 0.5, &[("latch", true)])]),
            vec![(480, 240, 60, 1.)],
            vec![(480, 240, 60, 1.), (960, 240, 60, 1.)],
        ),
        (
            // The third note would start exactly at the end of the pass.
            "Delay",
            Rack::of([delay(240, 2, 0.5)]),
            vec![late],
            vec![late, (1200, 480, 60, 0.5), (1440, 480, 60, 0.25)],
        ),
        (
            "Chord",
            Rack::of([chord(240)]),
            vec![late],
            vec![late, (1200, 480, 64, 1.), (1440, 480, 67, 1.)],
        ),
        (
            "Ratchet",
            Rack::of([json!({"ratchet":{"step_length":160,"count":3,"decay":0.5}})]),
            vec![late],
            vec![
                (960, 160, 60, 1.),
                (1120, 160, 60, 0.5),
                (1280, 160, 60, 0.25),
            ],
        ),
        (
            // Triggers before the first onset of a pass stay closed, although
            // the envelope of the pass before would still be open.
            "Note Envelope",
            Rack::of([euclidean(1, 1, 480), gate(1.)]).wired(envelope, "threshold"),
            vec![late],
            vec![(960, 480, 60, 0.5)],
        ),
    ]
}

#[test]
fn every_pass_starts_its_grid_over() -> Checked {
    // Two whole passes and two thirds of a third.
    let stage = Stage {
        clip: Clip::repeated(PERIOD, 480, 2 * PERIOD + 960),
        tempo: &[],
        blocks: 230,
    };
    for (name, rack, source, pass) in cases() {
        stage.plays(name, &rack, &source, &stage.clip.write_out(&pass))?;
    }
    Ok(())
}

#[test]
fn a_clip_plays_its_grid_as_long_as_it_says() -> Checked {
    let long = Clip {
        length: Some(2 * PERIOD),
        ..Clip::once(PERIOD)
    };
    let short = Clip {
        length: Some(1080),
        ..Clip::once(PERIOD)
    };
    for (kind, clip, blocks) in [
        ("longer, once", long, 155),
        ("shorter, once", short, 90),
        ("shorter, repeated", Clip::repeated(PERIOD, 0, 1080), 90),
    ] {
        let stage = Stage {
            clip,
            tempo: &[],
            blocks,
        };
        for (name, rack, source, pass) in cases() {
            let name = format!("{name}, {kind}");
            stage.plays(&name, &rack, &source, &clip.write_out(&pass))?;
        }
    }
    Ok(())
}

/// The draw for an authored note does not depend on the pass, so a gate with a
/// fixed probability drops the same notes in every pass.
#[test]
fn a_probability_gate_repeats_its_choices_in_every_pass() -> Checked {
    let source = [0, 360, 720, 1080].map(|at| (at, 240, 60, 1.));
    let rack = Rack::of([json!({"probability_gate":{"probability":0.5,"seed":"1"}})]);
    let once = Stage {
        clip: Clip::once(PERIOD),
        tempo: &[],
        blocks: 80,
    };
    let actual = once.grid(&rack, &source)?;
    // Find which notes the first pass keeps by writing out every proper subset.
    let mut kept = Vec::new();
    for chosen in 1..15_u32 {
        let notes: Vec<_> = (0..4)
            .filter(|at| chosen & (1 << at) != 0)
            .map(|at| source[at])
            .collect();
        if once.written(&notes)? == actual {
            kept.push(notes);
        }
    }
    let [kept] = kept.as_slice() else {
        return Err(format!("{} subsets match one pass", kept.len()).into());
    };
    let repeated = Stage {
        clip: Clip::repeated(PERIOD, 0, 3 * PERIOD),
        tempo: &[],
        blocks: 230,
    };
    repeated.plays("Repeated", &rack, &source, &repeated.clip.write_out(kept))
}

/// Unlike Humanize, a Script draws again for each pass of the same placement.
#[test]
fn script_draws_a_new_velocity_in_each_pass() -> Checked {
    let script = Rack::of([json!({"script":{"source":"out.vel = rand(0.25, 0.95)"}})]);
    Stage {
        clip: Clip::repeated(PERIOD, 480, 2 * PERIOD + 960),
        tempo: &[],
        blocks: 230,
    }
    .plays(
        "Script rand",
        &script,
        &RANDOM_SOURCE,
        &[
            (480, 360, 60, 0.317_694_4),
            (1440, 240, 64, 0.750_332_36),
            (1920, 360, 60, 0.320_475_28),
            (2880, 240, 64, 0.486_013_74),
            (3360, 360, 60, 0.496_067_23),
        ],
    )
}

/// Everything that counts in ticks moves with the tempo.
#[test]
fn musical_steps_follow_the_tempo() -> Checked {
    let clip = Clip::repeated(PERIOD, 480, 2 * PERIOD + 960);
    let step: &[Tempo] = &[(1000, 90., "step")];
    let ramp: &[Tempo] = &[(0, 120., "linear_period"), (2400, 60., "step")];
    for (kind, tempo, blocks) in [("step", step, 290), ("ramp", ramp, 385)] {
        let stage = Stage {
            clip,
            tempo,
            blocks,
        };
        for (name, rack, source, pass) in cases() {
            let name = format!("{name}, {kind}");
            stage.plays(&name, &rack, &source, &clip.write_out(&pass))?;
        }
    }
    Ok(())
}

/// Four pulses per second, wherever they fall in the bar. One second is 1920
/// ticks at 120 beats per minute and 960 ticks at 60.
#[test]
fn an_arpeggiator_in_hertz_keeps_its_time_when_the_tempo_changes() -> Checked {
    let four_hertz = |gate| Rack::of([arpeggiator(json!({"milli_hertz":4000}), gate, &[])]);
    let at = |(start, duration)| (start, duration, 60, 1.);
    // The second note starts before the change and ends 62.5 ms after it.
    Stage {
        clip: Clip::once(1920),
        tempo: &[(720, 60., "step")],
        blocks: 165,
    }
    .plays(
        "Step",
        &four_hertz(0.75),
        &[at((0, 1440))],
        &[(0, 360), (480, 300), (840, 180), (1080, 180), (1320, 180)].map(at),
    )?;
    // Over one beat its length grows from 0.5 to 1 second. After b beats
    // 0.5b + 0.25b² seconds have passed, so t seconds take sqrt(1 + 4t) - 1
    // beats: 397.6, 702.8 and 960 ticks for the pulses, and 215.8, 557.9 and
    // 836.0 for the ends of their gates.
    Stage {
        clip: Clip::once(1920),
        tempo: &[(0, 120., "linear_period"), (960, 60., "step")],
        blocks: 175,
    }
    .plays(
        "Ramp",
        &four_hertz(0.5),
        &[at((0, 1440))],
        &[(0, 216), (398, 160), (703, 133), (960, 120), (1200, 120)].map(at),
    )?;
    // The first pass lasts 375 ms, one and a half pulses, so pulses that went on
    // counting would come 125 ms into the second pass.
    Stage {
        clip: Clip::repeated(720, 0, 1440),
        tempo: &[(720, 60., "step")],
        blocks: 120,
    }
    .plays(
        "Slower second pass",
        &four_hertz(0.5),
        &[at((0, 720))],
        &[(0, 240), (480, 240), (720, 120), (960, 120), (1200, 120)].map(at),
    )
}

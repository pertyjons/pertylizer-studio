//! Each playable Mod Grid source and destination against the same song without
//! modulation. The change that a grid makes is measured from both renderings.
use crate::song::{Song, saw_project};
use perty_core::units::DeviceSampleRate;
use perty_render::owned_patch::jobs::ArrangementPlayback;
use serde_json::{Value, json};

pub(super) type Checked<T = ()> = Result<T, crate::document::Error>;

const TRACK: &str = "28";
const CHANNEL: &str = "25";
const MASTER: &str = "3";
const RATE: f32 = 48_000.;
/// What a full depth changes on a track or a channel.
const SPAN_DB: f32 = 24.;

/// One held note over a bar of two seconds, with `grids` added to the project.
pub(super) fn project(grids: &[Value]) -> Checked<Value> {
    let fixture = Song::fixture()?;
    let mut project = saw_project()?;
    for part in ["tracks", "placements", "patterns"] {
        project[part] = fixture[part].clone();
    }
    let pattern = &mut project["patterns"][0];
    pattern["length"] = json!(3840);
    pattern["notes"] = json!([{"id":"200","start":0,"duration":3840,"pitch":60,
        "velocity":1.0,"legato":false,"glide":null,"expression":null,
        "ornament":null,"note_graph":null}]);
    pattern["note_order"] = json!(["200"]);
    project["mod_grids"] = json!(grids);
    project["allocation"]["high_water"] = json!("900");
    // The fixture's lanes and layouts name entities that were just replaced.
    project["editor"]["layouts"] = json!([]);
    project["editor"]["note_lanes"] = json!([]);
    Ok(project)
}

/// Sources and processors in a row, each on the first input of the next, that
/// end in one target.
pub(super) fn grid(
    id: u64,
    tracks: &[&str],
    chain: &[(Value, &str, &str)],
    target: Value,
    amount: f32,
) -> Value {
    let node = |at: usize| (id + 1 + at as u64).to_string();
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for (at, (config, _, output)) in chain.iter().enumerate() {
        nodes.push(json!({"id":node(at),"description":"","config":config}));
        let input = chain.get(at + 1).map_or("in", |next| next.1);
        edges.push(json!({"id":(id + 50 + at as u64).to_string(),
            "from":{"node":node(at),"port":output},"to":{"node":node(at + 1),"port":input}}));
    }
    nodes.push(json!({"id":node(chain.len()),"description":"",
        "config":{"target":{"target":target,"amount":amount}}}));
    json!({"id":id.to_string(),"name":"Motion","description":"","color":null,
        "scope":if tracks.is_empty() { "global" } else { "track" },"assigned_tracks":tracks,
        "nodes":nodes,"edges":edges})
}

fn absolute(owner: Value, parameter: &str) -> Value {
    json!({"absolute":{"owner":owner,"parameter":{"native":parameter}}})
}
pub(super) fn relative(parameter: &str) -> Value {
    json!({"relative":{"this_track_performance_mix":parameter}})
}
pub(super) fn constant(value: f32) -> (Value, &'static str, &'static str) {
    (json!({"macro":{"name":"Amount","value":value}}), "", "out")
}

pub(super) fn render(project: Value) -> Checked<Vec<f32>> {
    let song = Song::of(serde_json::from_value(project)?)?;
    let mut playback =
        ArrangementPlayback::prepare(&song.core.snapshot(), DeviceSampleRate::DVD_QUALITY)?;
    let mut block = [0.; 1024];
    let mut audio = Vec::new();
    for _ in 0..180 {
        let _progress = playback.render(&mut block, false)?;
        audio.extend_from_slice(&block);
    }
    Ok(audio)
}

fn volume(chain: &[(Value, &str, &str)], amount: f32) -> Checked<Vec<f32>> {
    render(project(&[grid(
        300,
        &[TRACK],
        chain,
        relative("volume"),
        amount,
    )])?)
}

/// Level against `dry` in decibels, for a short stretch of one channel.
fn change(wet: &[f32], dry: &[f32], frame: usize, channel: usize) -> f32 {
    let energy = |audio: &[f32]| -> f32 {
        audio[frame * 2..(frame + 64) * 2]
            .iter()
            .skip(channel)
            .step_by(2)
            .map(|v| v * v)
            .sum()
    };
    10. * (energy(wet) / energy(dry)).log10()
}

/// Compares the level change with `expected`, given in decibels at a time in seconds.
/// Modulation moves once per quantum of 64 frames, and some sources are read one
/// quantum late, so the level must lie within what the curve just passed.
fn follows(name: &str, wet: &[f32], dry: &[f32], expected: impl Fn(f32) -> f32) {
    for frame in (3_000..88_000).step_by(1_700) {
        let recent = (0..=8).map(|step| expected((frame + 64 - step * 32) as f32 / RATE));
        let (low, high) = recent.fold((f32::MAX, f32::MIN), |(low, high), v| {
            (low.min(v), high.max(v))
        });
        for channel in 0..2 {
            let actual = change(wet, dry, frame, channel);
            assert!(
                (low - 0.02..=high + 0.02).contains(&actual),
                "{name} at frame {frame}: {actual} dB, expected {low} to {high} dB"
            );
        }
    }
}

fn hosted(definition: Value) -> Value {
    json!({"module":{"definition":definition}})
}
fn lfo(rate: f32, sync: bool) -> Value {
    hosted(
        json!({"lfo":{"waveform":"Sine","rate":rate,"depth":1.0,"phase":0.0,
        "tempo_sync":sync,"sync_division":1.0,"retrigger":false,"seed":42}}),
    )
}
fn transport(source: &str) -> (Value, &'static str, &'static str) {
    (json!({"transport":{"source":source}}), "", "out")
}
fn controller(channel: Value) -> (Value, &'static str, &'static str) {
    (json!({"midi_cc":{"cc":1,"channel":channel}}), "", "out")
}
fn tap(position: &str) -> (Value, &'static str, &'static str) {
    let source = json!({"track_source_channel":{"track":TRACK,"position":position}});
    (json!({"audio_tap":{"source":source}}), "", "out")
}

#[test]
fn macros_reach_every_mix_stage() -> Checked {
    let dry = render(project(&[])?)?;
    let track = json!({"track":TRACK});
    let channel = json!({"channel":CHANNEL});
    let master = json!({"bus":MASTER});
    let level = |gain: f32| 20. * gain.log10();
    for (name, target, amount, expected) in [
        (
            "track",
            absolute(track.clone(), "volume"),
            -0.5,
            -0.25 * SPAN_DB,
        ),
        (
            "channel",
            absolute(channel.clone(), "volume"),
            0.25,
            0.125 * SPAN_DB,
        ),
        // The master adds to its linear gain instead.
        ("master", absolute(master, "volume"), -0.5, level(0.75)),
    ] {
        let wet = render(project(&[grid(
            300,
            &[],
            &[constant(0.5)],
            target,
            amount,
        )])?)?;
        follows(name, &wet, &dry, |_| expected);
    }
    // A moved pan or mute equals the same setting made by hand.
    for (parameter, amount, setting) in [("pan", 0.5, json!(0.5)), ("mute", 1.0, json!(true))] {
        for (owner, mix) in [
            (track.clone(), "/tracks/0/instrument/mix"),
            (channel.clone(), "/instruments/0/channel/mix"),
        ] {
            let mut by_hand = project(&[])?;
            by_hand.pointer_mut(mix).ok_or("mix")?[parameter] = setting.clone();
            let by_hand = render(by_hand)?;
            let target = absolute(owner, parameter);
            let wet = render(project(&[grid(300, &[], &[constant(1.)], target, amount)])?)?;
            let worst = (wet.iter().zip(&by_hand)).fold(0_f32, |w, (a, b)| w.max((a - b).abs()));
            assert!(worst < 1e-4, "{mix} {parameter}: differs by up to {worst}");
            assert!(wet != dry, "{mix} {parameter}");
        }
    }
    Ok(())
}

#[test]
fn moving_sources_follow_their_own_clock() -> Checked {
    let dry = render(project(&[])?)?;
    let sine =
        |rate: f32| move |time: f32| 0.25 * SPAN_DB * (std::f32::consts::TAU * rate * time).sin();
    follows(
        "free LFO",
        &volume(&[(lfo(3., false), "", "out")], 0.25)?,
        &dry,
        sine(3.),
    );
    // One cycle per beat at 120 beats per minute, whatever the free rate says.
    follows(
        "synced LFO",
        &volume(&[(lfo(3., true), "", "out")], 0.25)?,
        &dry,
        sine(2.),
    );

    let down = |value: f32| -0.5 * SPAN_DB * value;
    let bar = volume(&[transport("bar_phase")], -0.5)?;
    follows("bar phase", &bar, &dry, |time| down(time / 2.));
    // Two beats of 2/4 take a second. Then a bar of 3/4 takes one and a half.
    let bar_phase = [transport("bar_phase")];
    let mut meters = project(&[grid(300, &[TRACK], &bar_phase, relative("volume"), -0.5)])?;
    meters["transport"]["default_meter"] = json!({"numerator":2,"denominator":4});
    meters["transport"]["meter_changes"] =
        json!([{"at":1920,"meter":{"numerator":3,"denominator":4}}]);
    follows("bar phase in two meters", &render(meters)?, &dry, |time| {
        down(if time < 1. { time } else { (time - 1.) / 1.5 })
    });
    let tempo = volume(&[transport("tempo")], -0.5)?;
    // 120 on a scale from 20 to 300 beats per minute.
    follows("tempo", &tempo, &dry, |_| down(100. / 280.));
    let beats = volume(&[transport("position_beats")], -0.1)?;
    follows("position", &beats, &dry, |time| -0.1 * SPAN_DB * time * 2.);
    let beat = volume(&[transport("beat_phase")], -0.5)?;
    follows("beat phase", &beat, &dry, |time| down((time * 2.).fract()));

    // Nothing plays a controller in the arrangement, so it rests at zero.
    let idle = volume(&[controller(json!({"omni":{}}))], -0.5)?;
    follows("MIDI CC", &idle, &dry, |_| 0.);
    Ok(())
}

#[test]
fn hosted_modules_shape_the_sound() -> Checked {
    let dry = render(project(&[])?)?;
    let kinetic = hosted(
        json!({"kinetic_modulator":{"duration":0.5,"curve":"CubicOut",
        "overshoot":0.0,"loop_mode":"OneShot","bipolar":false,"retrigger":true}}),
    );
    let rise = volume(&[constant(1.), (kinetic, "trigger", "out")], -0.5)?;
    follows("Kinetic", &rise, &dry, |time| {
        -0.5 * SPAN_DB * (1. - (1. - (time / 0.5).min(1.)).powi(3))
    });

    // The single pulse is the last of four steps, each a sixteenth of 6000 frames.
    // The module's own clock reaches the first step after one sixteenth.
    let euclidean = hosted(json!({"euclidean":{"steps":4,"pulses":1,"rotation":0,"swing":0.0}}));
    let pulsed = volume(&[(euclidean, "", "gate")], -0.5)?;
    for step in 0..14 {
        let actual = change(&pulsed, &dry, step * 6_000 + 1_500, 0);
        let expected = if step > 0 && step % 4 == 0 {
            -0.5 * SPAN_DB
        } else {
            0.
        };
        assert!(
            (actual - expected).abs() < 0.1,
            "Euclidean step {step}: {actual} dB"
        );
    }

    let gates = |seed: u32| {
        let random = json!({"random_gates":{"density":0.5,"seed":seed,"burst":0.0,"gate_len":0.5}});
        volume(&[(hosted(random), "", "gate")], -0.5)
    };
    let turing = json!({"turing_machine":{"mutation":0.5,"range":0.5,"scale":"Pentatonic",
        "length":8}});
    let turing = || volume(&[(hosted(turing.clone()), "", "pitch")], -0.5);
    for (name, first, again) in [
        ("Random Gates", gates(1)?, gates(1)?),
        ("Turing Machine", turing()?, turing()?),
    ] {
        assert!(first == again, "{name} must repeat");
        let levels: Vec<_> = (0..14)
            .map(|step| change(&first, &dry, step * 6_000 + 1_500, 0))
            .collect();
        let spread = levels.iter().fold(f32::MIN, |a, b| a.max(*b))
            - levels.iter().fold(f32::MAX, |a, b| a.min(*b));
        assert!(spread > 0.5, "{name} stays at {levels:?}");
    }
    assert!(gates(1)? != gates(2)?);
    Ok(())
}

/// Every module that Add module offers is heard at its defaults, from each output.
#[test]
fn offered_modules_move_the_sound() -> Checked {
    use perty_project::{
        authoring::presentation::mod_grid, graph::NodeDefinition, mod_grid::ModGridConfig,
    };
    let dry = render(project(&[])?)?;
    let mut names = Vec::new();
    let offered = mod_grid::creation_presets(MASTER.parse::<u64>()?.try_into()?)?;
    let euclidean = offered
        .iter()
        .find(|p| {
            matches!(
                p,
                ModGridConfig::Module { definition } if matches!(**definition, NodeDefinition::Euclidean(_))
            )
        })
        .ok_or("Euclidean")?;
    let lfo_preset = offered
        .iter()
        .find(|p| {
            matches!(
                p,
                ModGridConfig::Module { definition } if matches!(**definition, NodeDefinition::Lfo(_))
            )
        })
        .ok_or("LFO")?;
    for preset in &offered {
        if !matches!(preset, ModGridConfig::Module { .. }) {
            continue;
        }
        let config = serde_json::to_value(preset)?;
        let name = (config["module"]["definition"].as_object())
            .and_then(|definition| definition.keys().next().cloned())
            .ok_or("definition")?;
        let outputs: &[&str] = match name.as_str() {
            "chaotic_osc" => &["out", "out_y"],
            "beat_detector" => &["out", "gate"],
            "pitch_tracker" => &["pitch_cv", "gate"],
            "script" => &["out1"],
            "euclidean" => &["gate", "accent"],
            "random_gates" => &["gate", "cv"],
            "turing_machine" => &["pitch", "gate"],
            _ => &["out"],
        };
        for output in outputs {
            // Modules that wait for a trigger, signal, or audio tap receive one.
            let wet = match name.as_str() {
                "kinetic_modulator" => {
                    let start = (serde_json::to_value(euclidean)?, "", "gate");
                    volume(&[start, (config.clone(), "trigger", output)], -0.5)?
                }
                "mseg" => {
                    let start = (serde_json::to_value(euclidean)?, "", "gate");
                    volume(&[start, (config.clone(), "gate", output)], -0.5)?
                }
                "clock_divider" => {
                    let start = (serde_json::to_value(euclidean)?, "", "gate");
                    volume(&[start, (config.clone(), "clock", output)], -0.5)?
                }
                "mixer" => {
                    let src = (serde_json::to_value(lfo_preset)?, "", "out");
                    volume(&[src, (config.clone(), "in1", output)], -0.5)?
                }
                "slew_limiter" | "attenuverter" => {
                    let src = (serde_json::to_value(lfo_preset)?, "", "out");
                    volume(&[src, (config.clone(), "in", output)], -0.5)?
                }
                "sample_hold" => {
                    // Default Input mode requires both a signal (`in`) and a trigger (`trig`).
                    let g = json!({
                        "id": "300", "name": "Motion", "description": "", "color": null,
                        "scope": "track", "assigned_tracks": [TRACK],
                        "nodes": [
                            {"id": "301", "description": "", "config": {"macro": {"name": "Val", "value": 1.0}}},
                            {"id": "302", "description": "", "config": serde_json::to_value(euclidean)?},
                            {"id": "303", "description": "", "config": config.clone()},
                            {"id": "304", "description": "", "config": {"target": {"target": relative("volume"), "amount": -0.5}}}
                        ],
                        "edges": [
                            {"id": "350", "from": {"node": "301", "port": "out"}, "to": {"node": "303", "port": "in"}},
                            {"id": "351", "from": {"node": "302", "port": "gate"}, "to": {"node": "303", "port": "trig"}},
                            {"id": "352", "from": {"node": "303", "port": output}, "to": {"node": "304", "port": "in"}}
                        ]
                    });
                    render(project(&[g])?)?
                }
                "envelope_follower" | "beat_detector" => {
                    volume(&[tap("post_effects"), (config.clone(), "in", output)], -0.5)?
                }
                "pitch_tracker" => {
                    // C4 (MIDI 60) is the 0 V/oct reference of PitchTracker; test with C5 (MIDI 72)
                    // so `pitch_cv` settles at +1.0 V/oct.
                    let g = grid(
                        300,
                        &[TRACK],
                        &[tap("post_effects"), (config.clone(), "in", output)],
                        relative("volume"),
                        -0.5,
                    );
                    let mut p = project(&[g])?;
                    p["patterns"][0]["notes"][0]["pitch"] = json!(72);
                    let mut p_dry = project(&[])?;
                    p_dry["patterns"][0]["notes"][0]["pitch"] = json!(72);
                    let c5_dry = render(p_dry)?;
                    let c5_wet = render(p)?;
                    let most = (0..56)
                        .map(|step| change(&c5_wet, &c5_dry, step * 1_500 + 750, 0).abs())
                        .fold(0., f32::max);
                    assert!(most > 0.5, "{name} {output} moves {most} dB");
                    continue;
                }
                "script" => {
                    let mut script_cfg = config.clone();
                    // `creation_presets()` uses placeholder `ScriptStateId(1)` which `GridEdit::AddMod`
                    // replaces with a freshly allocated ID; assign an unused ID in the raw fixture.
                    script_cfg["module"]["definition"]["script"]["state"] = json!("700");
                    let src = (serde_json::to_value(lfo_preset)?, "", "out");
                    volume(&[src, (script_cfg, "in1", output)], -0.5)?
                }
                _ => volume(&[(config.clone(), "", output)], -0.5)?,
            };
            let most = (0..56)
                .map(|step| change(&wet, &dry, step * 1_500 + 750, 0).abs())
                .fold(0., f32::max);
            assert!(most > 0.5, "{name} {output} moves {most} dB");
        }
        names.push(name);
    }
    assert_eq!(
        names,
        [
            "lfo",
            "mseg",
            "drift_generator",
            "chaotic_osc",
            "mixer",
            "slew_limiter",
            "sample_hold",
            "clock_divider",
            "attenuverter",
            "euclidean",
            "random_gates",
            "turing_machine",
            "kinetic_modulator",
            "envelope_follower",
            "beat_detector",
            "pitch_tracker",
            "script"
        ]
    );
    Ok(())
}

#[test]
fn audio_taps_follow_the_level_they_listen_to() -> Checked {
    let dry = render(project(&[])?)?;
    let ducked = |volume: f32, position: &str| -> Checked<f32> {
        let target = absolute(json!({"bus":MASTER}), "volume");
        let mut project = project(&[grid(300, &[], &[tap(position)], target, -0.5)])?;
        project["instruments"][0]["channel"]["mix"]["volume"] = json!(volume);
        let level = change(&render(project)?, &dry, 60_000, 0);
        Ok(level - 20. * volume.log10())
    };
    // Only the tap after the fader hears the channel's volume.
    let (loud, quiet) = (ducked(1., "post_fader")?, ducked(0.25, "post_fader")?);
    assert!(loud < -1. && quiet > loud * 0.5, "{loud} dB and {quiet} dB");
    for position in ["pre_effects", "post_effects"] {
        let (loud, quiet) = (ducked(1., position)?, ducked(0.25, position)?);
        assert!(
            loud < -1. && (loud - quiet).abs() < 0.05,
            "{position}: {loud} and {quiet} dB"
        );
    }
    Ok(())
}

/// A tap has a follower of its own, which gives a known result to compare with.
#[test]
fn an_envelope_follower_hears_the_audio_behind_a_tap() -> Checked {
    let dry = render(project(&[])?)?;
    let followed = |attack: f32, release: f32, sensitivity: f32| {
        let follower = hosted(
            json!({"envelope_follower":{"attack":attack,"release":release,
            "sensitivity":sensitivity}}),
        );
        volume(&[tap("post_effects"), (follower, "in", "out")], -0.5)
    };
    // The settings of the tap's own follower give exactly what the tap gives.
    let direct = volume(&[tap("post_effects")], -0.5)?;
    assert!(direct != dry);
    assert!(followed(10., 50., 1.)? == direct);
    assert!(followed(10., 50., 0.)? == dry);

    // Each setting is heard: a lower gain moves less and a slow attack arrives late.
    let level = |wet: &[f32], frame| change(wet, &dry, frame, 0);
    let (low, high) = (followed(5., 50., 0.05)?, followed(5., 50., 0.1)?);
    let (low, high) = (level(&low, 60_000), level(&high, 60_000));
    assert!(
        low < -0.1 && (high / low - 2.).abs() < 0.1,
        "{low} and {high} dB"
    );
    let (fast, slow) = (followed(1., 50., 0.1)?, followed(100., 50., 0.1)?);
    let (fast, slow) = (level(&fast, 1_000), level(&slow, 1_000));
    assert!(fast < slow * 2., "{fast} and {slow} dB");
    Ok(())
}

/// Adds a second track with its own copy of the instrument, or with the same one.
pub(super) fn two_tracks(project: &mut Value, shared: bool) -> Checked {
    fn walk(value: &mut Value, visit: &mut impl FnMut(&str, &mut String)) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    match value {
                        Value::String(text) => visit(key, text),
                        value => walk(value, visit),
                    }
                }
            }
            Value::Array(list) => {
                for value in list {
                    match value {
                        Value::String(text) => visit("", text),
                        value => walk(value, visit),
                    }
                }
            }
            _ => {}
        }
    }
    let mut track = project["tracks"][0].clone();
    track["instrument"]["id"] = json!("600");
    track["instrument"]["metadata"]["name"] = json!("Second");
    if !shared {
        let mut copy = project["instruments"][0].clone();
        let mut own = std::collections::BTreeSet::new();
        walk(&mut copy, &mut |key, text| {
            if key == "id" {
                own.insert(text.clone());
            }
        });
        walk(&mut copy, &mut |_, text| {
            if own.contains(text) {
                *text = format!("6{text:0>2}");
            }
        });
        track["instrument"]["instrument"] = copy["id"].clone();
        project["instruments"]
            .as_array_mut()
            .ok_or("instruments")?
            .push(copy);
    }
    project["tracks"]
        .as_array_mut()
        .ok_or("tracks")?
        .push(track);
    let mut placed = project["placements"][0].clone();
    placed["pattern"]["id"] = json!("601");
    placed["pattern"]["track"] = json!("600");
    project["placements"]
        .as_array_mut()
        .ok_or("placements")?
        .push(placed);
    Ok(())
}

#[test]
fn a_track_grid_changes_only_its_own_tracks() -> Checked {
    for shared in [false, true] {
        changes_only_its_own_tracks(shared)?;
    }
    Ok(())
}

/// The other track has its own instrument or plays the same one.
fn changes_only_its_own_tracks(shared: bool) -> Checked {
    let motion = |tracks: &[&str]| grid(300, tracks, &[constant(0.5)], relative("volume"), -0.5);
    let both = |grids: &[Value], muted: Option<usize>| -> Checked<Vec<f32>> {
        let mut project = project(grids)?;
        two_tracks(&mut project, shared)?;
        if let Some(track) = muted {
            project["tracks"][track]["instrument"]["mix"]["mute"] = json!(true);
        }
        render(project)
    };
    let (first, second) = (both(&[], Some(1))?, both(&[], Some(0))?);
    let gain = 10_f32.powf(-0.25 * SPAN_DB / 20.);
    for (tracks, gains) in [
        (&["28"][..], [gain, 1.]),
        (&["600"], [1., gain]),
        (&["28", "600"], [gain, gain]),
        // Each time a track is listed the grid runs once more.
        (&["28", "28"], [gain * gain, 1.]),
    ] {
        let wet = both(&[motion(tracks)], None)?;
        let worst = (wet.iter().zip(first.iter().zip(&second))).fold(0_f32, |w, (wet, (a, b))| {
            w.max((wet - a * gains[0] - b * gains[1]).abs())
        });
        assert!(worst < 1e-4, "{tracks:?}: differs by up to {worst}");
    }
    let mut unassigned = motion(&[]);
    unassigned["scope"] = json!("track");
    assert!(both(&[unassigned], None)? == both(&[], None)?);
    Ok(())
}

/// The reason names the card and says what to change.
#[test]
fn unplayable_modules_are_left_out_by_name() -> Checked {
    let one = |source, target| grid(300, &[TRACK], &[source], target, 0.5);
    let global = |source, target| grid(300, &[], &[source], target, 0.5);
    let macro_to = |target| one(constant(1.), target);
    let pitch = json!({"relative":"this_track_pitch"});
    let mut quiet = project(&[grid(
        300,
        &["600"],
        &[constant(1.)],
        relative("volume"),
        0.5,
    )])?;
    two_tracks(&mut quiet, false)?;
    let _placed = quiet["placements"]
        .as_array_mut()
        .ok_or("placements")?
        .pop();
    let mut loud = project(&[global(
        constant(1.),
        absolute(json!({"bus":MASTER}), "volume"),
    )])?;
    loud["master"]["volume"] = json!(3.0);
    let follower = hosted(json!({"envelope_follower":{"attack":5.0,"release":50.0,
        "sensitivity":0.5}}));
    let follower = grid(
        300,
        &[TRACK],
        &[constant(1.), (follower, "in", "out")],
        relative("pan"),
        0.5,
    );
    let mut circle = grid(
        300,
        &[TRACK],
        &[
            (lfo(3., false), "", "out"),
            (lfo(2., false), "rate_cv", "out"),
        ],
        relative("volume"),
        0.5,
    );
    let mut back = circle["edges"][0].clone();
    back["id"] = json!("360");
    back["from"]["node"] = json!("302");
    back["to"]["node"] = json!("301");
    circle["edges"].as_array_mut().ok_or("edges")?.push(back);
    for (project, expected) in [
        (
            project(&[circle])?,
            "LFO · 301 in Motion: has a cable that leads back to itself",
        ),
        (
            project(&[macro_to(pitch)])?,
            "Target · 302 in Motion: cannot modulate track pitch yet",
        ),
        (
            project(&[global(constant(1.), relative("volume"))])?,
            "Target · 302 in Motion: follows the assigned track, but this grid is global",
        ),
        (
            project(&[macro_to(absolute(json!({"bus":MASTER}), "pan"))])?,
            "Target · 302 in Motion: cannot modulate pan on this destination",
        ),
        (
            quiet,
            "Target · 302 in Motion: points at something that does not play in the arrangement",
        ),
        (
            loud,
            "Target · 302 in Motion: needs a master volume of at most +6 dB",
        ),
        (
            project(&[one(controller(json!({"channel":3})), relative("volume"))])?,
            "MIDI CC · 301 in Motion: can only listen to all MIDI channels",
        ),
        (
            project(&[follower])?,
            "Follower · 302 in Motion: needs an Audio Tap connected to in",
        ),
    ] {
        let song = Song::of(serde_json::from_value(project)?)?;
        let missing = perty_render::owned_patch::jobs::inspect_arrangement(
            &song.core.snapshot(),
            DeviceSampleRate::DVD_QUALITY,
        )?
        .ok_or(expected)?;
        assert!(missing.contains(expected), "{missing}, not {expected}");
    }
    Ok(())
}

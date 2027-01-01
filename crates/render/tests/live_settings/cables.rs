//! Cables that meet, several Stereo Outputs and circles of cables.
use super::{
    driven::{Failure, RATE, open, song},
    exchange::render,
    *,
};
use perty_render::owned_patch::jobs::ArrangementPlayback;
use serde_json::{Value, json};

const AMPLIFIER: &str = "16";
const OUTPUT: &str = "17";
const OSCILLATOR: &str = "18";
const FILTER: &str = "19";
const LFO: &str = "20";

/// A cable, with the number that says when it was drawn.
type Cable = (
    u32,
    (&'static str, &'static str),
    (&'static str, &'static str),
);

/// The song with more modules, without some of its cables and with new ones.
fn patch(modules: &[(&str, Value)], without: &[&str], cables: &[Cable]) -> Result<Value, Failure> {
    let mut song = song()?;
    song["allocation"]["high_water"] = json!("200");
    let graph = &mut song["instruments"][0]["patch"]["graph"];
    let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
    for (id, definition) in modules {
        nodes.push(json!({"id": id, "description": "", "definition": definition}));
    }
    let edges = graph["edges"].as_array_mut().ok_or("edges")?;
    edges.retain(|edge| !without.iter().any(|id| edge["id"] == *id));
    for (id, from, to) in cables {
        edges.push(json!({
            "id": id.to_string(), "from": {"node": from.0, "port": from.1},
            "to": {"node": to.0, "port": to.1},
        }));
    }
    Ok(song)
}

fn script(domain: &str, source: &str, state: u32) -> Value {
    json!({"script": {
        "version": 2, "domain": domain, "source": source, "state": state.to_string(),
        "parameter_state": {"history": {"next": "0", "entries": []}, "values": []},
        "bindings": {"rows": []},
    }})
}

fn stereo(left: &str, right: &str, state: u32) -> Value {
    script(
        "audio_stereo",
        &format!("out.left = {left}\nout.right = {right}"),
        state,
    )
}

fn output(level: f32) -> Value {
    json!({"stereo_output": {
        "level": level, "pan": 0.0, "mute": false, "limiter_enabled": false, "dither": false,
    }})
}

fn mixer() -> Value {
    json!({"mixer": {
        "input_levels": [1, 0.5, 1, 1, 1, 1, 1, 1],
        "master": 1, "mute": false, "limiter_enabled": false,
    }})
}

fn play(song: &Value) -> Result<Vec<f32>, Failure> {
    let mut playback = ArrangementPlayback::prepare(&open(song)?, RATE)?;
    let pcm = render(&mut playback, 100)?;
    playback.stop()?;
    assert!(pcm.iter().all(|sample| sample.is_finite()));
    assert!(pcm.iter().any(|sample| sample.abs() > 0.01), "silent");
    Ok(pcm)
}

/// The same sound for every size of the audio block.
fn play_in_blocks(song: &Value) -> Result<Vec<f32>, Failure> {
    let whole = play(song)?;
    for frames in [37, 64, 511] {
        let mut playback = ArrangementPlayback::prepare(&open(song)?, RATE)?;
        let mut pcm = vec![0.0; whole.len()];
        for block in pcm.chunks_mut(2 * frames) {
            let _progress = playback.render(block, false)?;
        }
        playback.stop()?;
        assert!(pcm == whole, "blocks of {frames} frames");
    }
    Ok(whole)
}

#[test]
fn stereo_cables_that_meet_keep_both_channels() -> Test {
    let both = patch(
        &[("60", stereo("in_l", "in_r", 70))],
        &["23"],
        &[
            (80, (AMPLIFIER, "out"), ("60", "in")),
            (81, ("60", "out"), (OUTPUT, "in")),
        ],
    )?;
    let whole = play(&both)?;
    assert!(whole == play(&patch(&[], &[], &[])?)?);

    let halves = [
        ("60", stereo("in_l", "0", 70)),
        ("61", stereo("0", "in_r", 71)),
        ("62", stereo("in_l", "in_r", 72)),
        ("63", script("audio_mono", "out = 0", 73)),
    ];
    let split = [
        (80, (AMPLIFIER, "out"), ("60", "in")),
        (81, (AMPLIFIER, "out"), ("61", "in")),
    ];
    let meet_at = |target: &'static str| {
        [
            (82, ("60", "out"), (target, "in")),
            (83, ("61", "out"), (target, "in")),
        ]
    };
    let at_output = [&split[..], &meet_at(OUTPUT)].concat();
    assert!(whole == play(&patch(&halves, &["23"], &at_output)?)?);

    let last = (84, ("62", "out"), (OUTPUT, "in"));
    let at_script = [&split[..], &meet_at("62"), &[last]].concat();
    assert!(whole == play(&patch(&halves, &["23"], &at_script)?)?);

    // Each side has an output of its own.
    let sides = [
        (80, (AMPLIFIER, "out"), ("60", "in_l")),
        (81, ("60", "out_r"), ("62", "in_l")),
        (82, ("60", "out_l"), ("62", "in_r")),
        (83, ("62", "out"), (OUTPUT, "in")),
    ];
    let left = play(&patch(&halves, &["23"], &sides)?)?;
    for (heard, whole) in left.as_chunks::<2>().0.iter().zip(whole.as_chunks::<2>().0) {
        assert_eq!((heard[0], heard[1]), (0.0, whole[0]));
    }

    // As in the wavefolder example.
    let to_amplifier = [
        (80, (FILTER, "out"), ("60", "in_l")),
        (81, ("60", "out_l"), (AMPLIFIER, "in_l")),
        (82, ("60", "out_r"), (AMPLIFIER, "in_r")),
        (83, (AMPLIFIER, "out_l"), (OUTPUT, "in_l")),
        (84, (AMPLIFIER, "out_r"), (OUTPUT, "in_r")),
    ];
    let left = play(&patch(&halves, &["23", "25"], &to_amplifier)?)?;
    assert!(
        left.as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[1].abs() < 1e-6)
    );

    // A cable to one side replaces that side of what the cables to both bring.
    let silent = (85, ("63", "out"), ("62", "in_l"));
    let one_side = [&at_script[..], &[silent]].concat();
    let right = play(&patch(&halves, &["23"], &one_side)?)?;
    for (heard, whole) in right
        .as_chunks::<2>()
        .0
        .iter()
        .zip(whole.as_chunks::<2>().0)
    {
        assert_eq!((heard[0], heard[1]), (0.0, whole[1]));
    }
    Ok(())
}

#[test]
fn every_stereo_output_of_an_instrument_is_heard() -> Test {
    let mut one = patch(&[], &[], &[])?;
    let whole = play(&one)?;
    let second = (80, (AMPLIFIER, "out"), ("60", "in"));
    let mut two = patch(&[("60", output(0.5))], &[], &[second])?;
    let graph = &mut two["instruments"][0]["patch"]["graph"];
    graph["nodes"][2]["definition"] = output(0.5);
    assert!(whole == play(&two)?);

    // A Stereo Output plays also when the patch does not name it.
    for song in [&mut one, &mut two] {
        song["instruments"][0]["patch"]["graph"]["output"] = json!(null);
        assert!(whole == play(song)?);
    }
    Ok(())
}

#[test]
fn a_circle_of_audio_cables_plays() -> Test {
    let dry = play(&patch(&[], &[], &[])?)?;
    let back = (80, (AMPLIFIER, "out"), (FILTER, "in"));
    let mut song = patch(&[], &[], &[back])?;
    let wet = play_in_blocks(&song)?;
    assert!(wet != dry);
    // The circle is heard one quantum of 64 frames later.
    assert!(wet[..128] == dry[..128]);

    // The order of the cables in the file says nothing.
    let graph = &mut song["instruments"][0]["patch"]["graph"];
    graph["edges"].as_array_mut().ok_or("edges")?.reverse();
    assert!(wet == play(&song)?);

    song["instruments"][0]["performance"]["oversampling"] = json!("two");
    let oversampled = play_in_blocks(&song)?;
    assert!(oversampled != wet);
    Ok(())
}

#[test]
fn a_circle_of_control_mixers_plays() -> Test {
    let forward = [
        (80, (LFO, "out"), ("60", "in1")),
        (81, ("60", "out"), ("61", "in1")),
        (82, ("60", "out"), (OSCILLATOR, "fm")),
    ];
    let back = (83, ("61", "out"), ("60", "in2"));
    let mixers = [("60", mixer()), ("61", mixer())];
    let once = play(&patch(&mixers, &[], &forward)?)?;
    let circle = patch(&mixers, &[], &[&forward[..], &[back]].concat())?;
    assert!(once != play_in_blocks(&circle)?);
    Ok(())
}

#[test]
fn a_script_can_hear_itself() -> Test {
    let control = [
        (80, ("60", "out"), (OSCILLATOR, "fm")),
        (81, ("60", "out1"), ("60", "in1")),
    ];
    let counter = [("60", script("control", "out = min(1, in1 + 0.001)", 70))];
    let once = play(&patch(&counter, &[], &control[..1])?)?;
    assert!(once != play_in_blocks(&patch(&counter, &[], &control)?)?);

    let audio = [
        (80, (OSCILLATOR, "out"), ("60", "in")),
        (81, ("60", "out"), (FILTER, "in")),
        (82, ("60", "out"), ("60", "in")),
    ];
    let echo = [("60", script("audio_mono", "out = in * 0.5", 70))];
    let once = play(&patch(&echo, &["24"], &audio[..2])?)?;
    assert!(once != play_in_blocks(&patch(&echo, &["24"], &audio)?)?);

    // What a Script reads by name cannot wait, so the cable does.
    let reader = "src level = mix.out\nout = min(1, level + 0.001)";
    let mut cables = vec![
        (80, (LFO, "out"), ("61", "in1")),
        (81, ("61", "out"), (OSCILLATOR, "fm")),
    ];
    let mut heard = Vec::new();
    for back in [None, Some((82, ("60", "out"), ("61", "in2")))] {
        cables.extend(back);
        let modules = [("60", script("control", reader, 70)), ("61", mixer())];
        let mut named = patch(&modules, &[], &cables)?;
        let nodes = &mut named["instruments"][0]["patch"]["graph"]["nodes"];
        nodes[7]["definition"]["script"]["bindings"] = json!({"rows": [{
            "selector": {"module": "mix", "instance": 1, "member": "out"},
            "target": {"signal": {"node": "61", "port": "out"}},
        }]});
        heard.push(play_in_blocks(&named)?);
    }
    assert!(heard[0] != heard[1]);
    Ok(())
}

/// The route that closes the circle is heard one quantum late.
#[test]
fn a_script_can_steer_the_lfo_that_it_reads() -> Test {
    let mut song = patch(
        &[
            ("60", script("control", "out = in1", 61)),
            (
                "62",
                json!({"mod_matrix": {"next_slot": 1, "slots": [{
                    "position": 0, "enabled": true, "amount": 0.5,
                    "source": {"signal": {"node": "60", "port": "out"}},
                    "destination": {"node": LFO, "parameter": {"native": "rate"}},
                    "script": null,
                }]}}),
            ),
        ],
        &[],
        &[(63, (LFO, "out"), ("60", "in1"))],
    )?;
    let by_cable = play_in_blocks(&song)?;

    let graph = &mut song["instruments"][0]["patch"]["graph"];
    let edges = graph["edges"].as_array_mut().ok_or("edges")?;
    edges.retain(|edge| edge["id"] != "63");
    let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
    let found = nodes.iter_mut().find(|node| node["id"] == "60");
    let named = &mut found.ok_or("script")?["definition"]["script"];
    named["source"] = json!("src level = lfo-1.out\nout = level");
    named["bindings"]["rows"] = json!([{
        "selector": {"module": "lfo", "instance": 1, "member": "out"},
        "target": {"signal": {"node": LFO, "port": "out"}},
    }]);
    assert!(play_in_blocks(&song)? == by_cable);
    Ok(())
}

//! What a Script can read of its note and the song, and which outputs it has.
use super::{
    driven::{Failure, RATE, open, play, route, song},
    exchange::render,
    *,
};
use perty_render::owned_patch::jobs::ArrangementPlayback;
use serde_json::{Value, json};

fn definition(source: &str) -> Value {
    json!({
        "version": 2, "domain": "control", "source": source, "state": "51",
        "parameter_state": {"history": {"next": "0", "entries": []}, "values": []},
        "bindings": {"rows": []},
    })
}

/// A Script in the first row of the Mod Matrix moves the volume of each voice.
fn hosted(source: &str, amount: f32) -> Result<Value, Failure> {
    let mut song = song()?;
    let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
    let slot = &mut nodes[6]["definition"]["mod_matrix"]["slots"][0];
    slot["source"] = json!(null);
    slot["destination"] = json!({"node": "16", "parameter": {"native": "level"}});
    slot["amount"] = json!(amount);
    slot["script"] = json!({
        "id": "50", "description": "", "definition": definition(source),
    });
    Ok(song)
}

/// The names at every moment of two notes, A2 and E3, in a song at 120 beats per minute.
#[test]
fn a_script_reads_its_note_and_the_song() -> Test {
    let (held, silent) = (
        play(&hosted("out = 0", 1.0)?)?,
        play(&hosted("out = -1", 1.0)?)?,
    );
    assert_ne!(held, silent);
    for check in [
        "gate == 1 ? 1 : age > 0.9 ? 1 : 0",
        "age >= 0 ? (age < 2.1 ? 1 : 0) : 0",
        "gate_on == 1 ? (age == 0 ? 1 : 0) : (age > 0 ? 1 : 0)",
        "note_hz > 109.9 ? (note_hz < 164.9 ? 1 : 0) : 0",
        "abs(tempo - 120) < 0.01",
        "playing",
        "abs(beat / 4 - floor(beat / 4) - bar_phase) < 0.01",
        "beat >= 0.9 * age",
    ] {
        let heard = play(&hosted(&format!("out = ({check}) - 1"), 1.0)?)?;
        assert!(heard == held, "{check}");
    }
    // The clock, the age and the trigger move on.
    for (moving, still) in [("beat", "0"), ("age", "0"), ("pulse(1)", "0")] {
        let moved = play(&hosted(&format!("out = -min(1, {moving})"), 1.0)?)?;
        let still = play(&hosted(&format!("out = -{still}"), 1.0)?)?;
        assert!(moved != still, "{moving}");
    }
    Ok(())
}

#[test]
fn the_amount_of_a_row_scales_its_script() -> Test {
    let still = play(&hosted("out = -0.8", 0.0)?)?;
    assert!(still == play(&hosted("out = 0", 1.0)?)?, "nothing at zero");
    let half = play(&hosted("out = -0.8", 0.5)?)?;
    assert!(half == play(&hosted("out = -0.4", 1.0)?)?, "half of it");
    assert!(half != still);
    Ok(())
}

#[test]
fn each_output_of_a_script_plays_through_a_cable_and_a_row() -> Test {
    let with = |source: &str, port: &str| -> Result<Vec<f32>, Failure> {
        let mut song = song()?;
        let graph = &mut song["instruments"][0]["patch"]["graph"];
        graph["nodes"][5]["definition"] = json!({"script": definition(source)});
        route(&mut graph["nodes"], "20", "vowel", 0.5);
        graph["nodes"][6]["definition"]["mod_matrix"]["slots"][0]["source"]["signal"]["port"] =
            json!(port);
        graph["edges"].as_array_mut().ok_or("edges")?.push(json!({
            "id": "52", "from": {"node": "20", "port": port},
            "to": {"node": "18", "port": "pwm"},
        }));
        let mut playback = ArrangementPlayback::prepare(&open(&song)?, RATE)?;
        let pcm = render(&mut playback, 100)?;
        playback.stop()?;
        Ok(pcm)
    };
    let first = with("out = 0.6", "out")?;
    let silent = with("out = 0", "out")?;
    assert!(first != silent);
    for port in ["out1", "out2", "out3", "out4"] {
        assert!(first == with(&format!("{port} = 0.6"), port)?, "{port}");
    }
    assert!(
        silent == with("out1 = 0.6", "out3")?,
        "an output without a value"
    );
    Ok(())
}

/// As many rows as a Mod Matrix can have, half of them with a Script.
#[test]
fn a_full_matrix_plays() -> Test {
    let mut song = hosted("out = -0.001", 1.0)?;
    song["allocation"]["high_water"] = json!("400");
    let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
    let matrix = &mut nodes[6]["definition"]["mod_matrix"];
    let row = matrix["slots"][0].clone();
    let rows = (0..perty_project::mod_matrix::MAX_SLOTS).map(|index| {
        let mut row = row.clone();
        row["position"] = json!(index);
        if index % 2 == 0 {
            row["script"]["id"] = json!((200 + index).to_string());
            row["script"]["definition"]["state"] = json!((300 + index).to_string());
        } else {
            row["script"] = json!(null);
            row["source"] = json!({"signal": {"node": "20", "port": "out"}});
        }
        row
    });
    *matrix = json!({"slots": rows.collect::<Vec<_>>(), "next_slot": 64});
    assert!(play(&song)?.iter().any(|sample| sample.abs() > 1e-3));
    Ok(())
}

/// An audio Script that is bound to the oscillator gives what the oscillator gives.
#[test]
fn an_audio_script_reads_the_sound_of_a_module_it_is_bound_to() -> Test {
    let through = |bound: bool| -> Result<Vec<f32>, Failure> {
        let mut song = song()?;
        let graph = &mut song["instruments"][0]["patch"]["graph"];
        let mut script = definition("src tone = osc-1.out\nout = tone");
        script["domain"] = json!("audio_mono");
        script["bindings"] = json!({"rows": [{
            "selector": {"module": "osc", "instance": 1, "member": "out"},
            "target": {"audio_signal": {
                "node": "18", "port": "out", "layout": "mono", "channel": "mono",
            }},
        }]});
        let nodes = graph["nodes"].as_array_mut().ok_or("nodes")?;
        nodes.push(json!({
            "id": "50", "description": "", "definition": {"script": script},
        }));
        if bound {
            for edge in graph["edges"].as_array_mut().ok_or("edges")? {
                if edge["from"]["node"] == "18" {
                    edge["from"]["node"] = json!("50");
                }
            }
        }
        play(&song)
    };
    let (direct, scripted) = (through(false)?, through(true)?);
    assert!(direct.iter().any(|sample| sample.abs() > 1e-3));
    assert!(direct == scripted);
    Ok(())
}

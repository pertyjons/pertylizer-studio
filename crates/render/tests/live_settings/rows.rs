//! The amount of a row in a Mod Matrix, moved by every kind of source.
use super::{
    driven::{Failure, RATE, open, play, route, song},
    exchange::render,
    *,
};
use perty_project::identity::NodeId;
use perty_render::owned_patch::jobs::{
    ArrangementPlayback, Dial, LiveParameterTarget, live_parameters::ParameterValue,
};
use serde_json::{Value, json};

const MATRIX: u64 = 21;

/// An LFO opens the filter of each voice, as far as the first row lets it.
fn steered(amount: f32) -> Result<Value, Failure> {
    let mut song = song()?;
    let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
    assert_eq!(nodes[6]["id"], json!(MATRIX.to_string()));
    route(nodes, "20", "cutoff", amount);
    Ok(song)
}

fn amount_of(row: u16) -> Value {
    let key = format!("slot_{}_amount", row + 1);
    json!({"node": MATRIX.to_string(), "parameter": {"native": key}})
}

/// Another row, from an LFO to the amount of `target`.
fn add_row(song: &mut Value, row: u16, target: u16, amount: f32) {
    let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
    let matrix = &mut nodes[6]["definition"]["mod_matrix"];
    matrix["next_slot"] = json!(16);
    let slots = matrix["slots"].as_array_mut().unwrap();
    slots.retain(|slot| slot["position"] != json!(row));
    slots.push(json!({
        "position": row, "source": {"signal": {"node": "20", "port": "out"}},
        "destination": amount_of(target), "amount": amount, "enabled": true, "script": null,
    }));
}

fn differ(one: &[f32], other: &[f32]) -> f32 {
    let pairs = one.iter().zip(other);
    pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn every_kind_of_source_moves_the_amount_of_a_row() -> Test {
    let still = steered(0.3)?;
    let resting = play(&still)?;
    let apart = |song: &Value| -> Result<f32, Failure> { Ok(differ(&resting, &play(song)?)) };
    assert!(apart(&steered(0.0)?)? > 1e-3, "the row is heard");

    let mut modulated = still.clone();
    add_row(&mut modulated, 1, 0, 0.7);
    assert!(apart(&modulated)? > 1e-3, "another row");

    let mut automated = still.clone();
    automated["automation"] = json!([{
        "id": "40",
        "target": {
            "owner": {"node": MATRIX.to_string()}, "parameter": amount_of(0)["parameter"],
        },
        "points": [
            {"at": 0, "value": 0.0, "curve": "linear"},
            {"at": 3840, "value": 1.0, "curve": "linear"},
        ],
    }]);
    assert!(apart(&automated)? > 1e-3, "automation");

    let mut grid = still.clone();
    grid["mod_grids"] = json!([{
        "version": 2, "id": "41", "name": "", "description": "", "color": null,
        "scope": "global", "assigned_tracks": [],
        "nodes": [
            {"id": "42", "description": "", "config": {"transport": {"source": "beat_phase"}}},
            {"id": "43", "description": "", "config": {"target": {
                "target": {"absolute": {
                    "owner": {"node": MATRIX.to_string()},
                    "parameter": amount_of(0)["parameter"],
                }},
                "amount": 1.0, "combine": "add",
            }}},
        ],
        "edges": [{
            "id": "44",
            "from": {"node": "42", "port": "out"}, "to": {"node": "43", "port": "in"},
        }],
    }]);
    assert!(apart(&grid)? > 1e-3, "Mod Grid");

    let mut playback = ArrangementPlayback::prepare(&open(&still)?, RATE)?;
    let target = LiveParameterTarget::NodeField {
        node: NodeId::try_from(MATRIX)?,
        path: "/slots/0/amount".into(),
    };
    assert!(playback.has_live_target(&target));
    let _version = playback.set_parameter(&target, ParameterValue::new(-0.9)?, Dial::Held)?;
    let dragged = render(&mut playback, 300)?;
    playback.stop()?;
    assert!(differ(&resting, &dragged) > 1e-3, "a dial");
    Ok(())
}

/// Rows that nothing hears change nothing, and a circle of rows is no reason to stop.
#[test]
fn rows_that_steer_each_other_and_themselves_play() -> Test {
    let mut song = steered(0.3)?;
    let alone = play(&song)?;
    add_row(&mut song, 1, 2, 0.8);
    assert_eq!(alone, play(&song)?, "nobody hears the third row");
    add_row(&mut song, 2, 1, 0.8);
    assert_eq!(alone, play(&song)?, "nor the two that only hear each other");
    add_row(&mut song, 2, 0, 0.8);
    assert!(differ(&alone, &play(&song)?) > 1e-3);
    add_row(&mut song, 3, 3, 0.8);
    add_row(&mut song, 4, 2, 0.8);
    add_row(&mut song, 5, 4, 0.8);
    add_row(&mut song, 4, 5, 0.8);
    let _heard = play(&song)?;
    Ok(())
}

/// A route can read the amount of a row that does not play itself, and a row that is not
/// complete stops nothing.
#[test]
fn rows_that_do_not_play_keep_their_amount_and_stop_nothing() -> Test {
    let still = steered(0.3)?;
    let alone = play(&still)?;
    let with = |rows: &[(u16, Value, Value, f32)]| -> Result<Value, Failure> {
        let mut song = still.clone();
        for (row, source, destination, amount) in rows {
            add_row(&mut song, *row, 0, *amount);
            let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
            let slots = nodes[6]["definition"]["mod_matrix"]["slots"].as_array_mut();
            let slot = slots.unwrap().last_mut().unwrap();
            slot["source"] = source.clone();
            slot["destination"] = destination.clone();
        }
        Ok(song)
    };
    let lfo = json!({"signal": {"node": "20", "port": "out"}});
    let half = with(&[
        (1, Value::Null, amount_of(0), 0.5),
        (2, lfo.clone(), amount_of(1), 0.5),
    ])?;
    assert_eq!(alone, play(&half)?, "a row without a source");

    let read = |row| json!({"parameter": {"address": amount_of(row), "layer": "base"}});
    let amount = |value| {
        with(&[
            (1, lfo.clone(), Value::Null, value),
            (2, read(1), amount_of(0), 1.0),
        ])
    };
    assert!(differ(&alone, &play(&amount(0.6)?)?) > 1e-3, "it is read");
    assert!(
        differ(&play(&amount(0.2)?)?, &play(&amount(0.6)?)?) > 1e-3,
        "by its value"
    );
    let removed = with(&[(2, read(9), amount_of(0), 1.0)])?;
    assert_eq!(alone, play(&removed)?, "a row that was removed");
    Ok(())
}

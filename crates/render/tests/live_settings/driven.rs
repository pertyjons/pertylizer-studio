//! A setting that its kernel reads from the prepared record, moved by every kind of source.
use super::{exchange::render, fields::editable, *};
use perty_core::units::DeviceSampleRate;
use perty_project::{
    assets::CanonicalAssets,
    authoring::{operations::AtomicEdit, parameter_fields::ParameterOwner},
    document::ProjectCandidate,
    identity::NodeId,
};
use perty_render::owned_patch::jobs::{
    ArrangementPlayback, Dial, LiveParameterTarget, ReplaceAttempt, SettingsAttempt,
    live_parameters::ParameterValue,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;

pub(crate) type Failure = Box<dyn std::error::Error>;

/// Two notes through a formant filter in each voice and an equalizer after them. Nothing
/// moves either.
pub(crate) fn song() -> Result<Value, Failure> {
    let bytes = include_bytes!("../../../../fixtures/native-projects/mod-matrix.ptz.zip");
    let DecodedArchive::Native { document, .. } =
        archive::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT)?
    else {
        return Err("not a native project".into());
    };
    let mut song = serde_json::to_value(document.into_candidate())?;
    song["allocation"]["high_water"] = json!("60");
    let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
    nodes[2]["definition"]["stereo_output"]["limiter_enabled"] = json!(false);
    nodes[4]["definition"] = json!({"formant_filter": {
        "vowel": 0.2, "cutoff": 1000.0, "resonance": 0.3, "mix": 0.4,
    }});
    route(nodes, "20", "cutoff", 0.0);
    song["instruments"][0]["channel"]["inserts"]["effects"] = json!([{
        "node": {
            "id": "39", "description": "", "definition": {"eq": {
                "bands": [
                    {"enabled": false, "shape": "LowCut12", "frequency": 30.0, "gain": 0.0, "q": 0.75},
                    {"enabled": true, "shape": "LowShelf", "frequency": 100.0, "gain": 0.0, "q": 0.75},
                    {"enabled": true, "shape": "Bell", "frequency": 440.0, "gain": 6.0, "q": 2.0},
                    {"enabled": false, "shape": "Bell", "frequency": 2000.0, "gain": 0.0, "q": 0.75},
                    {"enabled": true, "shape": "HighShelf", "frequency": 6000.0, "gain": 0.0, "q": 0.75},
                    {"enabled": false, "shape": "HighCut12", "frequency": 18000.0, "gain": 0.0, "q": 0.75}
                ],
                "output_trim": 0.0
            }},
        },
        "bypassed": false,
    }]);
    song["editor"]["note_lanes"] = json!([]);
    Ok(song)
}

pub(crate) fn route(nodes: &mut Value, source: &str, field: &str, amount: f32) {
    let slot = &mut nodes[6]["definition"]["mod_matrix"]["slots"][0];
    slot["source"]["signal"]["node"] = json!(source);
    slot["destination"]["parameter"]["native"] = json!(field);
    slot["amount"] = json!(amount);
}

pub(crate) fn open(song: &Value) -> Result<ProjectSnapshot, Failure> {
    let song: ProjectCandidate = serde_json::from_value(song.clone())?;
    Ok(editable(song, CanonicalAssets::default())?.snapshot())
}

/// How many parameters of the plan an event can name.
fn addresses(song: &Value) -> Result<usize, Failure> {
    let playback = ArrangementPlayback::prepare(&open(song)?, RATE)?;
    let count = playback.plan().parameter_addresses().len();
    playback.stop()?;
    Ok(count)
}

pub(crate) fn play(song: &Value) -> Result<Vec<f32>, Failure> {
    let mut playback = ArrangementPlayback::prepare(&open(song)?, RATE)?;
    let pcm = render(&mut playback, 300)?;
    playback.stop()?;
    assert!(pcm.iter().all(|sample| sample.is_finite()));
    Ok(pcm)
}

#[test]
fn every_kind_of_source_moves_a_setting() -> Test {
    let still = song()?;
    let resting = play(&still)?;
    assert!(resting.iter().any(|sample| sample.abs() > 0.01));
    assert_eq!(resting, play(&still)?);

    let mut lfo = still.clone();
    let nodes = &mut lfo["instruments"][0]["patch"]["graph"]["nodes"];
    route(nodes, "20", "cutoff", 0.7);
    assert!(resting != play(&lfo)?, "LFO");

    let mut automated = still.clone();
    automated["automation"] = json!([{
        "id": "40",
        "target": {"owner": {"node": "39"}, "parameter": {"native": "band_3_gain"}},
        "points": [
            {"at": 0, "value": 0.0, "curve": "linear"},
            {"at": 3840, "value": 1.0, "curve": "linear"},
        ],
    }]);
    assert!(resting != play(&automated)?, "automation");
    // Only the setting that the lane moves can be named.
    assert_eq!(addresses(&automated)?, addresses(&still)? + 1);

    let mut grid = still.clone();
    grid["mod_grids"] = json!([{
        "id": "41", "name": "", "description": "", "color": null,
        "scope": "global", "assigned_tracks": [],
        "nodes": [
            {"id": "42", "description": "", "config": {"transport": {"source": "beat_phase"}}},
            {"id": "43", "description": "", "config": {"target": {
                "target": {"absolute": {
                    "owner": {"node": "39"}, "parameter": {"native": "band_3_q"},
                }},
                "amount": 1.0,
            }}},
        ],
        "edges": [{
            "id": "44",
            "from": {"node": "42", "port": "out"}, "to": {"node": "43", "port": "in"},
        }],
    }]);
    assert!(resting != play(&grid)?, "Mod Grid");
    Ok(())
}

/// Every setting of the modules in the song that a source can move can also be dragged, and
/// what modulates the setting goes on.
#[test]
fn a_dragged_dial_is_heard_before_the_project_has_it() -> Test {
    let still = song()?;
    let resting = play(&still)?;
    let mut lfo = still.clone();
    let nodes = &mut lfo["instruments"][0]["patch"]["graph"]["nodes"];
    route(nodes, "20", "cutoff", 0.7);
    let wobbling = play(&lfo)?;
    let filter = NodeId::try_from(19)?;
    for (node, path, value) in [
        (filter, "/vowel", 0.9),
        (filter, "/cutoff", 3_000.0),
        (NodeId::try_from(39)?, "/bands/2/gain", -12.0),
    ] {
        for (song, without) in [(&still, &resting), (&lfo, &wobbling)] {
            let mut playback = ArrangementPlayback::prepare(&open(song)?, RATE)?;
            let target = LiveParameterTarget::NodeField {
                node,
                path: path.into(),
            };
            assert!(playback.has_live_target(&target), "{path}");
            let version =
                playback.set_parameter(&target, ParameterValue::new(value)?, Dial::Held)?;
            assert_eq!(playback.applied_parameter(&target), Some(version));
            let dragged = render(&mut playback, 300)?;
            playback.stop()?;
            assert!(dragged != *without, "{path}");
        }
    }
    Ok(())
}

/// A plan that waits for its turn takes the latest place of the dial, not the one it was
/// prepared with.
#[test]
fn a_dial_that_moves_while_a_plan_waits_is_heard_in_that_plan() -> Test {
    let snapshot = open(&song()?)?;
    let target = LiveParameterTarget::NodeField {
        node: NodeId::try_from(39)?,
        path: "/bands/2/gain".into(),
    };
    let (first, last) = (ParameterValue::new(0.0)?, ParameterValue::new(-12.0)?);
    let play = |prepared_with| -> Result<Vec<f32>, Failure> {
        let mut playback = ArrangementPlayback::prepare(&snapshot, RATE)?;
        let _heard = render(&mut playback, 20)?;
        let held = BTreeMap::from([(target.clone(), prepared_with)]);
        let queued = playback.replace_running(&snapshot, &held)?;
        assert_eq!(queued, ReplaceAttempt::Queued);
        let _version = playback.set_parameter(&target, last, Dial::Held)?;
        let pcm = render(&mut playback, 60)?;
        playback.stop()?;
        Ok(pcm)
    };
    assert_eq!(play(first)?, play(last)?);
    Ok(())
}

/// Two notes that sound together are the sum of each alone, so each has its own filter.
#[test]
fn each_voice_moves_its_own_setting() -> Test {
    let mut both = song()?;
    let nodes = &mut both["instruments"][0]["patch"]["graph"]["nodes"];
    nodes[0]["definition"]["envelope"]["decay"] = json!(0.9);
    nodes[0]["definition"]["envelope"]["sustain"] = json!(0.2);
    route(nodes, "15", "mix", 0.6);
    both["patterns"][0]["notes"][1]["start"] = json!(480);
    let mut parts = [both.clone(), both.clone()];
    for (part, silent) in parts.iter_mut().zip([1, 0]) {
        let pattern = &mut part["patterns"][0];
        for list in ["notes", "note_order"] {
            let _gone = pattern[list].as_array_mut().ok_or(list)?.remove(silent);
        }
    }
    let (first, second) = (play(&parts[0])?, play(&parts[1])?);
    assert!(first != second);
    for ((sum, first), second) in play(&both)?.iter().zip(first).zip(second) {
        assert!(
            (sum - first - second).abs() < 1e-4,
            "{sum} {first} {second}"
        );
    }
    Ok(())
}

#[test]
fn a_script_reads_the_setting_and_its_new_value_while_it_plays() -> Test {
    let mut near = song()?;
    let graph = &mut near["instruments"][0]["patch"]["graph"];
    graph["nodes"][4]["definition"]["formant_filter"]["mix"] = json!(0.0);
    let slot = &mut graph["nodes"][6]["definition"]["mod_matrix"]["slots"][0];
    slot["source"] = json!(null);
    slot["amount"] = json!(1.0);
    slot["destination"] = json!({"node": "16", "parameter": {"native": "level"}});
    slot["script"] = json!({"id": "50", "description": "", "definition": {
        "domain": "control",
        "source": "src vowel = tone.vowel\nout = -vowel", "state": "51",
        "parameter_state": {"history": {"next": "0", "entries": []}, "values": []},
        "bindings": {"rows": [{
            "selector": {"module": "tone", "instance": 1, "member": "vowel"},
            "target": {"parameter": {
                "address": {"native": {"node": "19", "parameter": "vowel"}},
                "layer": "base", "representation": "physical",
            }},
        }]},
    }});
    let mut project = editable(serde_json::from_value(near)?, CanonicalAssets::default())?;
    let near = project.snapshot();
    let node = NodeId::try_from(19)?;
    let graph = &near.document().data().instruments[0].patch.graph;
    let filter = graph.nodes.iter().find(|n| n.id == node).ok_or("filter")?;
    let vowel = ParameterOwner::Native(&filter.definition).operation(node, "/vowel", "0.4")?;
    let _done = project.execute(near.revision().expected(), AtomicEdit::single(vowel))?;
    let far = project.snapshot();
    let mut changed = ArrangementPlayback::prepare(&near, RATE)?;
    let mut expected = ArrangementPlayback::prepare(&far, RATE)?;
    let differ = render(&mut expected, 20)? != render(&mut changed, 20)?;
    assert!(differ, "the script reads the setting");
    let update = changed.settings_base().clone().prepare(&far)?;
    assert!(matches!(
        changed.change_settings(update, &BTreeMap::new())?,
        SettingsAttempt::Taken
    ));
    let _ = (render(&mut expected, 4)?, render(&mut changed, 4)?);
    let (expected_pcm, pcm) = (render(&mut expected, 60)?, render(&mut changed, 60)?);
    assert!(pcm.iter().any(|sample| sample.abs() > 0.01));
    for (expected, found) in expected_pcm.iter().zip(&pcm) {
        assert!((expected - found).abs() < 1e-4, "{expected} {found}");
    }
    expected.stop()?;
    changed.stop()?;
    Ok(())
}

/// The time of the same notes with every setting at rest and with two of them moved, and the
/// sound of both for the ear.
#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn what_moving_a_setting_costs() -> Test {
    let still = song()?;
    let mut moved = still.clone();
    let nodes = &mut moved["instruments"][0]["patch"]["graph"]["nodes"];
    route(nodes, "20", "vowel", 0.8);
    moved["automation"] = json!([{
        "id": "40",
        "target": {"owner": {"node": "39"}, "parameter": {"native": "band_3_frequency"}},
        "points": [
            {"at": 0, "value": 0.2, "curve": "linear"},
            {"at": 3840, "value": 0.8, "curve": "linear"},
        ],
    }]);
    for (name, song) in [("still", &still), ("moved", &moved)] {
        let mut times = Vec::new();
        let mut pcm = Vec::new();
        for _ in 0..15 {
            let mut playback = ArrangementPlayback::prepare(&open(song)?, RATE)?;
            let began = std::time::Instant::now();
            pcm = render(&mut playback, 370)?;
            times.push(began.elapsed());
            playback.stop()?;
        }
        times.sort();
        println!("{name}: {:?} for {} frames", times[7], pcm.len() / 2);
        if let Ok(folder) = std::env::var("DRIVEN_PCM") {
            let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
            fs::write(PathBuf::from(folder).join(format!("{name}.f32")), bytes)?;
        }
    }
    Ok(())
}

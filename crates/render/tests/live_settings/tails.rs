//! What goes on through an edit that needs a new plan.
use super::{
    exchange::render,
    fields::{self, editable},
    *,
};
use perty_core::{
    midi::{MidiChannel, MidiNote},
    units::DeviceSampleRate,
};
use perty_project::{
    authoring::operations::{
        ApplicationCore, AtomicEdit, GraphConnection, GraphEdit, ProjectOperation,
    },
    document::ProjectCandidate,
    graph::NodeDefinition,
    identity::NodeId,
};
use perty_render::owned_patch::jobs::{
    ArrangementPlayback, MidiVelocityByte, ReplaceAttempt,
    audition::{Audition, LiveControls},
};
use serde_json::json;
use std::collections::BTreeMap;

/// One short note, with `effect` on the master.
fn song(effect: NodeDefinition) -> Result<ProjectCandidate, Box<dyn std::error::Error>> {
    let path = bundled("fixtures/native-projects")?
        .into_iter()
        .find(|path| path.to_string_lossy().contains("subtractive-voice"))
        .ok_or("song")?;
    let DecodedArchive::Native { document, .. } =
        archive::decode(&mut Cursor::new(fs::read(path)?), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let mut song = document.into_candidate();
    let pattern = &mut song.patterns[0];
    pattern.notes.truncate(1);
    pattern.note_order.truncate(1);
    song.editor.note_lanes.clear();
    // The number of a note that is gone.
    let id = NodeId::try_from(13)?;
    let mut node = song.instruments[0].patch.graph.nodes[0].clone();
    node.id = id;
    node.definition = effect;
    song.master
        .effects
        .effects
        .push(perty_project::graph::Effect {
            node,
            bypassed: false,
        });
    Ok(song)
}

fn delay() -> Result<NodeDefinition, serde_json::Error> {
    serde_json::from_value(json!({ "delay": {
        "mode": "Mono", "time_left": 0.5, "time_right": 0.5, "feedback": 0.8, "mix": 0.5,
        "high_cut": 8120.0, "tempo_sync": false, "sync_division": 1.0
    }}))
}

/// Takes the filter out of the voice.
fn without_filter(mut song: ProjectCandidate) -> ProjectCandidate {
    let edges = &mut song.instruments[0].patch.graph.edges;
    edges[3].from = edges[2].from.clone();
    edges.remove(2);
    song
}

#[test]
fn the_echoes_of_a_song_go_on_through_a_cable_edit_and_those_of_another_effect_do_not() -> Test {
    let delay = delay()?;
    let reverb: NodeDefinition = serde_json::from_value(json!({ "reverb": {
        "room_size": 0.5, "pre_delay": 0.0, "damping": 0.5, "width": 1.0, "mix": 0.3,
        "decay": 0.5, "diffusion": 0.5, "low_cut": 80.0
    }}))?;
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(3));
    let mut open = |song| -> Result<ProjectSnapshot, Box<dyn std::error::Error>> {
        Ok(registry.open(song, Default::default())?.snapshot())
    };
    let before = open(song(delay.clone())?)?;
    let same = open(without_filter(song(delay)?))?;
    let other = open(without_filter(song(reverb)?))?;

    let rate = DeviceSampleRate::DVD_QUALITY;
    let play = |edit: Option<&ProjectSnapshot>| -> Result<Vec<f32>, JobError> {
        let mut song = ArrangementPlayback::prepare(&before, rate)?;
        // The note and its release are over, and the echoes are not.
        let _ = render(&mut song, 240)?;
        if let Some(edit) = edit {
            let queued = song.replace_running(edit, &BTreeMap::new())?;
            assert_eq!(queued, ReplaceAttempt::Queued);
        }
        let heard = render(&mut song, 100)?;
        song.stop()?;
        Ok(heard)
    };
    let kept = play(None)?;
    assert!(kept.iter().any(|sample| sample.abs() > 0.05));
    for (kept, heard) in kept.iter().zip(&play(Some(&same))?) {
        assert!((kept - heard).abs() < 1e-5, "{kept} {heard}");
    }
    // The fade is over within the first block.
    assert!(
        play(Some(&other))?[512..]
            .iter()
            .all(|sample| *sample == 0.0)
    );
    Ok(())
}

/// The same as an edit of the open project.
fn bypass_filter(service: &mut ApplicationCore) -> Test {
    let before = service.snapshot();
    let graph = &before.document().data().instruments[0].patch.graph;
    let _edited = service.execute(
        before.revision().expected(),
        AtomicEdit::new(vec![
            ProjectOperation::Graph(GraphEdit::Disconnect {
                graph: graph.id,
                edge: graph.edges[3].id,
            }),
            ProjectOperation::Graph(GraphEdit::Connect(GraphConnection {
                graph: graph.id,
                from: graph.edges[2].from.clone(),
                to: graph.edges[3].to.clone(),
            })),
        ]),
    )?;
    Ok(())
}

/// The keys start again in the new program, and can be let go there.
#[test]
fn a_held_chord_goes_on_through_a_cable_edit() -> Test {
    let mut service = editable(song(delay()?)?, Default::default())?;
    let before = service.snapshot();
    let data = before.document().data();
    let instrument = data.instruments[0].id;
    bypass_filter(&mut service)?;
    let after = service.snapshot();

    let (first, second) = (MidiNote::new(57)?, MidiNote::new(64)?);
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut keys = Audition::prepare(&before, instrument, first, rate, LiveControls::On)?;
    keys.press()?;
    keys.add_key(MidiChannel::CH1, second, MidiVelocityByte::MAX)?;
    let play = |keys: &mut Audition, blocks: usize| -> Result<Vec<f32>, JobError> {
        let mut pcm = vec![0.0; blocks * 512];
        for block in pcm.chunks_mut(512) {
            keys.render(block)?;
        }
        Ok(pcm)
    };
    let mut pcm = play(&mut keys, 40)?;
    keys.change_settings(&after)?;
    assert_eq!(keys.settings_revision(), after.revision());
    pcm.extend(play(&mut keys, 20)?);
    // Without the filter the sound is brighter.
    let edge = fields::step(&pcm[39 * 512..41 * 512]);
    assert!(edge < fields::step(&pcm[50 * 512..]), "{edge}");
    assert!(pcm[59 * 512..].iter().any(|sample| sample.abs() > 0.05));

    keys.drop_key(MidiChannel::CH1, second)?;
    assert!(!keys.released());
    keys.release()?;
    let echoes = play(&mut keys, 200)?;
    assert!(keys.released());
    assert!(echoes[199 * 512..].iter().any(|sample| sample.abs() > 0.01));
    Ok(())
}

/// A Script of the held key reads on where the clock was.
#[test]
fn the_clock_of_a_held_key_goes_on_through_a_cable_edit() -> Test {
    let mut song = serde_json::to_value(song(delay()?)?)?;
    song["allocation"]["high_water"] = json!("100");
    song["master"]["effects"]["effects"][0]["node"]["definition"]["delay"]["mix"] = json!(0.0);
    let nodes = &mut song["instruments"][0]["patch"]["graph"]["nodes"];
    let nodes = nodes.as_array_mut().ok_or("nodes")?;
    let amplifier = nodes
        .iter()
        .find(|node| node["definition"].get("amplifier").is_some())
        .ok_or("amplifier")?["id"]
        .clone();
    nodes.push(
        json!({"id": "90", "description": "", "definition": {"mod_matrix": {
            "next_slot": 1, "slots": [{
                "position": 0, "enabled": true, "amount": 1.0, "source": null,
                "destination": {"node": amplifier, "parameter": {"native": "level"}},
                "script": {"id": "91", "description": "", "definition": {
                    "domain": "control", "state": "92",
                    "source": "out = beat > 1 ? 0 : -1",
                    "parameter_state": {"history": {"next": "0", "entries": []}, "values": []},
                    "bindings": {"rows": []},
                }},
            }],
        }}}),
    );
    let song: ProjectCandidate = serde_json::from_value(song)?;
    let mut service = editable(song, Default::default())?;
    let before = service.snapshot();
    let instrument = before.document().data().instruments[0].id;
    let rate = DeviceSampleRate::DVD_QUALITY;
    let key = MidiNote::new(57)?;
    let mut keys = Audition::prepare(&before, instrument, key, rate, LiveControls::On)?;
    keys.press()?;
    let mut pcm = vec![0.0; 300 * 512];
    for (index, block) in pcm.chunks_mut(512).enumerate() {
        if index == 200 {
            bypass_filter(&mut service)?;
            keys.change_settings(&service.snapshot())?;
        }
        keys.render(block)?;
    }
    let loud = |blocks: std::ops::Range<usize>| {
        let mut heard = pcm[blocks.start * 512..blocks.end * 512].iter();
        heard.any(|sample| sample.abs() > 0.05)
    };
    assert!(
        !loud(10..40) && loud(100..110),
        "the key sounds from the second beat"
    );
    assert!(loud(204..210), "and still does after the edit");
    Ok(())
}

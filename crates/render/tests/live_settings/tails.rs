//! What goes on through an edit that needs a new plan.
use super::{exchange::render, *};
use perty_core::units::DeviceSampleRate;
use perty_project::{document::ProjectCandidate, graph::NodeDefinition, identity::NodeId};
use perty_render::owned_patch::jobs::{ArrangementPlayback, ReplaceAttempt};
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
    song.master.effects.nodes.push(node);
    song.master.effect_order.push(id);
    Ok(song)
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
    let delay: NodeDefinition = serde_json::from_value(json!({ "delay": {
        "mode": "Mono", "time_left": 0.5, "time_right": 0.5, "feedback": 0.8, "mix": 0.5,
        "high_cut_position": 0.4, "tempo_sync": false, "sync_division": 1.0
    }}))?;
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

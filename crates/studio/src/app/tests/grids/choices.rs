//! The names a Mod Grid can point at, against what the renderer plays.
use super::modulated::{Checked, constant, grid};
use crate::{
    song::Song,
    views::module::grid_choices::{Choice, Row, taps, targets},
};
use perty_core::DeviceSampleRate;
use perty_project::archive::{self, ArchiveLimits, DecodedArchive};
use perty_render::owned_patch::{ModGridRefusal, jobs::inspect_arrangement};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn flat<'a>(rows: &'a [Row], path: &str, out: &mut Vec<(String, &'a Choice)>) {
    for row in rows {
        match row {
            Row::Choice(choice) => out.push((format!("{path} → {}", choice.label), choice)),
            Row::Group(group) => flat(&group.rows, &format!("{path} → {}", group.label), out),
        }
    }
}

/// One of the bundled songs, with `grids` in place of its own.
struct Demo {
    project: Value,
    assets: perty_project::assets::CanonicalAssets,
}

impl Demo {
    fn open(bytes: &[u8]) -> Checked<Self> {
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut std::io::Cursor::new(bytes), ArchiveLimits::DEFAULT)?
        else {
            return Err("a native project".into());
        };
        let mut project = serde_json::to_value(document.into_candidate())?;
        project["seed"] = json!("73");
        // Its layouts may name the grids that are replaced.
        project["editor"]["layouts"] = json!([]);
        project["allocation"]["high_water"] = json!("900100");
        Ok(Self { project, assets })
    }

    fn song(&self, grids: &[Value]) -> Checked<Song> {
        let mut project = self.project.clone();
        project["mod_grids"] = json!(grids);
        let core =
            crate::document::open_core(serde_json::from_value(project)?, self.assets.clone())?;
        Song::from_document(core)
    }

    /// The reason that the arrangement is refused with these grids, if it is.
    fn refused(&self, grids: &[Value]) -> Checked<Option<String>> {
        let snapshot = self.song(grids)?.core.snapshot();
        Ok(
            inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)
                .err()
                .map(|error| error.to_string()),
        )
    }

    /// Every choice for a grid with these tracks agrees with the compiled song.
    fn agrees(&self, name: &str, tracks: &[&str]) -> Checked<BTreeSet<String>> {
        assert_eq!(self.refused(&[])?, None, "{name} plays without a grid");
        let to = |target: Value, id| grid(id, tracks, &[constant(0.5)], target, 0.01);
        let from = |source: Value, id| {
            let tap = (json!({"audio_tap":{"source":source}}), "", "out");
            let master = json!({"absolute":{"owner":{"bus":self.project["master"]["id"]},
                "parameter":{"native":"volume"}}});
            grid(id, tracks, &[tap], master, 0.01)
        };
        let pitch = json!({"relative":"this_track_pitch"});
        let snapshot = self.song(&[to(pitch, 900_000)])?.core.snapshot();
        let own = &snapshot.document().data().mod_grids[0];
        let mut seen = BTreeSet::new();
        for (rows, tap) in [(targets(&snapshot, own)?, false), (taps(&snapshot)?, true)] {
            let build = |token: &str, id| -> Checked<Value> {
                let value = serde_json::from_str(token)?;
                Ok(if tap { from(value, id) } else { to(value, id) })
            };
            let mut all = Vec::new();
            flat(&rows, name, &mut all);
            // One song proves every choice that is said to play.
            let mut playing = Vec::new();
            let mut tried = BTreeSet::new();
            for (path, choice) in &all {
                let Some(refusal) = &choice.refusal else {
                    playing.push(build(&choice.token, 800_000 + 100 * playing.len() as u64)?);
                    continue;
                };
                let reason = refusal.to_string();
                // The rest of a large song repeats the same reasons for the same parameters.
                if !tried.insert((reason.clone(), choice.label.clone())) {
                    continue;
                }
                let error = (self.refused(&[build(&choice.token, 900_000)?])?)
                    .ok_or_else(|| format!("{path} plays, but is refused: {reason}"))?;
                let expected = match refusal {
                    ModGridRefusal::SharedInstrument { .. } => SHARED,
                    _ => reason.as_str(),
                };
                assert!(error.contains(expected), "{path}: {error}, not {reason}");
                seen.insert(expected.to_owned());
            }
            assert!(!playing.is_empty());
            for chunk in playing.chunks(12) {
                assert_eq!(self.refused(chunk)?, None, "{name}, taps {tap}");
            }
        }
        Ok(seen)
    }
}

macro_rules! song {
    ($name:literal) => {
        Demo::open(include_bytes!(concat!(
            "../../../../../../assets/examples/native-projects/",
            $name,
            ".ptz.zip"
        )))?
    };
}

const SILENT: &str = "points at something that does not play in the arrangement";
const UNHEARD: &str = "listens to something that does not play in the arrangement";
const GLOBAL: &str = "follows the assigned track, but this grid is global";
const SHARED: &str = "other tracks play the same";

#[test]
fn a_song_with_inserts_agrees_with_its_choices() -> Checked {
    let song = song!("Expression & Note-Processor Demo");
    let seen = song.agrees("Global", &[])?;
    assert!(seen.contains(GLOBAL) && !seen.contains(SILENT) && !seen.contains(UNHEARD));
    let track = song.project["tracks"][0]["instrument"]["id"].clone();
    let seen = song.agrees("One track", &[track.as_str().ok_or("track")?])?;
    assert!(!seen.contains(GLOBAL) && !seen.contains(SILENT));
    Ok(())
}

/// A track that lost its clips takes its instrument and effects with it.
#[test]
fn a_silent_track_agrees_with_its_choices() -> Checked {
    let mut song = song!("Expression & Note-Processor Demo");
    let track = song.project["tracks"][0]["instrument"]["id"].clone();
    song.project["placements"]
        .as_array_mut()
        .ok_or("placements")?
        .retain(|placement| placement["pattern"]["track"] != track);
    let seen = song.agrees("Silent track", &[track.as_str().ok_or("track")?])?;
    assert!(seen.contains(SILENT) && seen.contains(UNHEARD));
    Ok(())
}

#[test]
fn a_song_with_returns_agrees_with_its_choices() -> Checked {
    let _refused = song!("Neuro F#m 174-extended").agrees("Returns", &[])?;
    Ok(())
}

#[test]
fn tracks_with_one_instrument_agree_with_its_choices() -> Checked {
    let song = song!("Chrome & Graph Teaching Demo");
    let track = song.project["tracks"][0]["instrument"]["id"].clone();
    for tracks in [&[][..], &[track.as_str().ok_or("track")?]] {
        assert!(song.agrees("Shared", tracks)?.contains(SHARED));
    }
    Ok(())
}

#[test]
fn a_scripted_song_agrees_with_its_choices() -> Checked {
    let mut song = song!("YAMS Script Lab");
    let graph = &mut song.project["instruments"][0]["patch"]["graph"];
    for node in graph["nodes"].as_array_mut().ok_or("nodes")? {
        if let Some(script) = node["definition"].get_mut("script") {
            script["source"] = json!("param knob = 0.25 [0, 1] \"Knob\"\nout = knob");
            script["parameter_state"] = json!({"history":{"next":"1",
                "entries":[{"name":"knob","id":"0"}]},"values":[{"id":"0","value":0.375}]});
            script["bindings"] = json!({"rows":[]});
        }
    }
    // One Script drives the filter. The other is left without a cable.
    let edges = graph["edges"].as_array_mut().ok_or("edges")?;
    edges.retain(|edge| !["43", "44", "45"].iter().any(|id| edge["id"] == *id));
    for edge in edges {
        if edge["from"]["port"] == "out1" {
            edge["from"]["port"] = json!("out");
        }
    }
    let snapshot = song.song(&[grid(
        900_000,
        &[],
        &[constant(1.)],
        json!({"relative":
        "this_track_pitch"}),
        1.,
    )])?;
    let snapshot = snapshot.core.snapshot();
    let rows = targets(&snapshot, &snapshot.document().data().mod_grids[0])?;
    let mut all = Vec::new();
    flat(&rows, "", &mut all);
    let knobs: Vec<_> = (all.iter())
        .filter(|(path, _)| path.ends_with("Knob"))
        .map(|(_, choice)| choice.refusal.is_none())
        .collect();
    assert_eq!(knobs, [true, false]);
    assert!(song.agrees("Script", &[])?.contains(SILENT));
    Ok(())
}

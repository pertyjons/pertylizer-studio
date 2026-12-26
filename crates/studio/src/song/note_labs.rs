//! Detached playback exercises derived from the bundled native examples.
use super::{ArchiveLimits, DecodedArchive, Error, ProjectCandidate, Song, archive};
use perty_project::{assets::CanonicalAssets, values::ProjectSeed};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const GRAPH_DEMO: &[u8] = include_bytes!(
    "../../../../assets/examples/native-projects/Chrome & Graph Teaching Demo.ptz.zip"
);
const NOTE_DEMO: &[u8] = include_bytes!(
    "../../../../assets/examples/native-projects/Expression & Note-Processor Demo.ptz.zip"
);

impl Song {
    /// The graph demo without its Mod Grids. They move single tracks that share one
    /// instrument, which cannot play.
    pub(crate) fn note_grid_lab() -> Result<Self, Error> {
        let (mut project, assets) = example(GRAPH_DEMO, "Note Grid Lab")?;
        project.editor.layouts.retain(|layout| {
            !project
                .mod_grids
                .iter()
                .any(|grid| layout.scope.graph() == Some(grid.data().id))
        });
        project.mod_grids.clear();
        project.metadata.description = "Note Grid edition of Chrome & Graph Teaching Demo. Mod Grids omitted for playback. Project seed 73.".into();
        Self::from_document(crate::document::open_core(project, assets)?)
    }

    /// The graph demo with one instrument for each track, so that its Mod Grids play.
    pub(crate) fn mod_grid_lab() -> Result<Self, Error> {
        let (mut project, assets) = example(GRAPH_DEMO, "Mod Grid Lab")?;
        project.metadata.description = "Mod Grid edition of Chrome & Graph Teaching Demo. Each track has its own copy of the instrument. Project seed 73.".into();
        let project = separate_instruments(serde_json::to_value(project)?)?;
        Self::from_document(crate::document::open_core(
            serde_json::from_value(project)?,
            assets,
        )?)
    }

    pub(crate) fn note_fx_lab() -> Result<Self, Error> {
        let (project, assets) = example(NOTE_DEMO, "Note FX Lab")?;
        Self::from_document(crate::document::open_core(project, assets)?)
    }
}

fn example(bytes: &[u8], name: &str) -> Result<(ProjectCandidate, CanonicalAssets), Error> {
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(bytes), ArchiveLimits::DEFAULT)?
    else {
        return Err("Expected a native example".into());
    };
    let mut project = document.into_candidate();
    project.metadata.name = name.to_owned();
    project.seed = Some(ProjectSeed::new(73));
    Ok((project, assets))
}

/// Gives every track after the first its own copy of the only instrument and of its
/// card layout. The copies are named after their tracks.
fn separate_instruments(mut project: Value) -> Result<Value, Error> {
    let [original] = list(&mut project["instruments"])?.as_slice() else {
        return Err("Expected one shared instrument".into());
    };
    let original = original.clone();
    let layout = list(&mut project["editor"]["layouts"])?
        .iter()
        .find(|layout| layout["scope"]["instrument"] == original["id"])
        .cloned()
        .ok_or("Missing instrument layout")?;
    let mut last: u64 = project["allocation"]["high_water"]
        .as_str()
        .ok_or("Missing high water")?
        .parse()?;
    for at in 0..list(&mut project["tracks"])?.len() {
        let mut copy = original.clone();
        let mut card = layout.clone();
        if at > 0 {
            let mut ids = BTreeMap::new();
            for part in [&copy, &card] {
                owned_ids(part, &mut |id| {
                    last += 1;
                    ids.insert(id.to_owned(), last.to_string());
                });
            }
            rename(&mut copy, &ids);
            rename(&mut card, &ids);
        }
        let track = &mut list(&mut project["tracks"])?[at]["instrument"];
        track["instrument"] = copy["id"].clone();
        copy["name"] = track["metadata"]["name"].clone();
        if at == 0 {
            project["instruments"] = json!([copy]);
        } else {
            list(&mut project["instruments"])?.push(copy);
            list(&mut project["editor"]["layouts"])?.push(card);
        }
    }
    project["allocation"]["high_water"] = json!(last.to_string());
    Ok(project)
}

fn list(value: &mut Value) -> Result<&mut Vec<Value>, Error> {
    value.as_array_mut().ok_or_else(|| "Expected a list".into())
}

fn owned_ids(value: &Value, found: &mut impl FnMut(&str)) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                match value {
                    Value::String(id) if key == "id" => found(id),
                    value => owned_ids(value, found),
                }
            }
        }
        Value::Array(values) => values.iter().for_each(|value| owned_ids(value, found)),
        _ => {}
    }
}

/// Renames the identities in `ids` where they are declared and where they are used.
fn rename(value: &mut Value, ids: &BTreeMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(id) = ids.get(text) {
                text.clone_from(id);
            }
        }
        Value::Object(fields) => fields.values_mut().for_each(|value| rename(value, ids)),
        Value::Array(values) => values.iter_mut().for_each(|value| rename(value, ids)),
        _ => {}
    }
}

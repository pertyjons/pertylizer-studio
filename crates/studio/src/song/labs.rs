//! Bundled example projects.
use super::*;

/// The bundled Connection Lab with a chromatic saw, a release tail and no placements
/// or sections.
pub(crate) fn saw_project() -> Result<Value, Error> {
    use serde_json::json;
    let lab: Value = serde_json::from_str(include_str!(
        "../../../project/tests/fixtures/studio_connection.json"
    ))?;
    let mut project = lab["project"].clone();
    project["tunings"][0]["scale"]["degrees"] = Value::Array(
        (0..12)
            .map(|degree| json!({"kind":"cents","value":degree*100}))
            .collect(),
    );
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    for node in graph["nodes"].as_array_mut().ok_or("nodes")? {
        let definition = &mut node["definition"];
        if let Some(osc) = definition.get_mut("oscillator") {
            osc["waveform"] = json!("Sawtooth");
        }
        if let Some(env) = definition.get_mut("envelope") {
            env["release"] = json!(0.25);
        }
        if let Some(filter) = definition.get_mut("filter") {
            filter["cutoff"] = json!(8000.0);
        }
    }
    graph["edges"]
        .as_array_mut()
        .ok_or("edges")?
        .push(json!({"id":"54","from":lab["cases"][0]["from"],"to":lab["cases"][0]["to"]}));
    project["allocation"]["high_water"] = json!("54");
    project["placements"] = json!([]);
    project["tracks"] = json!([]);
    project["transport"]["sections"] = json!([]);
    Ok(project)
}

impl Song {
    #[cfg(test)]
    pub(crate) fn fixture() -> Result<Value, Error> {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../project/tests/fixtures/studio_connection.json"
        ))?;
        Ok(fixture["project"].clone())
    }

    pub fn phrase_lab() -> Result<Self, Error> {
        let mut project = saw_project()?;
        project["metadata"]["name"] = Value::from("Phrase Lab");
        project["patterns"] = Value::Array(Vec::new());
        Self::of(serde_json::from_value(project)?)
    }

    pub fn connection_lab() -> Result<Self, Error> {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../project/tests/fixtures/studio_connection.json"
        ))?;
        let project: ProjectCandidate = serde_json::from_value(fixture["project"].clone())?;
        let example = fixture["cases"]
            .as_array()
            .and_then(|cases| cases.iter().find(|c| c["outcome"] == "rendered"))
            .ok_or("Missing rendered case")?;
        let cable = GraphConnection {
            graph: serde_json::from_value(example["graph"].clone())?,
            from: serde_json::from_value(example["from"].clone())?,
            to: serde_json::from_value(example["to"].clone())?,
        };
        Ok(Self {
            case: Some(ConnectionCase { cable }),
            ..Self::of(project)?
        })
    }
}

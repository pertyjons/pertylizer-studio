//! Exact authoring request retention; effective playback uses a separate value.
use perty_project::note_grid::{ArpOctaveRequest, ArpOctaves, NoteGridConfig};
use serde_json::{Value, json};

fn config(raw: Value) -> Value {
    json!({"arpeggiator":{"mode":"up","rate":{"ticks":10},"octaves":raw,
        "gate":0.75,"swing":0.25,"velocity":"as_played","latch":false,
        "legato":false,"continuous_phase":false,"custom":[0,7,12]}})
}

#[test]
fn every_u8_request_round_trips_without_becoming_its_effective_value() {
    for raw in u8::MIN..=u8::MAX {
        let request = ArpOctaveRequest::new(raw);
        assert_eq!(request.requested(), raw);
        assert_eq!(request.effective().get(), raw.clamp(1, 4));
        let encoded = serde_json::to_string(&request).unwrap();
        assert_eq!(encoded, raw.to_string());
        assert_eq!(
            serde_json::from_str::<ArpOctaveRequest>(&encoded).unwrap(),
            request
        );
        let input = config(json!(raw));
        let decoded: NoteGridConfig = serde_json::from_str(&input.to_string()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), input);
    }
    // The effective type remains bounded; authoring storage has a different law.
    for invalid in [0, 5, 255] {
        assert!(ArpOctaves::try_from(invalid).is_err());
    }
}

#[test]
fn malformed_or_non_integer_requests_refuse_before_entering_authoring() {
    for input in [
        "-1",
        "256",
        "18446744073709551616",
        "1.0",
        "1e0",
        "0.999999999999999999999",
        "true",
        "null",
        "\"1\"",
        "[]",
        "{}",
    ] {
        assert!(
            serde_json::from_str::<ArpOctaveRequest>(input).is_err(),
            "{input}"
        );
        let wrapped = config(json!(1))
            .to_string()
            .replace("\"octaves\":1", &format!("\"octaves\":{input}"));
        assert!(
            serde_json::from_str::<NoteGridConfig>(&wrapped).is_err(),
            "{input}"
        );
    }
    let mut missing = config(json!(1));
    missing["arpeggiator"]
        .as_object_mut()
        .unwrap()
        .remove("octaves");
    assert!(serde_json::from_str::<NoteGridConfig>(&missing.to_string()).is_err());
    let mut unknown = config(json!(1));
    unknown["arpeggiator"]["octavez"] = json!(1);
    assert!(serde_json::from_str::<NoteGridConfig>(&unknown.to_string()).is_err());
}

#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;

#[test]
fn rack_preparation_and_publication_keep_every_requested_octave_value() {
    use perty_project::{
        authoring::{
            note_rack::{NoteRackDraft, NoteRackStage},
            revision::{OpenInstanceCount, OpenInstanceRegistry},
        },
        note_grid::NoteGridAnalysisLimits,
    };
    for raw in u8::MIN..=u8::MAX {
        let (candidate, assets) = canonical_fixture::fixture();
        let pattern = candidate.patterns[0].id;
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let mut owner = registry
            .open_with(candidate, assets, |b| {
                b.fill(1);
                Ok(())
            })
            .unwrap();
        let before = owner.snapshot();
        let stage: NoteGridConfig = serde_json::from_str(&config(json!(raw)).to_string()).unwrap();
        let prepared = owner
            .prepare_pattern_note_rack(
                before.revision().expected(),
                pattern,
                NoteRackDraft {
                    name: "Requested octave rack".into(),
                    description: String::new(),
                    color: None,
                    stages: vec![NoteRackStage {
                        description: String::new(),
                        config: stage.clone(),
                    }],
                },
                NoteGridAnalysisLimits {
                    nodes: 128.try_into().unwrap(),
                    edges: 128.try_into().unwrap(),
                },
            )
            .unwrap();
        assert_eq!(
            prepared.candidate().data().note_graphs[0].nodes[0].config,
            stage
        );
        assert_eq!(
            owner.commit(prepared).unwrap().effect(),
            perty_project::authoring::revision::SnapshotEffect::Published
        );
        assert_eq!(
            owner.snapshot().document().data().note_graphs[0].nodes[0].config,
            stage
        );
    }
}

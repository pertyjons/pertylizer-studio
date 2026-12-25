//! Required optional group color preserves absence without supplying a palette.
#[path = "support/note_rack_fixture.rs"]
mod note_rack_fixture;

use perty_project::{
    authoring::{AllocationAuthority, copy::*, revision::*},
    document::ProjectCandidate,
    editor::{CanvasPosition, GraphLayout, ModuleGroup},
    identity::{EditorLayoutId, GroupId},
    values::ProjectColor,
};
use serde_json::{Value, json};

fn group(color: Value) -> Value {
    json!({"id":"1","name":"Presentation","color":color,"position":{"x":0.0,"y":0.0},
        "collapsed":false,"members":[],"inputs":[],"outputs":[]})
}
#[test]
fn absent_transparent_and_colored_intent_have_distinct_closed_representations() {
    let colors = [
        None,
        Some(ProjectColor::new([0, 0, 0, 0])),
        Some(ProjectColor::new([12, 34, 56, 78])),
    ];
    let mut saved = Vec::new();
    for color in colors {
        let value = group(serde_json::to_value(color).unwrap());
        let decoded: ModuleGroup = serde_json::from_str(&value.to_string()).unwrap();
        assert_eq!(decoded.color, color);
        assert_eq!(serde_json::to_value(&decoded).unwrap(), value);
        saved.push(serde_json::to_vec(&decoded).unwrap());
    }
    assert_ne!(saved[0], saved[1]);
    assert_ne!(saved[0], saved[2]);
    assert_ne!(saved[1], saved[2]);
    let mut missing = group(Value::Null);
    missing.as_object_mut().unwrap().remove("color");
    assert!(
        serde_json::from_str::<ModuleGroup>(&missing.to_string())
            .unwrap_err()
            .to_string()
            .contains("missing field `color`")
    );
    let mut unknown = group(Value::Null);
    unknown["palette"] = json!("fallback");
    assert!(serde_json::from_str::<ModuleGroup>(&unknown.to_string()).is_err());
    for invalid in [
        json!([]),
        json!([0, 0, 0]),
        json!([0, 0, 0, 0, 0]),
        json!([-1, 0, 0, 0]),
        json!([256, 0, 0, 0]),
        json!([1.5, 0, 0, 0]),
        json!("#112233"),
        json!(false),
    ] {
        assert!(serde_json::from_str::<ModuleGroup>(&group(invalid).to_string()).is_err());
    }
}

fn copy_limits() -> CopyLimits {
    CopyLimits {
        selected_entities: CopyEntityCount::new(128),
        binding_choices: CopyChoiceCount::new(128),
        captured_document_bytes: CopyByteCount::new(1_000_000),
        prepared_document_bytes: CopyByteCount::new(1_000_000),
        referenced_asset_bytes: CopyByteCount::new(1_000_000),
    }
}
#[test]
fn saved_roots_and_central_independent_copy_preserve_each_color_state() {
    for color in [
        None,
        Some(ProjectColor::new([0, 0, 0, 0])),
        Some(ProjectColor::new([12, 34, 56, 78])),
    ] {
        let (mut candidate, assets) = note_rack_fixture::fixture();
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let layout: EditorLayoutId = batch.allocate().unwrap();
        let id: GroupId = batch.allocate().unwrap();
        candidate.editor.layouts.push(GraphLayout {
            version: perty_project::editor::EditorLayoutVersion,
            id: layout,
            scope: perty_project::editor::EditorLayoutScope::Graph {
                graph: candidate.master.effects.id,
            },
            nodes: vec![],
            groups: vec![ModuleGroup {
                id,
                name: "Presentation".into(),
                color,
                position: CanvasPosition {
                    x: 0.0.try_into().unwrap(),
                    y: 0.0.try_into().unwrap(),
                },
                collapsed: false,
                members: vec![],
                inputs: vec![],
                outputs: vec![],
            }],
            viewport: None,
        });
        candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
        let owner = registry
            .open_with(candidate, assets, |bytes| {
                bytes.fill(1);
                Ok(())
            })
            .unwrap();
        let source = owner.snapshot();
        let encoded = serde_json::to_vec(source.document()).unwrap();
        let restored = serde_json::from_slice::<ProjectCandidate>(&encoded)
            .unwrap()
            .validate(source.assets())
            .unwrap();
        assert_eq!(&restored, source.document());
        assert_eq!(restored.data().editor.layouts[0].groups[0].color, color);
        let copied = registry
            .copy_independent_with(
                source.clone(),
                &[],
                copy_limits(),
                |bytes| {
                    bytes.fill(99);
                    Ok(())
                },
                |bytes| {
                    bytes.fill(2);
                    Ok(())
                },
            )
            .unwrap();
        let snapshot = copied.snapshot();
        let target = snapshot.document();
        assert_ne!(
            target.data().allocation.namespace(),
            source.document().data().allocation.namespace()
        );
        assert_eq!(target.data().editor.layouts[0].groups[0].color, color);
        let mut expected =
            serde_json::to_value(&source.document().data().editor.layouts[0].groups[0]).unwrap();
        let actual = serde_json::to_value(&target.data().editor.layouts[0].groups[0]).unwrap();
        expected["id"] = actual["id"].clone();
        assert_eq!(actual, expected);
        assert!(owner.is_current(&source));
    }
}

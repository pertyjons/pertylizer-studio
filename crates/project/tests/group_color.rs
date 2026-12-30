//! Required optional group color preserves absence without supplying a palette.
use perty_project::{editor::ModuleGroup, values::ProjectColor};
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

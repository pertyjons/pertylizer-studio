use perty_project::notes::{Note, NoteError};
use serde_json::{Value, json};

fn authored_note() -> String {
    json!({
        "id": "1", "start": 2000, "duration": null, "pitch": 60,
        "velocity": 0.7, "legato": true, "note_graph": null,
        "glide": {"from": {"semitones": -2.5}, "time": 12.0, "interpolation": "stepped"},
        "expression": {
            "vibrato": {"depth": -0.3, "rate": 0.0, "delay": 20.0, "shape": "triangle"},
            "accent": 1.5, "gate": 0.0, "ghost": true, "probability": 0.0
        },
        "ornament": {"count": 0, "spacing": 0, "spacing_curve": "accelerate",
            "dynamics": "decrescendo", "placement": "lead_in", "pitch_offset": -12.0,
            "grace_gate": 0.25}
    })
    .to_string()
}

#[test]
fn full_note_intent_round_trips_without_runtime_or_editor_fields() {
    let note: Note = serde_json::from_str(&authored_note()).unwrap();
    note.validate().unwrap();
    assert!(note.duration.is_none());
    let expression = note.expression.as_ref().unwrap();
    assert_eq!(
        expression
            .vibrato
            .as_ref()
            .unwrap()
            .rate
            .as_hertz()
            .as_f32(),
        0.0
    );
    assert_eq!(note.ornament.as_ref().unwrap().count.as_u32(), 0);
    let saved = serde_json::to_string(&note).unwrap();
    assert_eq!(serde_json::from_str::<Note>(&saved).unwrap(), note);
    let value: Value = serde_json::from_str(&saved).unwrap();
    for field in ["track", "lane", "instance", "occurrence", "processors"] {
        assert!(value.get(field).is_none());
        let mut unexpected = value.clone();
        unexpected[field] = json!(null);
        assert!(
            serde_json::from_str::<Note>(&unexpected.to_string()).is_err(),
            "{field}"
        );
    }
}

#[test]
fn note_boundaries_reject_invalid_values_and_missing_nullable_fields() {
    let source = authored_note();
    let value: Value = serde_json::from_str(&source).unwrap();
    for field in ["duration", "glide", "expression", "ornament"] {
        let mut invalid = value.clone();
        invalid.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_str::<Note>(&invalid.to_string()).is_err(),
            "{field}"
        );
    }
    for (path, bad) in [
        ("/pitch", json!(128)),
        ("/velocity", json!(-0.1)),
        ("/glide/time", json!(-1)),
        ("/expression/vibrato/rate", json!(-1)),
        ("/expression/vibrato/delay", json!(-1)),
        ("/expression/accent", json!(-1)),
        ("/ornament/count", json!(-1)),
        ("/ornament/grace_gate", json!(1.1)),
    ] {
        let mut invalid = value.clone();
        *invalid.pointer_mut(path).unwrap() = bad;
        assert!(
            serde_json::from_str::<Note>(&invalid.to_string()).is_err(),
            "{path}"
        );
    }
    // Parse the original decimal lexeme, not an intermediary f64 that could
    // round an out-of-domain normalized value back into range.
    let invalid = source.replace("\"velocity\":0.7", "\"velocity\":1.000000000000000000001");
    assert_ne!(invalid, source);
    assert!(serde_json::from_str::<Note>(&invalid).is_err());
    let invalid = source.replace("\"time\":12.0", "\"time\":1e-999");
    assert_ne!(invalid, source);
    assert!(serde_json::from_str::<Note>(&invalid).is_err());
}

#[test]
fn empty_expression_is_rejected_but_explicit_neutral_values_are_retained() {
    let mut value: Value = serde_json::from_str(&authored_note()).unwrap();
    value["expression"] = json!({"vibrato": null, "accent": null, "gate": null,
        "ghost": false, "probability": null});
    let note: Note = serde_json::from_str(&value.to_string()).unwrap();
    assert_eq!(note.validate(), Err(NoteError::EmptyExpression));
    for (field, explicit) in [
        ("accent", json!(1)),
        ("gate", json!(1)),
        ("probability", json!(1)),
    ] {
        let mut explicit_value = value.clone();
        explicit_value["expression"][field] = explicit;
        let note: Note = serde_json::from_str(&explicit_value.to_string()).unwrap();
        note.validate().unwrap();
        assert!(note.expression.is_some());
    }
}

#[test]
fn ornament_span_overflow_is_rejected_without_discarding_lead_in_intent() {
    let mut value: Value = serde_json::from_str(&authored_note()).unwrap();
    value["start"] = json!(0);
    value["ornament"]["count"] = json!(3);
    value["ornament"]["spacing"] = json!(240);
    let note: Note = serde_json::from_str(&value.to_string()).unwrap();
    note.validate().unwrap(); // Stored lead-in intent is not event admission.
    value["ornament"]["spacing"] = json!(0);
    let minimum: Note = serde_json::from_str(&value.to_string()).unwrap();
    minimum.validate().unwrap();
    let ornament = minimum.ornament.as_ref().unwrap();
    assert_eq!(ornament.spacing.as_u64(), 0);
    assert_eq!(ornament.checked_span().unwrap().as_u64(), 2);
    let stored: Value = serde_json::from_str(&serde_json::to_string(&minimum).unwrap()).unwrap();
    assert_eq!(stored["ornament"]["spacing"], json!(0));
    value["ornament"]["spacing"] = json!(u64::MAX);
    let note: Note = serde_json::from_str(&value.to_string()).unwrap();
    assert_eq!(note.validate(), Err(NoteError::OrnamentOverflow));
}

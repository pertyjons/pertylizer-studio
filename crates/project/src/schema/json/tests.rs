use super::from_str;
use crate::mod_grid::ModGridDefinition;
use serde_json::{Value, json};
fn paths(value: &Value, path: &str, result: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            result.push(path.into());
            for (key, value) in fields {
                paths(value, &format!("{path}/{key}"), result);
            }
        }
        Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                paths(value, &format!("{path}/{index}"), result);
            }
        }
        _ => {}
    }
}
#[test]
fn standalone_mod_vocabulary_uses_typed_arrays_and_named_payloads() {
    // This checks local definition shape, not root bindings or execution.
    let fixture = json!({
        "id":"1","name":"Shape controls","description":"Inert","color":null,
        "version":2,"scope":"track","assigned_tracks":["200","100"],
        "nodes":[
            {"id":"2","description":"Hosted","config":{"module":{"definition":{"lfo":{"waveform":"Triangle","rate":0.5,"depth":0.625,"phase":0.125,"tempo_sync":false,"sync_division":0.25,"retrigger":true}},"seed":"18446744073709551615"}}},
            {"id":"3","description":"Macro","config":{"macro":{"name":"Amount","value":0.375}}},
            {"id":"4","description":"Clock","config":{"transport":{"source":"beat_phase"}}},
            {"id":"5","description":"CC","config":{"midi_cc":{"version":2,"cc":127,"channel":{"channel_request":255}}}},
            {"id":"6","description":"Source tap","config":{"audio_tap":{"source":{"track_source_channel":{"track":"300","position":"pre_fader"}}}}},
            {"id":"7","description":"Pitch","config":{"target":{"target":{"relative":"this_track_pitch"},"amount":12.5,"combine":"add"}}},
            {"id":"8","description":"Bus tap","config":{"audio_tap":{"source":{"point":{"owner":{"bus":"400"},"position":"pre_fader"}}}}},
            {"id":"9","description":"Omni","config":{"midi_cc":{"version":2,"cc":0,"channel":{"omni":{}}}}}
        ],
        "edges":[{"id":"20","from":{"node":"2","port":"out"},"to":{"node":"7","port":"in"}},{"id":"21","from":{"node":"3","port":"out"},"to":{"node":"2","port":"rate_cv"}}]
    });
    let definition = from_str::<ModGridDefinition>(&fixture.to_string()).unwrap();
    let saved = serde_json::to_value(&definition).unwrap();
    assert_eq!(
        from_str::<ModGridDefinition>(&saved.to_string()).unwrap(),
        definition
    );
    let mut objects = Vec::new();
    paths(&saved, "", &mut objects);
    assert!(objects.len() > 30);
    for path in objects {
        let mut value = saved.clone();
        let sequence = value
            .pointer(&path)
            .unwrap()
            .as_object()
            .unwrap()
            .values()
            .cloned()
            .collect();
        *value.pointer_mut(&path).unwrap() = Value::Array(sequence);
        assert!(
            from_str::<ModGridDefinition>(&value.to_string()).is_err(),
            "{path}"
        );
    }
}

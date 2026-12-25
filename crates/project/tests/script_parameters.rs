use perty_project::{
    script_parameters::{
        ScriptKnobValue, ScriptParameterState, ScriptParameterStateError, ScriptStoredValue,
    },
    scripts::{ScriptDataError, ScriptParameterHistory, ScriptParameterId},
    values::ParameterKey,
};

fn key(name: &str) -> ParameterKey {
    ParameterKey::try_from(name.to_owned()).unwrap()
}
fn row(id: u16, value: f32) -> ScriptStoredValue {
    ScriptStoredValue {
        id: ScriptParameterId::new(id),
        value: ScriptKnobValue::try_from(value).unwrap(),
    }
}
fn history() -> ScriptParameterHistory {
    ScriptParameterHistory::empty()
        .reserve([key("knob"), key("other"), key("retired")])
        .unwrap()
}

#[test]
fn canonical_sparse_values_round_trip_by_id_and_preserve_scalar_bits() {
    let state = ScriptParameterState::new(history(), vec![row(2, -0.0), row(0, 0.75)]).unwrap();
    let text = serde_json::to_string(&state).unwrap();
    assert_eq!(
        text,
        r#"{"history":{"next":"3","entries":[{"name":"knob","id":"0"},{"name":"other","id":"1"},{"name":"retired","id":"2"}]},"values":[{"id":"0","value":0.75},{"id":"2","value":-0.0}]}"#
    );
    assert_eq!(
        serde_json::from_str::<ScriptParameterState>(&text).unwrap(),
        state
    );
    assert_eq!(state.value(ScriptParameterId::new(1)), None);
    assert_eq!(state.value(ScriptParameterId::new(65535)), None);
    assert_eq!(
        state
            .value(ScriptParameterId::new(2))
            .unwrap()
            .as_f32()
            .to_bits(),
        (-0.0f32).to_bits()
    );
    assert_ne!(
        ScriptKnobValue::try_from(0.0).unwrap(),
        ScriptKnobValue::try_from(-0.0).unwrap()
    );
    let mut reversed = serde_json::to_value(&state).unwrap();
    reversed["values"].as_array_mut().unwrap().reverse();
    let decoded: ScriptParameterState = serde_json::from_value(reversed).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), text);
    for value in [
        f32::MIN,
        f32::MAX,
        f32::from_bits(1),
        -f32::from_bits(1),
        0.0,
        -0.0,
        -42.5,
    ] {
        let authored = ScriptKnobValue::try_from(value).unwrap();
        let encoded = serde_json::to_string(&authored).unwrap();
        assert_eq!(
            serde_json::from_str::<ScriptKnobValue>(&encoded).unwrap(),
            authored
        );
    }
}

#[test]
fn numeric_and_closed_schema_errors_never_become_default_values() {
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(ScriptKnobValue::try_from(value).is_err());
    }
    for raw in [
        "null", "true", "\"0.5\"", "{}", "[]", "1e1000", "1e-1000", "-1e-1000", "3.5e38",
    ] {
        assert!(
            serde_json::from_str::<ScriptKnobValue>(raw).is_err(),
            "{raw}"
        );
    }
    let state = ScriptParameterState::new(history(), vec![row(0, 0.75)]).unwrap();
    let value = serde_json::to_value(&state).unwrap();
    for path in [
        &[][..],
        &["history"][..],
        &["history", "entries", "0"][..],
        &["values", "0"][..],
    ] {
        let object = path
            .iter()
            .fold(&value, |value, key| {
                key.parse::<usize>()
                    .map_or_else(|_| &value[*key], |index| &value[index])
            })
            .as_object()
            .unwrap();
        for field in object.keys() {
            let mut candidate = value.clone();
            let target = path.iter().fold(&mut candidate, |value, key| {
                if let Ok(index) = key.parse::<usize>() {
                    &mut value[index]
                } else {
                    &mut value[*key]
                }
            });
            target.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ScriptParameterState>(candidate).is_err(),
                "{path:?}.{field}"
            );
        }
        let mut candidate = value.clone();
        let target = path.iter().fold(&mut candidate, |value, key| {
            if let Ok(index) = key.parse::<usize>() {
                &mut value[index]
            } else {
                &mut value[*key]
            }
        });
        target["unknown"] = true.into();
        assert!(
            serde_json::from_value::<ScriptParameterState>(candidate).is_err(),
            "{path:?}"
        );
    }
    for raw in [
        r#"{"history":{"next":"0","entries":[]},"values":[],"values":[]}"#,
        r#"{"history":{"next":"0","entries":[]},"history":{"next":"0","entries":[]},"values":[]}"#,
        r#"{"history":{"next":"1","entries":[{"name":"a","id":"0"}]},"values":[{"id":"0","id":"0","value":1}]}"#,
        r#"{"history":{"next":"1","entries":[{"name":"a","id":"0"}]},"values":[{"id":"0","value":1,"value":1}]}"#,
    ] {
        assert!(
            serde_json::from_str::<ScriptParameterState>(raw).is_err(),
            "{raw}"
        );
    }
}

#[test]
fn duplicate_unreserved_and_conflicting_replacements_leave_inputs_intact() {
    let state = ScriptParameterState::new(history(), vec![row(0, 0.75)]).unwrap();
    let before = state.clone();
    assert_eq!(
        state.with_values(vec![row(1, 0.5), row(1, 0.5)]),
        Err(ScriptParameterStateError::DuplicateValue {
            id: ScriptParameterId::new(1)
        })
    );
    for id in [3, u16::MAX] {
        assert_eq!(
            state.with_values(vec![row(0, 1.0), row(id, 0.5)]),
            Err(ScriptParameterStateError::UnreservedValue {
                id: ScriptParameterId::new(id)
            })
        );
    }
    let conflict = ScriptParameterHistory::empty()
        .reserve([key("different")])
        .unwrap();
    assert_eq!(
        state.retain_floor(&conflict),
        Err(ScriptParameterStateError::History(
            ScriptDataError::HistoryConflict
        ))
    );
    assert_eq!(state, before);
    for rows in [vec![row(1, 0.5), row(1, 0.5)], vec![row(3, 0.5)]] {
        let mut candidate = serde_json::to_value(&state).unwrap();
        candidate["values"] = serde_json::to_value(rows).unwrap();
        assert!(serde_json::from_value::<ScriptParameterState>(candidate).is_err());
    }
    let replaced = state.with_values(vec![row(2, -2.0)]).unwrap();
    assert_eq!(replaced.value(ScriptParameterId::new(0)), None);
    assert_eq!(
        replaced.value(ScriptParameterId::new(2)),
        Some(row(2, -2.0).value)
    );
    assert!(replaced.with_values(vec![]).unwrap().values().is_empty());
    assert_eq!(replaced.history(), state.history());
}

#[test]
fn reserve_and_restore_keep_historical_values_without_importing_future_values() {
    let old = ScriptParameterState::empty()
        .reserve([key("knob")])
        .unwrap()
        .with_values(vec![row(0, 0.75)])
        .unwrap();
    let later = old
        .reserve([key("other"), key("knob")])
        .unwrap()
        .with_values(vec![row(0, 0.875), row(1, -0.5)])
        .unwrap();
    let restored = old.retain_floor(later.history()).unwrap();
    assert_eq!(restored.history(), later.history());
    assert_eq!(restored.values(), old.values());
    assert_eq!(restored.value(ScriptParameterId::new(1)), None);
    let resumed = restored.reserve([key("new"), key("other")]).unwrap();
    assert_eq!(
        resumed.history().get(&key("new")),
        Some(ScriptParameterId::new(2))
    );
    assert_eq!(
        resumed.history().get(&key("other")),
        Some(ScriptParameterId::new(1))
    );
    assert_eq!(resumed.values(), old.values());
    assert_eq!(later.retain_floor(old.history()).unwrap(), later);
    assert_eq!(
        ScriptParameterState::empty()
            .retain_floor(later.history())
            .unwrap()
            .values(),
        []
    );
}

use perty_project::{
    authoring::script::{ScriptAuthoringAuthority, ScriptAuthoringError},
    identity::{LogicalNodeIdentity, NodeId, ProjectNamespace, ScriptStateId},
    scripts::*,
    values::ParameterKey,
};
fn key(name: &str) -> ParameterKey {
    ParameterKey::try_from(name.to_owned()).unwrap()
}
fn definition() -> ScriptDefinition {
    ScriptDefinition::new(
        ScriptDomain::Control,
        "out = 1".to_owned().into(),
        ScriptStateId::try_from(2).unwrap(),
        perty_project::script_parameters::ScriptParameterState::new(
            ScriptParameterHistory::empty(),
            Vec::new(),
        )
        .unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    )
}
fn owner() -> LogicalNodeIdentity {
    LogicalNodeIdentity::new(
        ProjectNamespace::from_bytes([3; 16]),
        NodeId::try_from(1).unwrap(),
    )
}
#[test]
fn history_round_trip_is_canonical_and_retains_removed_names() {
    let history = ScriptParameterHistory::empty()
        .reserve([key("b"), key("a"), key("b")])
        .unwrap();
    assert_eq!(history.get(&key("b")), Some(ScriptParameterId::new(0)));
    assert_eq!(history.get(&key("a")), Some(ScriptParameterId::new(1)));
    let text = serde_json::to_string(&history).unwrap();
    assert_eq!(
        text,
        r#"{"next":"2","entries":[{"name":"a","id":"1"},{"name":"b","id":"0"}]}"#
    );
    assert_eq!(
        serde_json::from_str::<ScriptParameterHistory>(&text).unwrap(),
        history
    );
    let reversed = r#"{"next":"2","entries":[{"name":"b","id":"0"},{"name":"a","id":"1"}]}"#;
    assert_eq!(
        serde_json::to_string(&serde_json::from_str::<ScriptParameterHistory>(reversed).unwrap())
            .unwrap(),
        text
    );
    let source = definition()
        .stage_source("out = missing".to_owned().into(), [key("a"), key("b")])
        .unwrap();
    assert!(source.parameters().get(&key("a")).is_some());
    assert_eq!(source.source().as_str(), "out = missing");
}
#[test]
fn malformed_history_and_identity_encodings_are_refused() {
    for raw in [
        "0",
        r#""00""#,
        r#""+1""#,
        r#""65536""#,
        r#""-1""#,
        r#""1e0""#,
        "null",
    ] {
        assert!(
            serde_json::from_str::<ScriptParameterId>(raw).is_err(),
            "{raw}"
        );
    }
    for raw in [
        r#"{"entries":[]}"#,
        r#"{"next":"0"}"#,
        r#"{"next":"0","entries":[],"extra":1}"#,
        r#"{"next":"0","next":"0","entries":[]}"#,
        r#"{"next":null,"entries":[]}"#,
        r#"{"next":"1","entries":[]}"#,
        r#"{"next":"0","entries":[{"name":"a","id":"0"}]}"#,
        r#"{"next":"1","entries":[{"name":"a","id":"1"}]}"#,
        r#"{"next":"2","entries":[{"name":"a","id":"0"},{"name":"a","id":"1"}]}"#,
        r#"{"next":"2","entries":[{"name":"a","id":"0"},{"name":"b","id":"0"}]}"#,
        r#"{"next":"1","entries":[{"name":"a.b","id":"0"}]}"#,
        r#"{"next":"1","entries":[{"name":"a","id":"0","extra":1}]}"#,
        r#"{"next":"1","entries":[{"name":"a"}]}"#,
    ] {
        assert!(
            serde_json::from_str::<ScriptParameterHistory>(raw).is_err(),
            "{raw}"
        );
    }
}
#[test]
fn definition_preserves_arbitrary_source_and_closed_required_fields() {
    let source = "λ\0".repeat(4097);
    for domain in [
        ScriptDomain::Control,
        ScriptDomain::AudioMono,
        ScriptDomain::AudioStereo,
    ] {
        let definition = ScriptDefinition::new(
            domain,
            source.clone().into(),
            ScriptStateId::try_from(u64::MAX).unwrap(),
            perty_project::script_parameters::ScriptParameterState::new(
                ScriptParameterHistory::empty(),
                Vec::new(),
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        );
        let value = serde_json::to_value(&definition).unwrap();
        assert_eq!(
            serde_json::from_value::<ScriptDefinition>(value.clone()).unwrap(),
            definition
        );
        for field in [
            "version",
            "domain",
            "source",
            "state",
            "parameter_state",
            "bindings",
        ] {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ScriptDefinition>(missing).is_err(),
                "{field}"
            );
        }
        let mut unknown = value.clone();
        unknown["unknown"] = true.into();
        assert!(serde_json::from_value::<ScriptDefinition>(unknown).is_err());
        let mut zero = value;
        zero["state"] = "0".into();
        assert!(serde_json::from_value::<ScriptDefinition>(zero).is_err());
    }
}
#[test]
fn explicit_commit_and_undo_retain_the_floor_and_refuse_stale_candidates() {
    let original = definition();
    let mut authority = ScriptAuthoringAuthority::open(owner(), &original);
    let a = authority
        .stage_source(
            owner(),
            &original,
            "param a = 0.5\nout = missing".to_owned().into(),
            [key("a")],
        )
        .unwrap();
    let stale = authority
        .stage_source(owner(), &original, "out = 0".to_owned().into(), [])
        .unwrap();
    let committed = a.candidate().clone();
    a.commit(&mut authority).unwrap();
    assert!(matches!(
        stale.commit(&mut authority),
        Err(ScriptAuthoringError::Stale)
    ));
    let undo = authority.stage_restore(owner(), &original).unwrap();
    assert_eq!(undo.candidate().source(), original.source());
    assert_eq!(
        undo.candidate().parameters().get(&key("a")),
        Some(ScriptParameterId::new(0))
    );
    let restored = undo.candidate().clone();
    undo.commit(&mut authority).unwrap();
    let b = authority
        .stage_source(
            owner(),
            &restored,
            "param b = 0.2\nout = b".to_owned().into(),
            [key("b")],
        )
        .unwrap();
    assert_eq!(
        b.candidate().parameters().get(&key("b")),
        Some(ScriptParameterId::new(1))
    );
    let bcontent = b.candidate().clone();
    b.commit(&mut authority).unwrap();
    let redo = authority.stage_restore(owner(), &committed).unwrap();
    assert_eq!(redo.candidate().parameters(), bcontent.parameters());
    let other = LogicalNodeIdentity::new(ProjectNamespace::from_bytes([4; 16]), owner().node());
    assert!(matches!(
        authority.stage_restore(other, &original),
        Err(ScriptAuthoringError::WrongOwner)
    ));
    let other_node = LogicalNodeIdentity::new(owner().namespace(), NodeId::try_from(9).unwrap());
    assert!(matches!(
        authority.stage_restore(other_node, &original),
        Err(ScriptAuthoringError::WrongOwner)
    ));
    let other_state = ScriptDefinition::new(
        original.domain(),
        original.source().clone(),
        ScriptStateId::try_from(3).unwrap(),
        perty_project::script_parameters::ScriptParameterState::new(
            original.parameters().clone(),
            Vec::new(),
        )
        .unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    let restored_state = authority.stage_restore(owner(), &other_state).unwrap();
    assert_eq!(restored_state.candidate().state(), other_state.state());
    assert_eq!(restored_state.candidate().parameters(), authority.history());
}
#[test]
fn conflicting_history_refuses_without_changing_the_floor() {
    let a = ScriptParameterHistory::empty().reserve([key("a")]).unwrap();
    let b = ScriptParameterHistory::empty().reserve([key("b")]).unwrap();
    assert_eq!(a.retain_floor(&b), Err(ScriptDataError::HistoryConflict));
    let adef = ScriptDefinition::new(
        ScriptDomain::Control,
        "out = 0".to_owned().into(),
        definition().state(),
        perty_project::script_parameters::ScriptParameterState::new(a.clone(), Vec::new()).unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    let authority = ScriptAuthoringAuthority::open(owner(), &adef);
    let conflict = ScriptDefinition::new(
        ScriptDomain::Control,
        "out = 1".to_owned().into(),
        adef.state(),
        perty_project::script_parameters::ScriptParameterState::new(b, Vec::new()).unwrap(),
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    assert!(matches!(
        authority.stage_restore(owner(), &conflict),
        Err(ScriptAuthoringError::Data(
            perty_project::script_parameters::ScriptParameterStateError::History(
                ScriptDataError::HistoryConflict
            )
        ))
    ));
    assert_eq!(authority.history(), &a);
}
#[test]
fn exhaustion_never_reuses_a_removed_id_or_publishes_a_partial_reservation() {
    let names = (0..=u16::MAX).map(|id| key(&format!("p{id}")));
    let full = ScriptParameterHistory::empty().reserve(names).unwrap();
    assert_eq!(full.next(), None);
    assert_eq!(full.entries().len(), 65536);
    assert_eq!(
        full.get(&key("p65535")),
        Some(ScriptParameterId::new(u16::MAX))
    );
    let before = full.clone();
    assert_eq!(
        full.reserve([key("p0"), key("new")]),
        Err(ScriptDataError::Exhausted)
    );
    assert_eq!(full, before);
    let encoded = serde_json::to_string(&full).unwrap();
    assert_eq!(
        serde_json::from_str::<ScriptParameterHistory>(&encoded).unwrap(),
        full
    );
}

#[test]
fn versioned_values_reject_old_input_versions_and_malformed_nested_state() {
    use perty_project::script_parameters::{
        ScriptKnobValue, ScriptParameterState, ScriptStoredValue,
    };
    let state = ScriptParameterState::new(
        ScriptParameterHistory::empty().reserve([key("a")]).unwrap(),
        vec![ScriptStoredValue {
            id: ScriptParameterId::new(0),
            value: ScriptKnobValue::try_from(-0.0).unwrap(),
        }],
    )
    .unwrap();
    let definition = ScriptDefinition::new(
        ScriptDomain::Control,
        "invalid source".to_owned().into(),
        ScriptStateId::try_from(2).unwrap(),
        state,
        perty_project::script_bindings::ScriptBindingTable::empty(),
    );
    let value = serde_json::to_value(&definition).unwrap();
    assert_eq!(value["version"], 2);
    assert_eq!(
        serde_json::from_value::<ScriptDefinition>(value.clone()).unwrap(),
        definition
    );
    let old = serde_json::json!({"domain":"control", "source":"out = 1", "state":"2", "parameters":{"next":"0", "entries":[]}});
    assert!(serde_json::from_value::<ScriptDefinition>(old).is_err());
    for version in [
        serde_json::json!(0),
        serde_json::json!(1),
        serde_json::json!(3),
        serde_json::json!(null),
        serde_json::json!("2"),
        serde_json::json!(2.0),
        serde_json::json!(-1),
    ] {
        let mut bad = value.clone();
        bad["version"] = version;
        assert!(serde_json::from_value::<ScriptDefinition>(bad).is_err());
    }
    for path in [
        &["bindings"][..],
        &["parameter_state"][..],
        &["parameter_state", "history"][..],
        &["parameter_state", "values", "0"][..],
    ] {
        let get = |candidate: &serde_json::Value| {
            path.iter()
                .fold(candidate, |value, key| {
                    if let Ok(index) = key.parse::<usize>() {
                        &value[index]
                    } else {
                        &value[*key]
                    }
                })
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        for field in get(&value)
            .into_iter()
            .chain(std::iter::once("unknown".to_owned()))
        {
            let mut bad = value.clone();
            let target = path.iter().fold(&mut bad, |value, key| {
                if let Ok(index) = key.parse::<usize>() {
                    &mut value[index]
                } else {
                    &mut value[*key]
                }
            });
            if field == "unknown" {
                target[&field] = true.into();
            } else {
                target.as_object_mut().unwrap().remove(&field);
            }
            assert!(
                serde_json::from_value::<ScriptDefinition>(bad).is_err(),
                "{path:?}.{field}"
            );
        }
    }
    for rows in [
        serde_json::json!([{"id":"0","value":0},{"id":"0","value":1}]),
        serde_json::json!([{"id":"1","value":0}]),
    ] {
        let mut bad = value.clone();
        bad["parameter_state"]["values"] = rows;
        assert!(serde_json::from_value::<ScriptDefinition>(bad).is_err());
    }
    assert_eq!(
        serde_json::from_slice::<ScriptDefinition>(&serde_json::to_vec(&definition).unwrap())
            .unwrap(),
        definition
    );
}

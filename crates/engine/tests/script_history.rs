//! Retained Script parameter identities survive reconstruction, not just a clone.
use perty_engine::{
    ir::{NodeId, ParameterId},
    logical::{LogicalNodeIdentity, ProjectNamespace},
    quantities::SampleRate,
    script::{
        CanonicalScriptIdentity, ProjectSeed, ScriptHistoryError, ScriptIdentity,
        ScriptParameterHistory, ScriptParameterName, ScriptStateId,
    },
};
fn name(value: &str) -> ScriptParameterName {
    ScriptParameterName::try_from(value.to_owned()).unwrap()
}
fn fresh(history: ScriptParameterHistory) -> ScriptIdentity {
    ScriptIdentity::new_canonical_with_history(
        NodeId::new(10),
        CanonicalScriptIdentity::new(
            LogicalNodeIdentity::new(ProjectNamespace::from_bytes([7; 16]), u64::MAX).unwrap(),
            ScriptStateId::new(9),
        )
        .unwrap(),
        ProjectSeed::new(42),
        history,
    )
}
fn compile(id: &mut ScriptIdentity, source: &str) -> perty_engine::script::ScriptProgram {
    id.compile_control(source, SampleRate::new(48_000.0).unwrap(), &[])
        .unwrap()
}
#[test]
fn restored_history_preserves_removed_keys_and_reordered_active_slots() {
    let history = ScriptParameterHistory::new(
        Some(ParameterId::new(2)),
        vec![
            (name("b"), ParameterId::new(1)),
            (name("a"), ParameterId::FIRST),
        ],
    )
    .unwrap();
    let mut identity = fresh(history.clone());
    let before = identity.clone();
    let missing = identity
        .compile_control(
            "param b = 0.5\nparam c = 0.2\nout = b + c",
            SampleRate::new(48_000.0).unwrap(),
            &[],
        )
        .unwrap_err();
    assert!(
        missing
            .iter()
            .any(|error| error.message.contains("no retained reservation"))
    );
    assert_eq!(identity, before);
    let authored = ScriptParameterHistory::new(
        Some(ParameterId::new(3)),
        vec![
            (name("a"), ParameterId::FIRST),
            (name("b"), ParameterId::new(1)),
            (name("c"), ParameterId::new(2)),
        ],
    )
    .unwrap();
    identity = fresh(authored);
    let active = compile(&mut identity, "param b = 0.5\nparam c = 0.2\nout = b + c");
    assert_eq!(active.parameters()[0].id, ParameterId::new(1));
    assert_eq!(active.parameters()[1].id, ParameterId::new(2));
    let retained = identity.parameter_history();
    assert_eq!(retained.next(), Some(ParameterId::new(3)));
    assert_eq!(
        retained
            .entries()
            .map(|(key, id)| (key.as_str(), id.as_raw()))
            .collect::<Vec<_>>(),
        vec![("a", 0), ("b", 1), ("c", 2)]
    );
    assert_eq!(history.next(), Some(ParameterId::new(2)));
    let mut restored = fresh(retained.clone()).with_ir_node(NodeId::new(u32::MAX));
    let before = restored.clone();
    assert!(
        restored
            .compile_control(
                "param d = 0.2\nout = missing",
                SampleRate::new(48_000.0).unwrap(),
                &[]
            )
            .is_err()
    );
    assert_eq!(restored, before);
    let old = compile(&mut restored, "param a = 0.8\nout = a");
    assert_eq!(old.parameters()[0].id, ParameterId::FIRST);
    assert_eq!(restored.parameter_history(), retained);
}
#[test]
fn history_refuses_incomplete_aliased_or_out_of_cursor_rows() {
    let next = Some(ParameterId::new(2));
    for invalid in ["", "1a", "a-b", "a b", "å", "a.b"] {
        assert_eq!(
            ScriptParameterName::try_from(invalid.to_owned()),
            Err(ScriptHistoryError::InvalidName)
        );
    }
    for valid in ["a", "A", "_", "_42"] {
        assert!(ScriptParameterName::try_from(valid.to_owned()).is_ok());
    }
    assert_eq!(
        ScriptParameterHistory::new(next, vec![(name("a"), ParameterId::FIRST)]),
        Err(ScriptHistoryError::Incomplete)
    );
    assert_eq!(
        ScriptParameterHistory::new(None, vec![]),
        Err(ScriptHistoryError::Incomplete)
    );
    assert_eq!(
        ScriptParameterHistory::new(
            next,
            vec![
                (name("a"), ParameterId::FIRST),
                (name("a"), ParameterId::new(1))
            ]
        ),
        Err(ScriptHistoryError::DuplicateName)
    );
    assert_eq!(
        ScriptParameterHistory::new(
            next,
            vec![
                (name("a"), ParameterId::FIRST),
                (name("b"), ParameterId::FIRST)
            ]
        ),
        Err(ScriptHistoryError::DuplicateId {
            id: ParameterId::FIRST
        })
    );
    assert_eq!(
        ScriptParameterHistory::new(
            next,
            vec![
                (name("a"), ParameterId::FIRST),
                (name("b"), ParameterId::new(2))
            ]
        ),
        Err(ScriptHistoryError::BeyondCursor {
            id: ParameterId::new(2)
        })
    );
    assert!(ScriptParameterHistory::new(Some(ParameterId::FIRST), vec![]).is_ok());
}
#[test]
fn exhausted_history_still_compiles_existing_keys_but_never_reuses_a_removed_id() {
    let rows = (0..=u16::MAX)
        .map(|id| (name(&format!("p{id}")), ParameterId::new(id)))
        .collect();
    let history = ScriptParameterHistory::new(None, rows).unwrap();
    let mut identity = fresh(history.clone());
    let last = compile(&mut identity, "param p65535 = 0.5\nout = p65535");
    assert_eq!(last.parameters()[0].id, ParameterId::new(u16::MAX));
    assert_eq!(identity.parameter_history(), history);
    let before = identity.clone();
    let errors = identity
        .compile_control(
            "param fresh = 0.2\nout = fresh",
            SampleRate::new(48_000.0).unwrap(),
            &[],
        )
        .unwrap_err();
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("no retained reservation"))
    );
    assert_eq!(identity, before);
    assert_eq!(identity.parameter_history().next(), None);
}

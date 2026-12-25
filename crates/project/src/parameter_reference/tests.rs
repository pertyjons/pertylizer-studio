use super::*;
use crate::{
    identity::ScriptStateId,
    script_bindings::ScriptBindingTable,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDomain, ScriptParameterHistory},
};
fn key() -> ParameterKey {
    ParameterKey::try_from("retired".to_owned()).unwrap()
}
fn script() -> ScriptDefinition {
    let history = ScriptParameterHistory::empty().reserve([key()]).unwrap();
    ScriptDefinition::new(
        ScriptDomain::Control,
        "0".to_owned().into(),
        ScriptStateId::try_from(1_u64).unwrap(),
        ScriptParameterState::new(history, vec![]).unwrap(),
        ScriptBindingTable::empty(),
    )
}
#[test]
fn concrete_parameter_spaces_and_retired_history_are_checked() {
    let script = script();
    assert_eq!(
        ParameterSelector::Native(key()).validate_concrete(None),
        Ok(())
    );
    assert_eq!(
        ParameterSelector::Native(key()).validate_concrete(Some(&script)),
        Err(ParameterReferenceError::NativeOnScript)
    );
    assert_eq!(
        ParameterSelector::Script(ScriptParameterId::new(0)).validate_concrete(None),
        Err(ParameterReferenceError::ScriptOnNative)
    );
    assert_eq!(
        ParameterSelector::Script(ScriptParameterId::new(0)).validate_concrete(Some(&script)),
        Ok(())
    );
    assert_eq!(
        ParameterSelector::Script(ScriptParameterId::new(1)).validate_concrete(Some(&script)),
        Err(ParameterReferenceError::Unreserved(ScriptParameterId::new(
            1
        )))
    );
}
#[test]
fn closed_tagged_selectors_preserve_identity_and_reject_old_keys() {
    for selector in [
        ParameterSelector::Native(key()),
        ParameterSelector::Script(ScriptParameterId::new(u16::MAX)),
    ] {
        let encoded = serde_json::to_vec(&selector).unwrap();
        let decoded: ParameterSelector = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, selector);
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
    }
    for raw in [
        r#""retired""#,
        r#"{"script":0}"#,
        r#"{"script":"00"}"#,
        r#"{"script":"65536"}"#,
        r#"{"script":"0","native":"retired"}"#,
        r#"{"unknown":"retired"}"#,
        r#"{"native":null}"#,
    ] {
        assert!(
            serde_json::from_str::<ParameterSelector>(raw).is_err(),
            "{raw}"
        );
    }
}

use super::*;
use crate::{script_bindings::ScriptBindingTable, script_parameters::ScriptParameterState};

fn script(source: &str) -> ScriptDefinition {
    let state = ScriptParameterState::empty()
        .reserve(["a", "b"].map(|name| ParameterKey::try_from(name.to_owned()).unwrap()))
        .unwrap();
    ScriptDefinition::new(
        ScriptDomain::Control,
        source.to_owned().into(),
        1.try_into().unwrap(),
        state,
        ScriptBindingTable::empty(),
    )
}

#[test]
fn edited_configuration_reports_the_native_creation_default() {
    let mut oscillator = super::super::presentation::oscillator_preset().unwrap();
    oscillator.frequency = perty_core::units::Hertz::new(1234.)
        .unwrap()
        .try_into()
        .unwrap();
    let fields = ParameterOwner::Native(&NodeDefinition::Oscillator(oscillator))
        .descriptors()
        .unwrap();
    let frequency = fields.iter().find(|f| f["path"] == "/frequency").unwrap();
    assert_eq!(frequency["default_value"], 440.);
    assert_eq!(frequency["native_value"], 1234.);
    assert_eq!(
        fields.iter().find(|f| f["path"] == "/waveform").unwrap()["default_value"],
        "Sine"
    );
}

#[test]
fn active_script_ranges_and_stable_ids_follow_source_changes() {
    let mut definition =
        script("param a = 0.07 [0, 1] unit percent\nparam b = 0 [0, 1]\nout = a + b");
    let owner = ParameterOwner::Script {
        definition: &definition,
        hosted: false,
    };
    let id = ScriptParameterId::new(0);
    let node = 1.try_into().unwrap();
    let unchanged = owner.descriptors().unwrap();
    assert_eq!(unchanged[0]["display_value"], 7);
    assert_eq!(unchanged[0]["maximum"], 100);
    assert_eq!(unchanged[0]["native_value"], 0.07);
    assert_eq!(unchanged[0]["native_maximum"], 1.0);
    assert!(
        owner
            .operation(node, "/parameters/0", "1.00000000000000000001")
            .is_err()
    );
    assert_eq!(owner.descriptors().unwrap(), unchanged);
    change_script(&mut definition, id, 0.75.try_into().unwrap()).unwrap();
    let updated = definition
        .stage_source(
            "param b = 0 [0, 1]\nparam a = 0.1 [0, 0.2]\nout = a + b"
                .to_owned()
                .into(),
            [],
        )
        .unwrap();
    let items = ParameterOwner::Script {
        definition: &updated,
        hosted: false,
    }
    .descriptors()
    .unwrap();
    assert_eq!(items[1]["path"], "/parameters/0");
    assert_eq!(items[1]["native_value"], 0.75);
    assert!(items[1]["playback_diagnostic"].is_string());
    let mut fixed = updated;
    change_script(&mut fixed, id, 0.1.try_into().unwrap()).unwrap();
    let items = ParameterOwner::Script {
        definition: &fixed,
        hosted: false,
    }
    .descriptors()
    .unwrap();
    assert_eq!(items[1]["native_value"], 0.1);
    assert_eq!(items[1]["playback_diagnostic"], Value::Null);
    for invalid in [
        "param a = 0.5 [1, 0]\nout = a",
        "param a = 2 [0, 1]\nout = a",
    ] {
        assert!(
            ParameterOwner::Script {
                definition: &script(invalid),
                hosted: true
            }
            .descriptors()
            .is_err(),
            "{invalid}"
        );
    }
}

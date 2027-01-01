use super::*;
use perty_project::{script_bindings::ScriptBindingTable, script_parameters::ScriptParameterState};
use perty_script::symbols::CONTEXT_CATALOG;

fn prepared(
    place: ScriptPlace,
    domain: ScriptDomain,
    source: &str,
) -> Result<PreparedScriptSource> {
    let id = NodeId::try_from(7_u64).unwrap();
    let definition = ScriptDefinition::new(
        domain,
        source.to_owned().into(),
        1.try_into().unwrap(),
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    prepare_source(id, &definition, SampleRate::new(48_000.).unwrap(), place)
}

#[test]
fn playback_supplies_every_name_and_refuses_only_outputs_that_nothing_reads() {
    use ScriptPlace::{MatrixRow, Module};
    for &(name, _) in CONTEXT_CATALOG {
        let result = prepared(Module, ScriptDomain::Control, &format!("out = {name}"));
        assert!(result.is_ok(), "{name}");
    }
    let four = "out1 = 1\nout2 = pulse(4)\nout3 = age\nout4 = beat";
    assert!(prepared(Module, ScriptDomain::Control, four).is_ok());
    assert!(prepared(Module, ScriptDomain::AudioMono, "out = first_sample").is_ok());
    for (place, domain, source) in [
        (MatrixRow, ScriptDomain::Control, "out2 = 1"),
        (
            Module,
            ScriptDomain::AudioMono,
            "out.left = 1\nout.right = 1",
        ),
    ] {
        let Err(Fault::ScriptCompilation { diagnostics, .. }) = prepared(place, domain, source)
        else {
            panic!("{source} was accepted");
        };
        assert_eq!(diagnostics.len(), 1, "{source}: {diagnostics:?}");
        assert!(diagnostics[0].message.starts_with("playback does not"));
    }
    // A warning is kept beside the refusal.
    let source = "arr t = [1, 2, 3]\nout2 = t[5]";
    let Err(Fault::ScriptCompilation { diagnostics, .. }) =
        prepared(MatrixRow, ScriptDomain::Control, source)
    else {
        panic!("{source} was accepted");
    };
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
}

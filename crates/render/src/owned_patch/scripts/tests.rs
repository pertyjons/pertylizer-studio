use super::*;
use perty_project::{script_bindings::ScriptBindingTable, script_parameters::ScriptParameterState};
use perty_script::symbols::{CONTEXT_CATALOG, context_from_name};

fn prepared(domain: ScriptDomain, source: &str) -> Result<PreparedScriptSource> {
    let id = NodeId::try_from(7_u64).unwrap();
    let definition = ScriptDefinition::new(
        domain,
        source.to_owned().into(),
        1.try_into().unwrap(),
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    prepare_source(id, &definition, SampleRate::new(48_000.).unwrap())
}

#[test]
fn playback_refuses_exactly_the_sources_that_it_does_not_supply() {
    for &(name, _) in CONTEXT_CATALOG {
        let supplied = ["cr", "sr", "first_sample"].contains(&name);
        assert_eq!(context_from_name(name).unwrap().plays(), supplied, "{name}");
        let result = prepared(ScriptDomain::Control, &format!("out = {name}"));
        assert_eq!(result.is_ok(), supplied, "{name}");
    }
    let audio = "out = first_sample";
    assert!(prepared(ScriptDomain::AudioMono, audio).is_ok());
    for (domain, source) in [
        (ScriptDomain::Control, "out = pulse(4)"),
        (ScriptDomain::Control, "out2 = 1"),
        (ScriptDomain::AudioMono, "out.left = 1\nout.right = 1"),
    ] {
        let Err(Fault::ScriptCompilation { diagnostics, .. }) = prepared(domain, source) else {
            panic!("{source} was accepted");
        };
        assert_eq!(diagnostics.len(), 1, "{source}: {diagnostics:?}");
        assert!(diagnostics[0].message.starts_with("playback does not"));
    }
    // A warning is kept beside the refusal.
    let source = "arr t = [1, 2, 3]\nout2 = t[5]";
    let Err(Fault::ScriptCompilation { diagnostics, .. }) = prepared(ScriptDomain::Control, source)
    else {
        panic!("{source} was accepted");
    };
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
}

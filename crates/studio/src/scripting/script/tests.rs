use super::*;

#[test]
fn a_draft_reports_its_problems_by_line_and_its_names_and_references() {
    let broken = check(ScriptDomain::Control, "param depth = 0.5 [0, 1]\nout1 = ");
    assert!(!broken.compiled);
    let first = broken.problems.first().map(|p| p.line);
    assert_eq!(first, Some(2), "{broken:?}");
    let good = check(
        ScriptDomain::Control,
        "param depth = 0.5 [0, 1] \"Depth\"\nsrc c = flt-1.cutoff\nsrc w = lfo-2.out\nout1 = c * w * depth",
    );
    assert!(good.compiled, "{good:?}");
    assert_eq!(
        good.parameters
            .iter()
            .map(ParameterKey::as_str)
            .collect::<Vec<_>>(),
        ["depth"]
    );
    assert_eq!(
        good.references.iter().map(spelling).collect::<Vec<_>>(),
        ["flt-1.cutoff", "lfo-2.out"]
    );
}

/// The renderer uses the same rule, see `playback_refuses_exactly_the_sources_that_it_does_not_supply`.
#[test]
fn a_script_that_playback_refuses_says_so() {
    for (domain, source, at) in [
        (ScriptDomain::Control, "out = 1\n", None),
        (
            ScriptDomain::Control,
            "let x = 1\nout = beat * x",
            Some((2, 7)),
        ),
        (ScriptDomain::Control, "out1 = 1\nout2 = 1", Some((2, 1))),
        (
            ScriptDomain::AudioMono,
            "out.left = 1\nout.right = 1",
            Some((2, 1)),
        ),
        (
            ScriptDomain::AudioStereo,
            "out.left = 1\nout.right = 1",
            None,
        ),
    ] {
        let checked = check(domain, source);
        assert!(checked.compiled, "{source}: {checked:?}");
        assert_eq!(checked.plays, at.is_none(), "{source}");
        let found = checked.problems.first().map(|p| (p.line, p.column));
        assert_eq!(found, at, "{source}: {checked:?}");
    }
}

/// A range the document's declaration reader refuses is reported, so
/// Apply cannot store a Script whose parameters the card cannot read.
#[test]
fn a_parameter_outside_or_without_its_range_is_refused() {
    for source in [
        "param depth = 2 [0, 1]\nout1 = depth",
        "param depth = 0.5 [1, 0]\nout1 = depth",
    ] {
        let checked = check(ScriptDomain::Control, source);
        assert!(!checked.compiled, "{source}: {checked:?}");
        assert!(checked.parameters.is_empty());
        assert!(
            checked
                .problems
                .iter()
                .any(|p| p.message.contains("range must be finite")),
            "{checked:?}"
        );
    }
}

/// Every native type with a module type answers to a Script name.
#[test]
fn every_native_type_has_a_script_name() {
    let unnamed: Vec<&str> = perty_project::authoring::presentation::modules()
        .map(|module| module.variant)
        .filter(|variant| module_name_of(variant).is_none())
        .collect();
    assert!(unnamed.is_empty(), "{unnamed:?}");
}

#[test]
fn the_starter_compiles_and_declares_its_depth() {
    let starter = check(ScriptDomain::Control, STARTER);
    assert!(
        starter.compiled && starter.problems.is_empty(),
        "{starter:?}"
    );
    assert_eq!(starter.parameters.len(), 1);
}

#[test]
fn places_count_lines_and_characters_from_one() {
    assert_eq!(place("ab\ncdé\nx", 0), (1, 1));
    assert_eq!(place("ab\ncdé\nx", 3), (2, 1));
    assert_eq!(place("ab\ncdé\nx", 8), (3, 1));
    assert_eq!(place("ab", 99), (1, 3));
}

#[test]
fn types_answer_to_their_script_names() {
    let lfo = perty_project::authoring::presentation::lfo::creation_preset()
        .map(|config| serde_json::json!({"lfo": config}));
    let filter = perty_project::authoring::presentation::filter::creation_preset()
        .map(|config| serde_json::json!({"filter": config}));
    for (definition, name) in [(lfo, "lfo"), (filter, "flt")] {
        let definition: NodeDefinition =
            serde_json::from_value(definition.expect("preset")).expect("definition");
        assert_eq!(module_name(&definition), Some(name));
    }
}

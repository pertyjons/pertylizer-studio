use super::*;

#[test]
fn function_catalog_matches_compiler() {
    let mut names = std::collections::BTreeSet::new();
    for &(name, spec, args) in FUNCTION_CATALOG {
        assert!(names.insert(name));
        assert_eq!(resolve_fn(name), Some(spec));
        assert_eq!(args.split_terminator(',').count(), spec.max_arity, "{name}");
        assert!(spec.accepts_arity(spec.min_arity));
        assert!(spec.accepts_arity(spec.max_arity));
        assert!(!spec.accepts_arity(spec.max_arity + 1));
    }
    assert!(!resolve_fn("rand").unwrap().accepts_arity(1));
    for (alias, name) in [("mix", "lerp"), ("smooth", "lag"), ("prev", "z1")] {
        assert_eq!(resolve_fn(alias), resolve_fn(name));
        assert!(names.contains(alias));
    }
}

#[test]
fn catalog_arities_compile_in_audio_scripts() {
    let options = crate::CompileOptions {
        audio_rate: true,
        ..Default::default()
    };
    for &(name, spec, _) in FUNCTION_CATALOG {
        for count in 0..=spec.max_arity + 1 {
            let args = vec!["1"; count].join(", ");
            let source = format!("out = {name}({args})");
            let (program, diagnostics) = crate::compile(&source, &options);
            assert_eq!(
                program.is_some(),
                spec.accepts_arity(count),
                "{source}: {diagnostics:?}"
            );
        }
    }
}

/// Every label catalog entry must resolve through its `*_from_name`, so the
/// editor pickers can never offer an identifier the compiler rejects.
#[test]
fn macro_catalog_resolves() {
    for (name, _label) in MACRO_CATALOG {
        assert!(macro_from_name(name).is_some(), "macro {name} unresolved");
    }
}

#[test]
fn context_catalog_resolves() {
    for (name, _label) in CONTEXT_CATALOG {
        assert!(
            context_from_name(name).is_some(),
            "context {name} unresolved"
        );
    }
}

/// Exhaustive map from every `Context` variant to its picker-catalog name, or
/// `None` for vars deliberately excluded from the control-script picker
/// (audio-only). Exhaustive on purpose: adding a `Context` variant fails to
/// compile here until its catalog membership is declared, which is the
/// forcing function that keeps [`CONTEXT_CATALOG`] (and the sites that mirror
/// it — the GUI help popup, `docs/yams.md`) from silently drifting.
fn catalog_name(var: Context) -> Option<&'static str> {
    match var {
        Context::Gate => Some("gate"),
        Context::GateOn => Some("gate_on"),
        Context::Age => Some("age"),
        Context::Cr => Some("cr"),
        Context::Sr => Some("sr"),
        Context::NoteHz => Some("note_hz"),
        Context::Beat => Some("beat"),
        Context::BarPhase => Some("bar_phase"),
        Context::Tempo => Some("tempo"),
        Context::Playing => Some("playing"),
        Context::FirstSample => None, // audio-only; not offered in the picker
    }
}

#[test]
fn every_context_var_declares_catalog_membership() {
    // Every `Context` variant, so the reverse check below covers the whole
    // enum. Kept beside `catalog_name`, whose exhaustive match forces a new
    // variant to be handled; this list forces it to also be tested.
    const ALL: &[Context] = &[
        Context::Gate,
        Context::GateOn,
        Context::Age,
        Context::Cr,
        Context::Sr,
        Context::NoteHz,
        Context::Beat,
        Context::BarPhase,
        Context::Tempo,
        Context::Playing,
        Context::FirstSample,
    ];
    for &var in ALL {
        if let Some(name) = catalog_name(var) {
            assert!(
                CONTEXT_CATALOG.iter().any(|(n, _)| *n == name),
                "context var `{name}` missing from CONTEXT_CATALOG"
            );
            assert_eq!(
                context_from_name(name),
                Some(var),
                "resolver mismatch for `{name}`"
            );
        }
    }
    // And no stray catalog entries beyond the declared picker vars.
    let picker_count = ALL.iter().filter(|v| catalog_name(**v).is_some()).count();
    assert_eq!(
        CONTEXT_CATALOG.len(),
        picker_count,
        "CONTEXT_CATALOG has entries not declared in catalog_name"
    );
}

/// `docs/yams.md` keeps a rich prose description per context var that we do
/// not want to collapse into the terse picker labels, so instead of
/// generating the table we guard it: the `### Context` table's names must
/// match [`CONTEXT_CATALOG`] exactly (order included). This is the forcing
/// function that catches the doc drift the TODO called out (a stale `sr`).
#[test]
fn docs_yams_context_table_matches_catalog() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/yams.md");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));

    let section = text
        .split("### Context")
        .nth(1)
        .expect("yams.md must have a `### Context` section");

    // Table body rows look like `| `name` | meaning |`; stop at the next
    // heading. The header/separator rows don't start with "| `".
    let names: Vec<&str> = section
        .lines()
        .take_while(|l| !l.starts_with("### "))
        .filter_map(|l| l.trim().strip_prefix("| `")?.split('`').next())
        .collect();

    let catalog: Vec<&str> = CONTEXT_CATALOG.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        names, catalog,
        "docs/yams.md `### Context` table drifted from CONTEXT_CATALOG"
    );
}

/// Every complete `yams` example of the guide compiles, and those that playback refuses
/// say so. The guide names every function.
#[test]
fn docs_yams_examples_and_functions_are_current() {
    let guide = include_str!("../../assets/yams.md");
    for &(name, _, _) in FUNCTION_CATALOG {
        assert!(
            guide.contains(&format!("{name}(")),
            "yams.md does not name `{name}`"
        );
    }
    let mut complete = 0;
    for example in guide.split("```yams\n").skip(1) {
        let source = example.split("\n```").next().expect("a closing fence");
        // A fragment shows one declaration, or reads a name it does not declare.
        if !source.contains("out") || source.contains("lag(x,") {
            continue;
        }
        complete += 1;
        let note = ["note_pitch", "note_vel", "note_dur", "out.gate"]
            .iter()
            .any(|word| source.contains(word));
        let compiled = if note {
            crate::compile(
                source,
                &crate::CompileOptions {
                    note_event: true,
                    ..Default::default()
                },
            )
        } else {
            let compile = |audio_rate| {
                let options = crate::CompileOptions {
                    audio_rate,
                    control_ports: !audio_rate,
                    ..Default::default()
                };
                crate::compile(source, &options)
            };
            let control = compile(false);
            if control.0.is_some() {
                control
            } else {
                compile(true)
            }
        };
        let (Some(program), _) = compiled else {
            panic!("this example does not compile: {:?}\n{source}", compiled.1);
        };
        if !note {
            let slots = if source.contains("out.right") {
                crate::playback::OutputSlots::STEREO
            } else {
                crate::playback::OutputSlots::ONE
            };
            let mut refused = crate::playback::refused_sources(source, &program.inputs);
            refused.extend(crate::playback::refused_outputs(source, slots));
            let marked = source.contains("Not playable yet");
            assert_eq!(!refused.is_empty(), marked, "{refused:?}\n{source}");
        }
    }
    assert!(
        complete > 12,
        "only {complete} complete examples were found"
    );
}

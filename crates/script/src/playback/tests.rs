use super::*;
use crate::{CompileOptions, compile, symbols::CONTEXT_CATALOG};

fn sources(source: &str) -> Vec<(u32, String)> {
    let options = CompileOptions {
        control_ports: true,
        ..Default::default()
    };
    let (program, diagnostics) = compile(source, &options);
    let program = program.unwrap_or_else(|| panic!("{source}: {diagnostics:?}"));
    refused_sources(source, &program.inputs)
        .into_iter()
        .map(|d| (d.span.start, d.message))
        .collect()
}

#[test]
fn a_refused_source_is_named_at_its_first_use() {
    for &(name, _) in CONTEXT_CATALOG {
        let source = format!("# {name}\nout = {name}");
        let found = sources(&source);
        if matches!(name, "cr" | "sr") {
            assert!(found.is_empty(), "{name}: {found:?}");
        } else {
            let at = u32::try_from(source.rfind(name).unwrap()).unwrap();
            assert_eq!(found.len(), 1, "{name}");
            assert_eq!(found[0].0, at);
            assert!(found[0].1.contains(&format!("`{name}`")), "{found:?}");
        }
    }
    let pulse = sources("out = pulse(4)");
    assert_eq!(pulse[0].0, 6);
    assert!(pulse[0].1.contains("`pulse`"));
    assert!(sources("param depth = 1 [0, 1]\nout = in1 * depth * velocity").is_empty());
}

#[test]
fn outputs_past_the_layout_are_refused_where_they_are_written() {
    let refused = |source, slots| {
        refused_outputs(source, slots)
            .into_iter()
            .map(|d| (d.span.start, d.message))
            .collect::<Vec<_>>()
    };
    assert!(refused("out = 1", OutputSlots::ONE).is_empty());
    assert!(refused("out1 = 1", OutputSlots::ONE).is_empty());
    let found = refused("out1 = 1\nout3 = 1", OutputSlots::ONE);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, 9);
    assert!(found[0].1.contains("`out3`"));
    let stereo = "out.left = 1\nout.right = 1";
    assert_eq!(refused(stereo, OutputSlots::ONE).len(), 1);
    assert!(refused(stereo, OutputSlots::STEREO).is_empty());
    assert!(refused("out.pitch = 1\nout.gate = 1", OutputSlots::NOTE).is_empty());
}

#[test]
fn a_refusal_points_at_the_read_and_not_at_a_module_or_a_unit() {
    for (source, name) in [
        ("src g = clk-1.gate\nout = g + gate", "gate"),
        ("src b = lfo-1.beat\nout = b + pulse(4)", "pulse"),
        ("src g = gate-1.out\nout = g + gate", "gate"),
    ] {
        let options = crate::CompileOptions {
            control_ports: true,
            ..Default::default()
        };
        let (program, diagnostics) = crate::compile(source, &options);
        let program = program.unwrap_or_else(|| panic!("{source}: {diagnostics:?}"));
        let refused = refused_sources(source, &program.inputs);
        assert_eq!(refused.len(), 1, "{source}: {refused:?}");
        let expected = source.rfind(name).unwrap();
        assert_eq!(refused[0].span.start as usize, expected, "{source}");
        assert!(refused[0].message.contains(&format!("`{name}`")));
    }
}

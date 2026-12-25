//! Numbered control ports.
use super::*;

// ---- control-ports dialect (the `Script` module) ----------------------

fn cp_opts() -> CompileOptions {
    CompileOptions {
        control_ports: true,
        ..CompileOptions::default()
    }
}

pub(super) fn compile_cp_ok(src: &str) -> CompiledProgram {
    let (prog, diags) = compile(src, &cp_opts());
    let errs: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errs.is_empty(), "unexpected errors: {errs:?}");
    prog.expect("a compiled control-ports program")
}

pub(super) fn cp_errors(src: &str) -> Vec<String> {
    compile(src, &cp_opts())
        .1
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect()
}

/// Run a compiled control-ports program's `eval_multi`, filling each source
/// register from `fill` (`in1..in4` arrive as `SourceInput::ControlIn`).
fn eval_cp(prog: &CompiledProgram, fill: impl Fn(&SourceInput) -> f32) -> [Option<f32>; 4] {
    let sources: Vec<f32> = prog.inputs.iter().map(&fill).collect();
    let mut regs = RegisterFile::new(0, SEED);
    prog.script
        .eval_multi(&sources, &mut regs, &EvalContext::new(CR))
}

#[test]
fn control_ports_out_emit_store_out_slots() {
    // out1..out4 map to StoreOut(0..3).
    let prog = compile_cp_ok("out1 = 0.1\nout2 = 0.2\nout3 = 0.3\nout4 = 0.4");
    for slot in 0u8..4 {
        assert!(
            prog.script
                .code()
                .iter()
                .any(|op| matches!(op, RegOp::StoreOut { slot: s, .. } if *s == slot)),
            "missing StoreOut({slot})"
        );
    }
}

#[test]
fn control_ports_in_reads_control_in_registers() {
    let prog = compile_cp_ok("out1 = in1 * in2\nout2 = in3 + in4");
    for idx in 0u8..4 {
        assert!(
            prog.inputs.contains(&SourceInput::ControlIn(idx)),
            "missing in{}",
            idx + 1
        );
    }
    // in1=0.5, in2=0.4, in3=0.25, in4=0.1 → out1=0.2, out2=0.35; out3/out4 None.
    let outs = eval_cp(&prog, |inp| match inp {
        SourceInput::ControlIn(0) => 0.5,
        SourceInput::ControlIn(1) => 0.4,
        SourceInput::ControlIn(2) => 0.25,
        SourceInput::ControlIn(3) => 0.1,
        _ => 0.0,
    });
    assert!(outs[0].is_some_and(|v| approx(v, 0.2)));
    assert!(outs[1].is_some_and(|v| approx(v, 0.35)));
    assert_eq!(outs[2], None);
    assert_eq!(outs[3], None);
}

#[test]
fn control_ports_bare_out_is_out1() {
    // A bare `out` yields slot 0 (out1) via the eval_multi fallback.
    let prog = compile_cp_ok("out = velocity * 0.5");
    let outs = eval_cp(&prog, |_| 1.0);
    assert!(outs[0].is_some_and(|v| approx(v, 0.5)));
    assert_eq!(outs[1], None);
    // `out` and `out1` are the same port — writing both is an error.
    assert!(
        cp_errors("out = 1\nout1 = 2")
            .iter()
            .any(|e| e.contains("same port"))
    );
}

#[test]
fn control_ports_one_program_shares_locals_across_outputs() {
    // One program computes a value once and feeds it to several outputs (the
    // in-module chaining the 8-slot rack used to need `scr-1.out1` plumbing for).
    let prog = compile_cp_ok("let p = in1 * 2\nout1 = p\nout2 = p + 1");
    let outs = eval_cp(&prog, |inp| match inp {
        SourceInput::ControlIn(0) => 0.3,
        _ => 0.0,
    });
    assert!(outs[0].is_some_and(|v| approx(v, 0.6)));
    assert!(outs[1].is_some_and(|v| approx(v, 1.6)));
}

#[test]
fn control_ports_numbered_ports_gated_to_the_dialect() {
    // out1/in1 are control-ports-only: rejected in a control-rate `scr` script.
    assert!(
        errors("out1 = 0")
            .iter()
            .any(|e| e.contains("control-ports"))
    );
    assert!(
        errors("out = in1")
            .iter()
            .any(|e| e.contains("note-event or control-ports"))
    );
    // Conversely, audio channels / note fields are rejected in control-ports.
    assert!(
        cp_errors("out.left = 0")
            .iter()
            .any(|e| e.contains("audio-rate"))
    );
}

#[test]
fn control_ports_reject_past_the_ceiling() {
    assert!(
        cp_errors("out5 = 0")
            .iter()
            .any(|e| e.contains("max 4 CV outputs"))
    );
    assert!(
        cp_errors("out = in5")
            .iter()
            .any(|e| e.contains("max 4 CV inputs"))
    );
}

#[test]
fn control_ports_port_names_are_reserved_only_in_this_dialect() {
    // in1..in4 / out1..out4 cannot be shadowed in a control-ports script…
    assert!(
        cp_errors("let in1 = 1\nout = in1")
            .iter()
            .any(|e| e.contains("shadow"))
    );
    assert!(
        cp_errors("let out1 = 1\nout = 0")
            .iter()
            .any(|e| e.contains("shadow"))
    );
    // …but `in1` stays an ordinary bindable local in a control-rate `scr` script.
    assert!(errors("let in1 = 1\nout = in1").is_empty());
}

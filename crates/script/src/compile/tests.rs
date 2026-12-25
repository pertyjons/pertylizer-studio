use super::*;
use crate::eval::{EvalContext, NoteOutputs, RegisterFile};

mod arrays;
mod audio;
use audio::*;
mod control_ports;
use control_ports::*;
mod note_events;
mod params;
mod state;
mod stateful;

const CR: f32 = 750.0;
const SEED: u64 = 0x5EED;

fn compile_ok(src: &str) -> CompiledProgram {
    let (prog, diags) = compile(src, &CompileOptions::default());
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    prog.expect("a compiled program")
}

fn errors(src: &str) -> Vec<String> {
    let (_prog, diags) = compile(src, &CompileOptions::default());
    diags
        .into_iter()
        .filter(Diagnostic::is_error)
        .map(|d| d.message)
        .collect()
}

/// Evaluate a program, filling each source via `fill`.
fn eval(prog: &CompiledProgram, fill: impl Fn(&SourceInput) -> f32) -> f32 {
    let sources: Vec<f32> = prog.inputs.iter().map(fill).collect();
    let mut regs = RegisterFile::new(0, SEED);
    prog.script.eval(&sources, &mut regs, &EvalContext::new(CR))
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn constant_expression_folds() {
    let prog = compile_ok("out = 1 + 2 * 3");
    assert!(prog.inputs.is_empty());
    // Fully folded → 1 logical instruction, 0 register ops (direct pre-loaded constant).
    assert_eq!(prog.script.admission().logical_instructions, 1);
    assert!(prog.script.code().is_empty());
    assert!(approx(eval(&prog, |_| 0.0), 7.0));
}

#[test]
fn macro_source_is_read() {
    let prog = compile_ok("out = velocity * 0.6");
    assert_eq!(prog.inputs, vec![SourceInput::Macro(Macro::Velocity)]);
    assert!(approx(eval(&prog, |_| 0.5), 0.3));
}

#[test]
fn transport_context_vars_compile_and_eval() {
    // The Phase-1 transport sources are context vars: they compile to
    // `Context` inputs and the VM reads them straight from the source slice.
    let prog = compile_ok("out = sin(beat * tau) * playing");
    assert!(prog.inputs.contains(&SourceInput::Context(Context::Beat)));
    assert!(
        prog.inputs
            .contains(&SourceInput::Context(Context::Playing))
    );

    // beat = 0.25 → sin(tau/4) = 1; playing = 1 → out = 1.
    let out = eval(&prog, |inp| match inp {
        SourceInput::Context(Context::Beat) => 0.25,
        SourceInput::Context(Context::Playing) => 1.0,
        _ => 0.0,
    });
    assert!(approx(out, 1.0));
    // playing = 0 mutes regardless of beat.
    let muted = eval(&prog, |inp| match inp {
        SourceInput::Context(Context::Beat) => 0.25,
        _ => 0.0,
    });
    assert!(approx(muted, 0.0));
}

#[test]
fn transport_context_names_are_reserved() {
    // Predefined context vars cannot be shadowed by a `src` binding.
    for name in ["beat", "bar_phase", "tempo", "playing"] {
        let errs = errors(&format!("src {name} = lfo-1.out\nout = {name}"));
        assert!(
            !errs.is_empty(),
            "binding reserved context var `{name}` must be a compile error"
        );
    }
}

#[test]
fn the_demo_program() {
    let prog = compile_ok("src lfo = lfo-1.out\nout = lfo * 0.45 + velocity * 0.6");
    let out = eval(&prog, |inp| match inp {
        SourceInput::Module {
            module,
            instance,
            member,
        } if module == "lfo" && *instance == 1 && member == "out" => 1.0,
        SourceInput::Macro(Macro::Velocity) => 1.0,
        _ => 0.0,
    });
    assert!(approx(out, 1.05));
}

#[test]
fn cross_source_multiply() {
    let prog = compile_ok("src lfo = lfo-1.out\nout = lfo * velocity");
    let out = eval(&prog, |inp| match inp {
        SourceInput::Module { .. } => 0.8,
        SourceInput::Macro(_) => 0.5,
        SourceInput::Context(_)
        | SourceInput::AudioIn(_)
        | SourceInput::NoteField(_)
        | SourceInput::NoteInput(_)
        | SourceInput::ControlIn(_)
        | SourceInput::LocalParam(_) => 0.0,
    });
    assert!(approx(out, 0.4));
}

#[test]
fn ternary_is_eager_and_selects() {
    let prog = compile_ok("out = velocity > 0.8 ? 1 : 0");
    assert!(approx(eval(&prog, |_| 0.9), 1.0));
    assert!(approx(eval(&prog, |_| 0.5), 0.0));
}

#[test]
fn local_resolves_before_use() {
    let prog = compile_ok("let depth = lerp(0.2, 1.0, velocity)\nout = depth");
    assert!(approx(eval(&prog, |_| 0.5), 0.6));
}

#[test]
fn host_const_prop_and_local_slot_reuse_are_bit_exact_with_unoptimized() {
    let programs = [
        // Pure constant propagation + signed zero preservation.
        "let unused = 0\nlet z = -0\nlet k = 2 * pi\nout = atan2(z, -1) + sin(velocity * k)",
        // `len(arr)` folded inside compound expressions.
        "arr t = [0.1, 0.2, 0.3, 0.4]\nlet span = len(t) - 1\nlet scale = 1 / len(t)\nout = table_lin(t, velocity * span) + scale",
        // Sequential non-overlapping locals reuse physical slot 0.
        "let a = velocity * 2\nlet b = a + 0.5\nlet c = b * b\nlet d = c - 0.1\nout = d",
        // Unused stateful local keeps its eager PRNG/phasor side effect.
        "let drop_rng = rand()\nlet keep = rand()\nout = keep + velocity",
        // Constant `let` passed to `pulse` must not turn a previously accepted dynamic pulse into an error.
        "let d = 1\nout = pulse(d)",
    ];
    for src in programs {
        let opts = CompileOptions::default();
        let (opt, d_opt) = compile(src, &opts);
        let (unopt, d_unopt) = compile_unoptimized(src, &opts, false);
        assert_eq!(d_opt, d_unopt, "diagnostics diverged for `{src}`");
        let opt = opt.expect("opt compiled");
        let unopt = unopt.expect("unopt compiled");
        let mut r_opt = RegisterFile::new(0, 99);
        let mut r_unopt = RegisterFile::new(0, 99);
        let ctx = EvalContext::new(CR);
        for step in 0..8 {
            let fill = |inp: &SourceInput| match inp {
                SourceInput::Macro(Macro::Velocity) => 0.1 * step as f32,
                SourceInput::Context(Context::Beat) => step as f32 * 0.5,
                SourceInput::Context(Context::Cr) => CR,
                _ => 0.0,
            };
            let s_opt: Vec<f32> = opt.inputs.iter().map(fill).collect();
            let s_unopt: Vec<f32> = unopt.inputs.iter().map(fill).collect();
            let v_opt = opt.script.eval(&s_opt, &mut r_opt, &ctx);
            let v_unopt = unopt.script.eval(&s_unopt, &mut r_unopt, &ctx);
            assert_eq!(
                v_opt.to_bits(),
                v_unopt.to_bits(),
                "bit mismatch at step {step} for `{src}`: opt={v_opt} unopt={v_unopt}"
            );
        }
    }
    // Verify physical scratch compaction and dead-temp register reuse:
    // 4 sequential locals only need <= 1 logical local slot and minimal registers.
    let (compact, _) = compile(
        "let a = velocity * 2\nlet b = a + 0.5\nlet c = b * b\nlet d = c - 0.1\nout = d",
        &CompileOptions::default(),
    );
    let compact = compact.unwrap().script;
    assert!(
        compact.admission().logical_locals <= 2,
        "expected compacted local slots <= 2, got {}",
        compact.admission().logical_locals
    );
    assert!(
        compact.reg_count() <= 7,
        "expected dead-temp register recycling (<= 7 regs), got {}",
        compact.reg_count()
    );
}

#[test]
fn shadowing_a_builtin_is_an_error() {
    assert!(
        errors("let sin = 2\nout = sin")
            .iter()
            .any(|e| e.contains("shadow"))
    );
    assert!(
        errors("src velocity = lfo-1.out\nout = 0")
            .iter()
            .any(|e| e.contains("shadow"))
    );
}

#[test]
fn unknown_identifier_and_function() {
    assert!(
        errors("out = foo")
            .iter()
            .any(|e| e.contains("unknown identifier"))
    );
    assert!(
        errors("out = bogus(1)")
            .iter()
            .any(|e| e.contains("unknown function"))
    );
}

#[test]
fn cr_and_sr_are_distinct_context_vars() {
    // `cr` is the control rate (`sample_rate / block_size`); `sr` is the audio
    // sample rate. Both resolve, to *different* source registers, so a script
    // can read either without one aliasing the other.
    compile_ok("out = cr");
    let prog = compile_ok("out = sr");
    assert_eq!(
        prog.inputs,
        vec![SourceInput::Context(Context::Sr)],
        "`sr` resolves to the audio sample-rate context var"
    );
    // Reading `sr` must pick up the Sr fill, not the Cr fill.
    let out = eval(&prog, |inp| match inp {
        SourceInput::Context(Context::Sr) => 48_000.0,
        SourceInput::Context(Context::Cr) => 750.0,
        _ => 0.0,
    });
    assert!(approx(out, 48_000.0), "`sr` read the wrong register: {out}");
}

#[test]
fn note_hz_resolves_to_the_voice_frequency_var() {
    // `note_hz` is the voice's playing frequency; it must resolve to its own
    // context register, distinct from the raw `note` macro.
    let prog = compile_ok("out = note_hz");
    assert_eq!(prog.inputs, vec![SourceInput::Context(Context::NoteHz)]);
    let out = eval(&prog, |inp| match inp {
        SourceInput::Context(Context::NoteHz) => 220.0,
        SourceInput::Macro(Macro::Note) => 57.0,
        _ => 0.0,
    });
    assert!(approx(out, 220.0), "`note_hz` read the wrong source: {out}");
}

#[test]
fn arity_errors() {
    assert!(
        errors("out = clamp(1, 2)")
            .iter()
            .any(|e| e.contains("arguments"))
    );
    assert!(
        errors("out = rand(5)")
            .iter()
            .any(|e| e.contains("arguments"))
    );
}

#[test]
fn unipolar_bipolar_fold_and_eval() {
    // Both are stateless builtins, so a constant argument folds.
    assert!(approx(
        eval(&compile_ok("out = unipolar(-1)"), |_| 0.0),
        0.0
    ));
    assert!(approx(eval(&compile_ok("out = unipolar(1)"), |_| 0.0), 1.0));
    assert!(approx(eval(&compile_ok("out = bipolar(0)"), |_| 0.0), -1.0));
    assert!(approx(eval(&compile_ok("out = bipolar(1)"), |_| 0.0), 1.0));
    // unipolar(bipolar(x)) is the identity.
    let prog = compile_ok("out = unipolar(bipolar(velocity))");
    assert!(approx(eval(&prog, |_| 0.7), 0.7));
}

#[test]
fn new_v2_dsp_builtins_fold_eval_and_enforce_dialect_gates() {
    // mod, wrap, fold, ftom, dbtoa, atodb (both constant-folded and runtime).
    assert!(approx(
        eval(&compile_ok("out = mod(-0.25, 1)"), |_| 0.0),
        0.75
    ));
    assert!(approx(eval(&compile_ok("out = mod(5, 0)"), |_| 0.0), 0.0));
    assert!(approx(eval(&compile_ok("out = mod(5, -2)"), |_| 0.0), 0.0));
    assert!(approx(
        eval(&compile_ok("out = wrap(1.25, -1, 1)"), |_| 0.0),
        -0.75
    ));
    assert!(approx(
        eval(&compile_ok("out = wrap(5, 2, 1)"), |_| 0.0),
        2.0
    ));
    assert!(approx(
        eval(&compile_ok("out = fold(1.2, -1, 1)"), |_| 0.0),
        0.8
    ));
    assert!(approx(
        eval(&compile_ok("out = fold(-1.2, -1, 1)"), |_| 0.0),
        -0.8
    ));
    assert!(approx(eval(&compile_ok("out = ftom(440)"), |_| 0.0), 69.0));
    assert!(approx(eval(&compile_ok("out = ftom(0)"), |_| 0.0), 0.0));
    assert!(approx(eval(&compile_ok("out = dbtoa(0)"), |_| 0.0), 1.0));
    assert!(approx(eval(&compile_ok("out = dbtoa(20)"), |_| 0.0), 10.0));
    assert!(approx(eval(&compile_ok("out = atodb(1)"), |_| 0.0), 0.0));
    assert!(approx(eval(&compile_ok("out = atodb(10)"), |_| 0.0), 20.0));
    assert!(approx(eval(&compile_ok("out = atodb(0)"), |_| 0.0), -120.0));
    assert!(approx(
        eval(&compile_ok("out = atodb(-5)"), |_| 0.0),
        -120.0
    ));

    // table_wrap interpolates periodically including last -> first.
    let tw = compile_ok("arr w = [0, 1, 2, 3]\nout = table_wrap(w, velocity)");
    assert!(approx(eval(&tw, |_| 3.5), 1.5)); // midpoint of 3 and 0
    assert!(approx(eval(&tw, |_| -0.5), 1.5)); // wraps to 3.5
    assert!(approx(eval(&tw, |_| 4.0), 0.0));

    // z1 / prev return previous sample and are rejected in note_event.
    let z = compile_ok("out = z1(velocity) + prev(velocity)");
    let mut r = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(z.script.eval(&[0.5], &mut r, &ctx), 0.0));
    assert!(approx(z.script.eval(&[0.25], &mut r, &ctx), 1.0));
    assert!(approx(z.script.eval(&[0.0], &mut r, &ctx), 0.5));
    let note_opts = CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    };
    assert!(compile("out.vel = z1(note_vel)", &note_opts).0.is_none());

    // dc_block is audio-rate only and removes a constant DC offset.
    assert!(
        errors("out = dc_block(velocity)")
            .iter()
            .any(|e| e.contains("audio-rate"))
    );
    let audio_opts = CompileOptions {
        audio_rate: true,
        control_rate: 48_000.0,
        ..CompileOptions::default()
    };
    let (dc_gen, d1) = compile("out = dc_block(in)", &audio_opts);
    assert!(d1.is_empty(), "{d1:?}");
    let (dc_rb, _, d2) = compile_rate_bound_audio_with_ast("out = dc_block(in)", 48_000.0);
    assert!(d2.is_empty(), "{d2:?}");
    let dc_gen = dc_gen.unwrap();
    let dc_rb = dc_rb.unwrap();
    let mut r1 = RegisterFile::new(0, SEED);
    let mut r2 = RegisterFile::new(0, SEED);
    let actx = EvalContext::audio(48_000.0);
    let mut last1 = 1.0;
    let mut last2 = 1.0;
    for _ in 0..4800 {
        last1 = dc_gen.script.eval(&[1.0], &mut r1, &actx);
        last2 = dc_rb.script.eval(&[1.0], &mut r2, &actx);
    }
    assert!(last1.abs() < 0.01, "dc_block should decay DC: {last1}");
    assert!(
        (last1 - last2).abs() < 1e-6,
        "generic vs fixed dc_block drift: {last1} vs {last2}"
    );
}

#[test]
fn nesting_cap_is_enforced() {
    let body = vec!["velocity"; 40].join(" + ");
    let src = format!("out = {body}");
    assert!(errors(&src).iter().any(|e| e.contains("nesting too deep")));
}

#[test]
fn indexing_a_scalar_is_an_error() {
    assert!(
        errors("let x = 1\nout = x[0]")
            .iter()
            .any(|e| e.contains("not an array"))
    );
}

#[test]
fn duplicate_name_is_an_error() {
    assert!(
        errors("let x = 1\nlet x = 2\nout = x")
            .iter()
            .any(|e| e.contains("duplicate"))
    );
}

#[test]
fn tanh_folds_and_evaluates() {
    // Stateless builtin: a constant argument folds at compile time.
    assert!(approx(eval(&compile_ok("out = tanh(0)"), |_| 0.0), 0.0));
    // Dynamic argument evaluates at runtime: tanh(velocity).
    let prog = compile_ok("out = tanh(velocity)");
    assert!(approx(eval(&prog, |_| 1.0), 1.0_f32.tanh()));
    // `tanh` is reserved (cannot be shadowed).
    assert!(
        errors("let tanh = 1\nout = 0")
            .iter()
            .any(|e| e.contains("shadow"))
    );
}

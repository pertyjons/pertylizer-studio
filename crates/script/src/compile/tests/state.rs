//! State cells and delay lines.
use super::*;

#[test]
fn state_cap_is_enforced() {
    // 17 accum() calls → 17 state cells > MAX_STATE (16).
    let body = (0..17)
        .map(|_| "accum(velocity)")
        .collect::<Vec<_>>()
        .join(" + ");
    let src = format!("out = {body}");
    assert!(errors(&src).iter().any(|e| e.contains("too much state")));
}

// ---- Phase 4 step 2a: `state` cells, assignment, `tanh` ---------------

/// Evaluate a program over `n` blocks, filling sources via `fill` each block,
/// against a single persistent `RegisterFile` — so state carries across blocks.
fn eval_n(prog: &CompiledProgram, fill: impl Fn(&SourceInput) -> f32, n: usize) -> f32 {
    let sources: Vec<f32> = prog.inputs.iter().map(&fill).collect();
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    let mut last = 0.0;
    for _ in 0..n {
        last = prog.script.eval(&sources, &mut regs, &ctx);
    }
    last
}

#[test]
fn state_cell_is_a_manual_accumulator() {
    // `state s` declares one cell; `s = s + velocity` accumulates across blocks.
    let prog = compile_ok("state s = 0\ns = s + velocity\nout = s");
    assert_eq!(prog.script.state_count(), 1);
    // velocity = 0.5 each block → 0.5, 1.0, 1.5 after three blocks.
    assert!(approx(eval_n(&prog, |_| 0.5, 3), 1.5));
}

#[test]
fn state_read_returns_prior_value_until_assignment() {
    // Reading `s` before its assignment in the same block sees last block's
    // value (the IIR ordering guarantee): let prev = s; s = velocity; out = prev.
    let prog = compile_ok("state s = 0\nlet prev = s\ns = velocity\nout = prev");
    // Block 1: prev = 0 (cold). Block 2: prev = velocity from block 1.
    let sources: Vec<f32> = prog.inputs.iter().map(|_| 0.7).collect();
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(prog.script.eval(&sources, &mut regs, &ctx), 0.0));
    assert!(approx(prog.script.eval(&sources, &mut regs, &ctx), 0.7));
}

#[test]
fn state_is_stack_neutral_and_chains() {
    // Two state cells updated in sequence; the program must stay balanced.
    let prog = compile_ok("state a = 0\nstate b = 0\na = a + 1\nb = b + a\nout = b");
    assert_eq!(prog.script.state_count(), 2);
    // a: 1,2,3 ; b: 1,3,6.
    assert!(approx(eval_n(&prog, |_| 0.0, 3), 6.0));
}

#[test]
fn assigning_a_non_state_is_an_error() {
    assert!(
        errors("let x = 1\nx = 2\nout = x")
            .iter()
            .any(|e| e.contains("not a `state` cell"))
    );
    assert!(
        errors("s = 1\nout = 0")
            .iter()
            .any(|e| e.contains("undeclared"))
    );
    assert!(
        errors("velocity = 1\nout = 0")
            .iter()
            .any(|e| e.contains("built-in"))
    );
}

#[test]
fn state_keyword_and_nonzero_init_work_cleanly() {
    // `state` is a keyword, so it cannot be used as a `let` name at all (a
    // parse error — stronger than the reserved-identifier shadow check).
    assert!(!errors("let state = 1\nout = state").is_empty());
    // Finite non-zero constant initializers are supported and restored on reset_for.
    let prog = compile_ok("state s = 2.5 * 2\ns = s + 1\nout = s");
    assert_eq!(prog.script.state_inits()[0], 5.0);
    let mut regs = RegisterFile::new_for(&prog.script, 0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(prog.script.eval(&[], &mut regs, &ctx), 6.0));
    assert!(approx(prog.script.eval(&[], &mut regs, &ctx), 7.0));
    regs.reset_for(&prog.script, 0, SEED);
    assert!(approx(prog.script.eval(&[], &mut regs, &ctx), 6.0));
    // Non-constant and non-finite initializers are rejected.
    assert!(
        errors("state s = velocity\nout = s")
            .iter()
            .any(|e| e.contains("must be a constant"))
    );
    assert!(
        errors("state s = 1e38 * 10\nout = s")
            .iter()
            .any(|e| e.contains("finite"))
    );
}

#[test]
fn delay_lines_causal_interpolation_reset_and_validation() {
    let src = "delay d[4]\nlet y = delay_read(d, 1)\ndelay_write(d, in)\nout = y\n";
    let prog = compile_audio_ok(src);
    assert_eq!(prog.script.delay_count(), 1);
    assert_eq!(prog.script.total_delay_samples(), 4);
    let mut regs = RegisterFile::new_for(&prog.script, 0, SEED);
    let mut history = vec![0.0f32; 4];
    let mut ws = crate::EvalWorkspace::new();
    let dt = 1.0 / 48_000.0;
    // Sample 0: tap 1 reads 0.0 (unwritten), writes 1.0.
    assert_eq!(
        prog.script
            .eval_audio_sample_with_history(&[1.0], &mut regs, dt, true, &mut history, &mut ws)
            .0,
        0.0
    );
    // Sample 1: tap 1 reads 1.0 (previous sample), writes 2.0.
    assert_eq!(
        prog.script
            .eval_audio_sample_with_history(&[2.0], &mut regs, dt, true, &mut history, &mut ws)
            .0,
        1.0
    );
    // Sample 2: tap 1 reads 2.0, writes 3.0.
    assert_eq!(
        prog.script
            .eval_audio_sample_with_history(&[3.0], &mut regs, dt, true, &mut history, &mut ws)
            .0,
        2.0
    );
    // O(1) logical reset without zeroing `history` buffer!
    regs.reset_for(&prog.script, 0, SEED);
    assert_eq!(
        prog.script
            .eval_audio_sample_with_history(&[9.0], &mut regs, dt, true, &mut history, &mut ws)
            .0,
        0.0
    );
    assert_eq!(
        prog.script
            .eval_audio_sample_with_history(&[0.0], &mut regs, dt, true, &mut history, &mut ws)
            .0,
        9.0
    );

    // Fractional tap interpolation (tap = 1.5 averages sample t-1 and t-2).
    let frac_prog =
        compile_audio_ok("delay d[4]\nlet y = delay_read(d, 1.5)\ndelay_write(d, in)\nout = y");
    let mut r2 = RegisterFile::new_for(&frac_prog.script, 0, SEED);
    let mut h2 = vec![0.0f32; 4];
    let _ = frac_prog.script.eval_audio_sample_with_history(
        &[10.0],
        &mut r2,
        dt,
        true,
        &mut h2,
        &mut ws,
    );
    let _ = frac_prog.script.eval_audio_sample_with_history(
        &[20.0],
        &mut r2,
        dt,
        true,
        &mut h2,
        &mut ws,
    );
    let interp = frac_prog
        .script
        .eval_audio_sample_with_history(&[0.0], &mut r2, dt, true, &mut h2, &mut ws)
        .0;
    assert!(approx(interp, 15.0));

    // Validation: non-audio rejected, unwritten rejected, duplicate write rejected, cap enforced.
    assert!(
        errors("delay d[4]\nout = 0")
            .iter()
            .any(|e| e.contains("audio-rate"))
    );
    let audio_opts = CompileOptions {
        audio_rate: true,
        control_rate: 48_000.0,
        ..CompileOptions::default()
    };
    assert!(
        compile("delay d[4]\nout = delay_read(d, 1)", &audio_opts)
            .1
            .iter()
            .any(|d| d.message.contains("never written"))
    );
    assert!(
        compile(
            "delay d[4]\ndelay_write(d, in)\ndelay_write(d, in)\nout = delay_read(d, 1)",
            &audio_opts
        )
        .1
        .iter()
        .any(|d| d.message.contains("once per sample"))
    );
    assert!(
        compile(
            "delay d[20000]\ndelay_write(d, in)\nout = delay_read(d, 1)",
            &audio_opts
        )
        .1
        .iter()
        .any(|d| d.message.contains("positive integer constant"))
    );
    // Formatter round-trips delay declarations and delay_write statements.
    let formatted = crate::fmt::format(src).unwrap();
    assert_eq!(
        formatted,
        "delay d[4]\n\nlet y = delay_read(d, 1)\ndelay_write(d, in)\n\nout = y\n"
    );
    assert_eq!(crate::fmt::format(&formatted).unwrap(), formatted);
}

#[test]
fn state_counts_against_the_cap() {
    // 16 state cells is exactly MAX_STATE; a 17th overflows.
    let ok = (0..16)
        .map(|i| format!("state s{i} = 0"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        compile(&format!("{ok}\nout = s0"), &CompileOptions::default())
            .0
            .is_some()
    );
    let over = (0..17)
        .map(|i| format!("state s{i} = 0"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        errors(&format!("{over}\nout = s0"))
            .iter()
            .any(|e| e.contains("too much state"))
    );
}

#[test]
fn delay_contextual_syntax_preserves_module_addresses_and_eval_block_history() {
    use crate::eval::{
        AudioBindings, AudioBlockInputs, AudioBlockOutputs, AudioBlockState, NoteFrequencyRange,
        ScriptRegister,
    };
    use crate::storage::AudioBlockError;

    // `delay` remains usable as a module address (`delay-1.out`) and variable name.
    let addr_prog = compile_ok("src d = delay-1.out\nout = d");
    assert_eq!(
        addr_prog.inputs,
        vec![SourceInput::Module {
            module: "delay".to_owned(),
            instance: 1,
            member: "out".to_owned(),
        }]
    );
    let var_prog = compile_ok("let delay = 0.75\nout = delay");
    assert!(approx(eval(&var_prog, |_| 0.0), 0.75));

    // Large-magnitude Euclidean remainder, wrap, fold (including nonzero `lo`), and table_wrap remain exact.
    let big = 2.0_f32.powi(60); // 2^60 ≡ 1 (mod 3), 2^60 ≡ 4 (mod 6)
    let p_mod = compile_ok("out = mod(velocity, 3)");
    assert_eq!(eval(&p_mod, |_| big), 1.0);
    let p_wrap = compile_ok("out = wrap(velocity, 0, 3)");
    assert_eq!(eval(&p_wrap, |_| big), 1.0);
    let p_wrap_nz = compile_ok("out = wrap(velocity, 1, 4)");
    assert_eq!(eval(&p_wrap_nz, |_| big), 1.0);
    let p_fold = compile_ok("out = fold(velocity, 0, 3)");
    assert_eq!(eval(&p_fold, |_| big), 2.0); // 2^60 mod 6 = 4 -> 3 - (4 - 3) = 2
    let p_fold_nz = compile_ok("out = fold(velocity, 1, 4)");
    assert_eq!(eval(&p_fold_nz, |_| big), 4.0); // (2^60 - 1) mod 6 = 3 -> 1 + 3 = 4
    let p_wrap_big_hi = compile_ok("out = wrap(-1, -2, velocity)");
    assert_eq!(eval(&p_wrap_big_hi, |_| big), -1.0);
    let p_fold_big_hi = compile_ok("out = fold(-1, -2, velocity)");
    assert_eq!(eval(&p_fold_big_hi, |_| big), -1.0);
    let p_tw = compile_ok("arr t = [10, 20, 30]\nout = table_wrap(t, velocity)");
    assert_eq!(eval(&p_tw, |_| big), 20.0); // 2^60 mod 3 = 1 -> t[1] = 20

    // Public `eval_block` rejects delay-bearing scripts without history,
    // while `eval_block_with_history` preserves delay history across blocks.
    let prog =
        compile_audio_ok("delay d[4]\nlet tap = delay_read(d, 1)\ndelay_write(d, in)\nout = tap");
    let bindings = AudioBindings {
        in_left: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let mut sources = vec![0.0; prog.inputs.len()];
    let mut regs = RegisterFile::new_for(&prog.script, 0, SEED);
    let mut l = vec![0.0; 2];
    let mut r = vec![0.0; 2];
    let inputs0 = AudioBlockInputs {
        in_left: &[1.0, 2.0],
        in_right: &[1.0, 2.0],
        note_hz: NoteFrequencyRange::default(),
        first_block: true,
    };
    let mut outputs = AudioBlockOutputs {
        left: &mut l,
        right: &mut r,
    };
    assert_eq!(
        prog.script.eval_block(
            &mut sources,
            &bindings,
            &inputs0,
            &mut outputs,
            &mut regs,
            &EvalContext::audio(48_000.0),
        ),
        Err(AudioBlockError::InsufficientDelayHistory {
            required: 4,
            provided: 0,
        })
    );

    let mut history = vec![0.0_f32; prog.script.total_delay_samples()];
    let mut state = AudioBlockState {
        regs: &mut regs,
        history: &mut history,
    };
    prog.script
        .eval_block_with_history(
            &mut sources,
            &bindings,
            &inputs0,
            &mut outputs,
            &mut state,
            &EvalContext::audio(48_000.0),
        )
        .unwrap();
    assert_eq!(outputs.left, &[0.0, 1.0]);
    assert_eq!(outputs.right, &[0.0, 1.0]);

    // Second block observes sample 2.0 committed at the end of block 0!
    let inputs1 = AudioBlockInputs {
        in_left: &[3.0, 4.0],
        in_right: &[3.0, 4.0],
        note_hz: NoteFrequencyRange::default(),
        first_block: false,
    };
    prog.script
        .eval_block_with_history(
            &mut sources,
            &bindings,
            &inputs1,
            &mut outputs,
            &mut state,
            &EvalContext::audio(48_000.0),
        )
        .unwrap();
    assert_eq!(l, vec![2.0, 3.0]);
    assert_eq!(r, vec![2.0, 3.0]);
}

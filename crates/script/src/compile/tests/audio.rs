//! Audio sources, outputs and rate-bound programs.
use super::*;

#[test]
fn rate_bound_audio_lag_matches_generic_audio_bit_for_bit_across_oversampling() {
    for rate in [48_000.0_f32, 96_000.0_f32, 192_000.0_f32] {
        let src = "out = smooth(in, 5ms)";
        let (bound, _, d1) = compile_rate_bound_audio_with_ast(src, rate);
        assert!(d1.is_empty(), "{d1:?}");
        let bound = bound.unwrap();
        let (generic, d2) = compile(
            src,
            &CompileOptions {
                audio_rate: true,
                control_rate: rate,
                ..CompileOptions::default()
            },
        );
        assert!(d2.is_empty(), "{d2:?}");
        let generic = generic.unwrap();

        // Rate-bound version eliminates `Context::Sr` and shrinks bytecode.
        assert!(
            !bound.inputs.contains(&SourceInput::Context(Context::Sr)),
            "rate-bound smooth should not require Sr source"
        );
        assert!(bound.script.code().len() < generic.script.code().len());

        // Bit-identical sample outputs across a block.
        let mut r_b = RegisterFile::new(0, 1);
        let mut r_g = RegisterFile::new(0, 1);
        let ctx = EvalContext::audio(rate);
        for i in 0..64 {
            let sample = (i as f32 * 0.1).sin();
            let sb: Vec<f32> = bound
                .inputs
                .iter()
                .map(|inp| match inp {
                    SourceInput::AudioIn(_) => sample,
                    SourceInput::Context(Context::Sr) => rate,
                    _ => 0.0,
                })
                .collect();
            let sg: Vec<f32> = generic
                .inputs
                .iter()
                .map(|inp| match inp {
                    SourceInput::AudioIn(_) => sample,
                    SourceInput::Context(Context::Sr) => rate,
                    _ => 0.0,
                })
                .collect();
            let vb = bound.script.eval(&sb, &mut r_b, &ctx);
            let vg = generic.script.eval(&sg, &mut r_g, &ctx);
            assert_eq!(
                vb.to_bits(),
                vg.to_bits(),
                "rate={rate} sample={i}: bound={vb} generic={vg}"
            );
        }

        // If the script independently reads `sr`, `Context::Sr` is preserved.
        let (with_sr, _, d3) =
            compile_rate_bound_audio_with_ast("out = smooth(in, 5ms) + (1 / sr)", rate);
        assert!(d3.is_empty(), "{d3:?}");
        assert!(
            with_sr
                .unwrap()
                .inputs
                .contains(&SourceInput::Context(Context::Sr)),
            "explicit `sr` read must remain in inputs"
        );

        // Propagated constant local time (`let t = 0.000106; out = lag(in, t)`)
        // must preserve the dynamic `-1 / (t * sr)` arithmetic order bit-for-bit.
        let local_src = "let t = 0.000106\nout = lag(in, t)";
        let (opt_local, _, dl1) = compile_rate_bound_audio_with_ast(local_src, rate);
        assert!(dl1.is_empty(), "{dl1:?}");
        let opt_local = opt_local.unwrap();
        let (unopt_local, dl2) = compile_unoptimized(
            local_src,
            &CompileOptions {
                audio_rate: true,
                control_rate: rate,
                ..CompileOptions::default()
            },
            false,
        );
        assert!(dl2.is_empty(), "{dl2:?}");
        let unopt_local = unopt_local.unwrap();
        let mut r_ol = RegisterFile::new(0, 1);
        let mut r_ul = RegisterFile::new(0, 1);
        for i in 0..64 {
            let sample = (i as f32 * 0.1).sin();
            let s_ol: Vec<f32> = opt_local
                .inputs
                .iter()
                .map(|inp| match inp {
                    SourceInput::AudioIn(_) => sample,
                    SourceInput::Context(Context::Sr) => rate,
                    _ => 0.0,
                })
                .collect();
            let s_ul: Vec<f32> = unopt_local
                .inputs
                .iter()
                .map(|inp| match inp {
                    SourceInput::AudioIn(_) => sample,
                    SourceInput::Context(Context::Sr) => rate,
                    _ => 0.0,
                })
                .collect();
            let v_ol = opt_local.script.eval(&s_ol, &mut r_ol, &ctx);
            let v_ul = unopt_local.script.eval(&s_ul, &mut r_ul, &ctx);
            assert_eq!(
                v_ol.to_bits(),
                v_ul.to_bits(),
                "local-propagated lag mismatch at rate={rate} sample={i}: opt={v_ol} unopt={v_ul}"
            );
        }
    }
}

// ---- Phase 4 step 2b: audio-rate grammar ------------------------------

fn audio_opts() -> CompileOptions {
    CompileOptions {
        audio_rate: true,
        ..CompileOptions::default()
    }
}

pub(super) fn compile_audio_ok(src: &str) -> CompiledProgram {
    let (prog, diags) = compile(src, &audio_opts());
    let errs: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errs.is_empty(), "unexpected errors: {errs:?}");
    prog.expect("a compiled audio program")
}

fn audio_errors(src: &str) -> Vec<String> {
    compile(src, &audio_opts())
        .1
        .into_iter()
        .filter(Diagnostic::is_error)
        .map(|d| d.message)
        .collect()
}

#[test]
fn audio_sources_are_gated_behind_audio_rate() {
    // In a control-rate script the audio identifiers are reserved-but-unusable.
    for name in ["in", "in_l", "in_r"] {
        assert!(
            errors(&format!("out = {name}"))
                .iter()
                .any(|e| e.contains("audio-rate")),
            "`{name}` should be control-rate-rejected"
        );
    }
    assert!(
        errors("out = first_sample")
            .iter()
            .any(|e| e.contains("audio-rate"))
    );
    // At audio rate they compile to the right source kinds.
    let prog = compile_audio_ok("out = in_l + in_r * first_sample");
    assert!(
        prog.inputs
            .contains(&SourceInput::AudioIn(AudioInputChannel::Left))
    );
    assert!(
        prog.inputs
            .contains(&SourceInput::AudioIn(AudioInputChannel::Right))
    );
    assert!(
        prog.inputs
            .contains(&SourceInput::Context(Context::FirstSample))
    );
    // `in` aliases the left channel.
    let mono = compile_audio_ok("out = in");
    assert!(
        mono.inputs
            .contains(&SourceInput::AudioIn(AudioInputChannel::Left))
    );
}

#[test]
fn multi_out_is_gated_and_emits_store_audio_out() {
    // Control-rate rejects channel outputs.
    assert!(
        errors("out.left = velocity")
            .iter()
            .any(|e| e.contains("audio-rate"))
    );
    // Audio-rate emits StoreOut(0) and StoreOut(1).
    let prog = compile_audio_ok("out.left = in_l\nout.right = in_r");
    assert!(
        prog.script
            .code()
            .iter()
            .any(|op| matches!(op, RegOp::StoreOut { slot: 0, .. }))
    );
    assert!(
        prog.script
            .code()
            .iter()
            .any(|op| matches!(op, RegOp::StoreOut { slot: 1, .. }))
    );
    // Mixing mono and channel, or duplicating a channel, is an error.
    assert!(
        audio_errors("out = in\nout.left = in")
            .iter()
            .any(|e| e.contains("not both"))
    );
    assert!(
        audio_errors("out.left = in\nout.left = in")
            .iter()
            .any(|e| e.contains("duplicate"))
    );
}

#[test]
fn audio_waveshaper_round_trips_through_eval_block() {
    use crate::eval::{AudioBindings, AudioBlockInputs, AudioBlockOutputs, NoteFrequencyRange};
    // Compile a real audio DSP program and run it through eval_block, building
    // the per-sample bindings from the compiled input list (as the module will).
    let prog = compile_audio_ok("out = tanh(in * 4)");
    let drive_reg = prog
        .inputs
        .iter()
        .position(|i| *i == SourceInput::AudioIn(AudioInputChannel::Left))
        .expect("an `in` source register") as u16;
    let bindings = AudioBindings {
        in_left: Some(crate::eval::ScriptRegister::new(drive_reg)),
        ..Default::default()
    };

    let input: Vec<f32> = vec![0.0, 0.1, -0.2, 0.5];
    let mut sources = vec![0.0; prog.inputs.len()];
    let mut regs = RegisterFile::new(0, SEED);
    let mut l = vec![0.0; input.len()];
    let mut r = vec![0.0; input.len()];
    let inputs = AudioBlockInputs {
        in_left: &input,
        in_right: &input,
        note_hz: NoteFrequencyRange::default(),
        first_block: true,
    };
    let mut outputs = AudioBlockOutputs {
        left: &mut l,
        right: &mut r,
    };
    prog.script
        .eval_block(
            &mut sources,
            &bindings,
            &inputs,
            &mut outputs,
            &mut regs,
            &EvalContext::audio(48_000.0),
        )
        .unwrap();
    for i in 0..input.len() {
        let expected = (input[i] * 4.0).tanh();
        assert!(approx(l[i], expected), "sample {i}: {} != {expected}", l[i]);
        assert!(approx(r[i], expected), "mono duplicated to right");
    }
}

#[test]
fn audio_param_smooth_runs_per_sample() {
    use crate::eval::{AudioBindings, AudioBlockInputs, AudioBlockOutputs, NoteFrequencyRange};

    // Exactly the dialect the app installs an AudioScript with: `audio_rate`
    // plus the *default* control rate, since no caller knows the device rate
    // at compile time. The smoothing must still honor the requested 1 ms.
    let opts = CompileOptions {
        audio_rate: true,
        ..CompileOptions::default()
    };
    let (prog, diags) = compile("param drive = 1\nout = smooth(drive, 1ms)", &opts);
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "unexpected errors: {diags:?}"
    );
    let prog = prog.expect("a compiled audio program");
    let drive_reg = prog
        .inputs
        .iter()
        .position(|input| matches!(input, SourceInput::LocalParam(_)))
        .expect("the drive param source register");
    let sr_reg = prog
        .inputs
        .iter()
        .position(|input| matches!(input, SourceInput::Context(Context::Sr)))
        .expect("the audio-rate alpha reads `sr`");
    const SR: f32 = 48_000.0;
    let mut sources = vec![0.0; prog.inputs.len()];
    sources[drive_reg] = 1.0;
    sources[sr_reg] = SR;
    let mut regs = RegisterFile::new(0, SEED);
    // One millisecond of samples: a 1 ms time constant must land on 1-1/e.
    let n = (SR / 1000.0) as usize;
    let mut left = vec![0.0; n];
    let mut right = vec![0.0; n];
    let inputs = AudioBlockInputs {
        in_left: &[],
        in_right: &[],
        note_hz: NoteFrequencyRange::default(),
        first_block: true,
    };
    let mut outputs = AudioBlockOutputs {
        left: &mut left,
        right: &mut right,
    };

    prog.script
        .eval_block(
            &mut sources,
            &AudioBindings::default(),
            &inputs,
            &mut outputs,
            &mut regs,
            &EvalContext::audio(SR),
        )
        .unwrap();

    assert!(left[0] > 0.0 && left[0] < 1.0);
    assert!(left.windows(2).all(|pair| pair[1] > pair[0]));
    assert_eq!(right, left);
    // The whole point of the audio dialect: alpha is derived from `sr`, not
    // from the block-rate `cr`, so after one time constant the one-pole has
    // covered 1-1/e ≈ 0.632 — not the ~1.0 a control-rate alpha would give.
    let one_tau = left[n - 1];
    assert!(
        (one_tau - 0.632).abs() < 0.01,
        "1 ms of a 1 ms smooth should reach ~0.632, got {one_tau}"
    );
}

#[test]
fn rate_bound_audio_admission_matches_generic_audio_limits() {
    let generic_opts = CompileOptions {
        audio_rate: true,
        control_rate: 48_000.0,
        ..CompileOptions::default()
    };

    // 1. Source cap: 31 params + `in` = 32 sources; generic audio `lag(in, 5ms)`
    //    requires a 33rd source (`Context::Sr`), so rate-bound must also refuse.
    let mut src_32 = String::new();
    for i in 0..31 {
        src_32.push_str(&format!("param p{i} = 0\n"));
    }
    let sum: String = (0..31)
        .map(|i| format!("p{i}"))
        .collect::<Vec<_>>()
        .join(" + ");
    src_32.push_str(&format!("out = lag(in, 5ms) + {sum}\n"));
    let (gen_prog, gen_diags) = compile(&src_32, &generic_opts);
    let (rb_prog, _, rb_diags) = compile_rate_bound_audio_with_ast(&src_32, 48_000.0);
    assert!(gen_prog.is_none());
    assert!(rb_prog.is_none());
    assert!(
        gen_diags
            .iter()
            .any(|d| d.message.contains("too many sources"))
    );
    assert!(
        rb_diags
            .iter()
            .any(|d| d.message.contains("too many sources"))
    );

    // 2. Instruction cap: enough constant-time lags + shallow arithmetic to
    //    exceed MAX_INSTRUCTIONS (256) generically while fitting after
    //    rate-bound specialization (10 lags save 60 ops).
    let mut big = String::from("let x = in\n");
    for i in 0..10 {
        big.push_str(&format!("let s{i} = lag(x, 5ms)\n"));
    }
    // Keep each expression shallow (< 64 tree depth) using 3 balanced sums.
    for k in 0..3 {
        let mut sum = String::from("x");
        for _ in 0..25 {
            sum.push_str(" + x");
        }
        big.push_str(&format!("let a{k} = {sum}\n"));
    }
    big.push_str("out = s0 + s1 + s2 + s3 + s4 + s5 + s6 + s7 + s8 + s9 + a0 + a1 + a2\n");
    let (gen_prog, gen_diags) = compile(&big, &generic_opts);
    let (rb_prog, _, rb_diags) = compile_rate_bound_audio_with_ast(&big, 48_000.0);
    assert!(
        gen_prog.is_none()
            && gen_diags
                .iter()
                .any(|d| d.message.contains("script is too complex")),
        "fixture must exceed generic instruction cap: {gen_diags:?}"
    );
    assert!(
        rb_prog.is_none()
            && rb_diags
                .iter()
                .any(|d| d.message.contains("script is too complex")),
        "rate-bound must refuse identically to generic audio: {rb_diags:?}"
    );

    // 3. Stack-depth cap: 31 nested `lerp(0, 1, ... lag(in, 5ms))` reaches
    //    stack depth 65 in generic audio compilation (62 + `in` + `-1/t` + `sr`)
    //    vs 64 after specialization; rate-bound must also refuse.
    let deep_lag = format!(
        "out = {}lag(in, 5ms){}",
        "lerp(0, 1, ".repeat(31),
        ")".repeat(31)
    );
    let (gen_prog, gen_diags) = compile(&deep_lag, &generic_opts);
    let (rb_prog, _, rb_diags) = compile_rate_bound_audio_with_ast(&deep_lag, 48_000.0);
    assert!(
        gen_prog.is_none()
            && gen_diags
                .iter()
                .any(|d| d.message.contains("exceeds evaluation stack depth")),
        "fixture must exceed generic stack cap: {gen_diags:?}"
    );
    assert!(
        rb_prog.is_none()
            && rb_diags
                .iter()
                .any(|d| d.message.contains("exceeds evaluation stack depth")),
        "rate-bound must refuse identically at stack cap: {rb_diags:?}"
    );
}

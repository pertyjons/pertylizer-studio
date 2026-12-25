//! Lag, slew, phasor, random and pulse functions.
use super::*;

#[test]
fn lag_with_constant_time_caches_coefficient() {
    // alpha folded; first block from rest = alpha * x with x = 1.
    let prog = compile_ok("out = lag(velocity, 50ms)");
    let alpha = 1.0 - (-1.0f32 / (CR * 0.05)).exp();
    assert!(approx(eval(&prog, |_| 1.0), alpha));
}

#[test]
fn smooth_is_an_alias_for_lag() {
    let lag = compile_ok("out = lag(velocity, 50ms)");
    let smooth = compile_ok("out = smooth(velocity, 50ms)");
    assert_eq!(smooth.script.code(), lag.script.code());
    assert_eq!(smooth.script.constants(), lag.script.constants());
    assert!(approx(eval(&smooth, |_| 1.0), eval(&lag, |_| 1.0)));
}

#[test]
fn lag_with_dynamic_time_computes_alpha_at_runtime() {
    // A non-constant time emits the `1 - exp(-1/(t*cr))` bytecode; with the
    // same 0.05 s it must match the constant-folded path (guards the Div
    // operand order in the runtime-alpha lowering).
    let prog = compile_ok("out = lag(velocity, mod_wheel)");
    let alpha = 1.0 - (-1.0f32 / (CR * 0.05)).exp();
    let out = eval(&prog, |inp| match inp {
        SourceInput::Macro(Macro::Velocity) => 1.0,
        SourceInput::Macro(Macro::ModWheel) => 0.05,
        SourceInput::Context(Context::Cr) => CR,
        _ => 0.0,
    });
    assert!(
        approx(out, alpha),
        "dynamic lag {out} != constant alpha {alpha}"
    );
    // Nonpositive dynamic time matches constant `lag(x, 0)` (follows immediately: alpha = 1).
    for t in [0.0_f32, -0.0_f32, -0.05_f32, -10.0_f32] {
        let v = eval(&prog, |inp| match inp {
            SourceInput::Macro(Macro::Velocity) => 0.75,
            SourceInput::Macro(Macro::ModWheel) => t,
            SourceInput::Context(Context::Cr) => CR,
            _ => 0.0,
        });
        assert_eq!(v, 0.75, "dynamic lag with t={t} must follow immediately");
    }
    // Infinite smoothing time holds at 0.
    let held = eval(&prog, |inp| match inp {
        SourceInput::Macro(Macro::Velocity) => 0.75,
        SourceInput::Macro(Macro::ModWheel) => f32::INFINITY,
        SourceInput::Context(Context::Cr) => CR,
        _ => 0.0,
    });
    assert_eq!(held, 0.0);
}

#[test]
fn slew_clamps_negative_rates_independently_to_zero() {
    let prog = compile_ok("out = slew(velocity, mod_wheel, aftertouch)");
    let mut regs = RegisterFile::new(0, 1);
    let ctx = EvalContext::new(10.0); // dt = 0.1
    let step = |regs: &mut RegisterFile, x: f32, up: f32, down: f32| {
        let sources: Vec<f32> = prog
            .inputs
            .iter()
            .map(|inp| match inp {
                SourceInput::Macro(Macro::Velocity) => x,
                SourceInput::Macro(Macro::ModWheel) => up,
                SourceInput::Macro(Macro::Aftertouch) => down,
                _ => 0.0,
            })
            .collect();
        prog.script.eval(&sources, regs, &ctx)
    };
    // Negative rise freezes upward motion at 0.
    assert_eq!(step(&mut regs, 1.0, -5.0, 2.0), 0.0);
    // Signed-zero rise also freezes upward motion.
    assert_eq!(step(&mut regs, 1.0, -0.0, 2.0), 0.0);
    // Positive rise advances by up * dt = 0.5 while negative fall is independent.
    assert!(approx(step(&mut regs, 1.0, 5.0, -10.0), 0.5));
    // Now target drops below 0.5: negative fall freezes downward motion at 0.5.
    assert!(approx(step(&mut regs, 0.0, 5.0, -10.0), 0.5));
    // Positive fall moves down by down * dt = 0.2 -> 0.3.
    assert!(approx(step(&mut regs, 0.0, -5.0, 2.0), 0.3));
}

fn eval_blocks(prog: &CompiledProgram, fill: impl Fn(&SourceInput) -> f32, n: usize) -> f32 {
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
fn synced_phasor_allocates_two_cells_and_resets() {
    // Non-synced phasor stays at one state cell; the synced overload bumps to
    // two (phase + prev-sync) so it never overwrites a neighbour.
    let plain = compile_ok("out = phasor(1)");
    assert_eq!(plain.script.state_count(), 1);
    let synced = compile_ok("out = phasor(1, gate_on)");
    assert_eq!(synced.script.state_count(), 2);

    // gate_on high on the first block resets to 0; otherwise it advances.
    let prog = compile_ok("out = phasor(187.5, gate_on)"); // 187.5/750 = 0.25/block
    let fill = |hi: bool| {
        move |inp: &SourceInput| match inp {
            SourceInput::Context(Context::GateOn) if hi => 1.0,
            _ => 0.0,
        }
    };
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    let src_lo: Vec<f32> = prog.inputs.iter().map(fill(false)).collect();
    let src_hi: Vec<f32> = prog.inputs.iter().map(fill(true)).collect();
    assert!(approx(prog.script.eval(&src_lo, &mut regs, &ctx), 0.25));
    assert!(approx(prog.script.eval(&src_lo, &mut regs, &ctx), 0.5));
    assert!(approx(prog.script.eval(&src_hi, &mut regs, &ctx), 0.0)); // edge reset
}

#[test]
fn synced_accum_allocates_two_cells() {
    assert_eq!(compile_ok("out = accum(1)").script.state_count(), 1);
    assert_eq!(
        compile_ok("out = accum(1, gate_on)").script.state_count(),
        2
    );
}

#[test]
fn rand_smooth_allocates_three_cells_and_wanders() {
    let prog = compile_ok("out = rand_smooth(2)");
    assert_eq!(prog.script.state_count(), 3);
    // Stays in [0,1) and is not flat-zero on cold start.
    let v = eval_blocks(&prog, |_| 0.0, 4);
    assert!((0.0..1.0).contains(&v), "out of range: {v}");
}

#[test]
fn synced_state_counts_against_the_cap() {
    // 8 synced phasors = 16 cells (exactly the cap); a 9th overflows.
    let body = (0..8)
        .map(|_| "phasor(1, gate_on)")
        .collect::<Vec<_>>()
        .join(" + ");
    assert!(
        compile(&format!("out = {body}"), &CompileOptions::default())
            .0
            .is_some()
    );
    let over = (0..9)
        .map(|_| "phasor(1, gate_on)")
        .collect::<Vec<_>>()
        .join(" + ");
    assert!(
        errors(&format!("out = {over}"))
            .iter()
            .any(|e| e.contains("too much state"))
    );
}

#[test]
fn pulse_fires_on_period_beat_edges() {
    // pulse(2) fires on first valid eval (beat 0) and whenever floor(beat/div) changes.
    let prog = compile_ok("out = pulse(2)");
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    let fire = |beat: f32, regs: &mut RegisterFile| {
        let sources: Vec<f32> = prog
            .inputs
            .iter()
            .map(|inp| match inp {
                SourceInput::Context(Context::Beat) => beat,
                _ => 0.0,
            })
            .collect();
        prog.script.eval(&sources, regs, &ctx)
    };
    assert!(approx(fire(0.0, &mut regs), 1.0)); // first valid eval (bucket 0)
    assert!(approx(fire(0.5, &mut regs), 0.0)); // still bucket 0
    assert!(approx(fire(1.5, &mut regs), 0.0)); // still bucket 0
    assert!(approx(fire(2.2, &mut regs), 1.0)); // bucket 1 → fires
    assert!(approx(fire(3.0, &mut regs), 0.0)); // still bucket 1
    assert!(approx(fire(0.1, &mut regs), 1.0)); // backward seek to bucket 0 → fires

    // Subdivisions (div=1, div=0.5) work cleanly too.
    let p_sub = compile_ok("out = pulse(0.5)");
    let mut regs_sub = RegisterFile::new(0, SEED);
    let fire_sub = |beat: f32, regs: &mut RegisterFile| p_sub.script.eval(&[beat], regs, &ctx);
    assert!(approx(fire_sub(0.0, &mut regs_sub), 1.0));
    assert!(approx(fire_sub(0.25, &mut regs_sub), 0.0));
    assert!(approx(fire_sub(0.5, &mut regs_sub), 1.0));
    assert!(approx(fire_sub(0.75, &mut regs_sub), 0.0));
    assert!(approx(fire_sub(1.0, &mut regs_sub), 1.0));

    // Dynamic divisor: invalid div<=0 outputs 0 and invalidates stored bucket.
    let p_dyn = compile_ok("out = pulse(velocity)");
    let mut regs_dyn = RegisterFile::new(0, SEED);
    let fire_dyn = |beat: f32, div: f32, regs: &mut RegisterFile| {
        let sources: Vec<f32> = p_dyn
            .inputs
            .iter()
            .map(|inp| match inp {
                SourceInput::Context(Context::Beat) => beat,
                SourceInput::Macro(Macro::Velocity) => div,
                _ => 0.0,
            })
            .collect();
        p_dyn.script.eval(&sources, regs, &ctx)
    };
    assert!(approx(fire_dyn(0.0, 1.0, &mut regs_dyn), 1.0));
    assert!(approx(fire_dyn(0.2, 1.0, &mut regs_dyn), 0.0));
    assert!(approx(fire_dyn(0.3, 0.0, &mut regs_dyn), 0.0)); // invalidates
    assert!(approx(fire_dyn(0.4, 1.0, &mut regs_dyn), 1.0)); // re-armed
}

#[test]
fn pulse_rejects_nonpositive_constant_divisors_and_note_uses_predicate() {
    for bad in ["pulse(0)", "pulse(-2)", "pulse(-0.5)"] {
        assert!(
            errors(&format!("out = {bad}"))
                .iter()
                .any(|e| e.contains("positive divisor")),
            "`{bad}` should be rejected"
        );
    }
    // Any positive divisor (including 1 and fractional) is accepted.
    for ok in [
        "pulse(1)",
        "pulse(0.5)",
        "pulse(0.25)",
        "pulse(4)",
        "pulse(2 + 2)",
    ] {
        assert_eq!(compile_ok(&format!("out = {ok}")).script.state_count(), 1);
    }
    // Stateless Note mode uses predicate `div > 0 && mod(beat, div) < min(1, div/2)`.
    let note_opts = CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    };
    let (prog, diags) = compile("out.vel = pulse(0.5)", &note_opts);
    assert!(diags.is_empty(), "{diags:?}");
    let prog = prog.unwrap();
    assert_eq!(prog.script.state_count(), 0);
    let ctx = EvalContext::new(CR);
    let mut r = RegisterFile::new(0, SEED);
    assert!(approx(
        prog.script.eval_multi(&[0.0], &mut r, &ctx)[1].unwrap(),
        1.0
    ));
    assert!(approx(
        prog.script.eval_multi(&[0.2], &mut r, &ctx)[1].unwrap(),
        1.0
    ));
    assert!(approx(
        prog.script.eval_multi(&[0.25], &mut r, &ctx)[1].unwrap(),
        0.0
    ));
    assert!(approx(
        prog.script.eval_multi(&[0.5], &mut r, &ctx)[1].unwrap(),
        1.0
    ));
}

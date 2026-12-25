//! Lag, phasor, accumulator and random cells.
use super::*;

#[test]
fn lag_smooths_toward_target() {
    // alpha 0.5, x 1.0, state starts 0 → 0.5, then 0.75.
    let code = [Op::PushConst(0), Op::PushConst(1), Op::Lag(0)];
    let script = make_script(code.to_vec(), vec![1.0, 0.5], 0, 1);
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(script.eval(&[], &mut regs, &ctx), 0.5));
    assert!(approx(script.eval(&[], &mut regs, &ctx), 0.75));
}

#[test]
fn phasor_advances_by_rate_times_dt() {
    // rate = CR * 0.25 → +0.25 per block.
    let code = [Op::PushConst(0), Op::Phasor(0)];
    let script = make_script(code.to_vec(), vec![CR * 0.25], 0, 1);
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(script.eval(&[], &mut regs, &ctx), 0.25));
    assert!(approx(script.eval(&[], &mut regs, &ctx), 0.5));
}

#[test]
fn sah_holds_until_rising_edge() {
    // Hold source[0]; trig = source[1]. Sample only on a rising edge.
    let code = [Op::PushSource(0), Op::PushSource(1), Op::Sah(0)];
    let script = make_script(code.to_vec(), vec![], 2, 2);
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    // trig low → held stays at its initial 0.
    assert!(approx(script.eval(&[5.0, 0.0], &mut regs, &ctx), 0.0));
    // rising edge → sample 5.0.
    assert!(approx(script.eval(&[5.0, 1.0], &mut regs, &ctx), 5.0));
    // trig still high, source changed → held value persists (no new edge).
    assert!(approx(script.eval(&[9.0, 1.0], &mut regs, &ctx), 5.0));
}

#[test]
fn phasor_sync_resets_phase_on_rising_edge() {
    // rate = CR * 0.25 (+0.25/block); sync from source[0]. Cells 0,1.
    let code = [Op::PushConst(0), Op::PushSource(0), Op::PhasorSync(0)];
    let script = make_script(code.to_vec(), vec![CR * 0.25], 1, 2);
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(script.eval(&[0.0], &mut regs, &ctx), 0.25));
    assert!(approx(script.eval(&[0.0], &mut regs, &ctx), 0.5));
    // Rising edge of sync → phase resets to 0.
    assert!(approx(script.eval(&[1.0], &mut regs, &ctx), 0.0));
    // Sync still high (no new edge) → advances again.
    assert!(approx(script.eval(&[1.0], &mut regs, &ctx), 0.25));
}

#[test]
fn accum_reset_clears_on_rising_edge() {
    // x = 1.0 const; reset from source[0]. Cells 0,1.
    let code = [Op::PushConst(0), Op::PushSource(0), Op::AccumReset(0)];
    let script = make_script(code.to_vec(), vec![1.0], 1, 2);
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    assert!(approx(script.eval(&[0.0], &mut regs, &ctx), 1.0));
    assert!(approx(script.eval(&[0.0], &mut regs, &ctx), 2.0));
    // Rising edge → clears (skips x this block).
    assert!(approx(script.eval(&[1.0], &mut regs, &ctx), 0.0));
    // Edge held high (no new edge) → resumes accumulating.
    assert!(approx(script.eval(&[1.0], &mut regs, &ctx), 1.0));
}

#[test]
fn rand_smooth_is_seeded_continuous_and_decorrelated() {
    // rate = CR * 0.25 → quarter-cycle per block. Cells 0,1,2.
    let code = [Op::PushConst(0), Op::RandSmooth(0)];
    let script = make_script(code.to_vec(), vec![CR * 0.25], 0, 3);
    let ctx = EvalContext::new(CR);

    let mut v0 = RegisterFile::new(0, SEED);
    // Cold start must NOT glide 0 → 0: the first block already moves.
    let a0 = script.eval(&[], &mut v0, &ctx);
    let a1 = script.eval(&[], &mut v0, &ctx);
    assert!(
        a0 != a1 || a0 != 0.0,
        "first segment must be seeded, not flat 0"
    );
    // Output stays inside the seeded value range [0, 1).
    for _ in 0..16 {
        let v = script.eval(&[], &mut v0, &ctx);
        assert!((0.0..1.0).contains(&v), "rand_smooth out of [0,1): {v}");
    }

    // Different voices decorrelate.
    let mut v1 = RegisterFile::new(1, SEED);
    let mut v0b = RegisterFile::new(0, SEED);
    assert!(script.eval(&[], &mut v1, &ctx) != script.eval(&[], &mut v0b, &ctx));
}

#[test]
fn rand_smooth_negative_rate_stays_bounded() {
    // A negative rate must NOT drive the phase below 0 and let the output
    // escape [0,1); it freezes instead.
    let code = [Op::PushConst(0), Op::RandSmooth(0)];
    let script = make_script(code.to_vec(), vec![-100.0], 0, 3);
    let mut regs = RegisterFile::new(0, SEED);
    let ctx = EvalContext::new(CR);
    for _ in 0..32 {
        let v = script.eval(&[], &mut regs, &ctx);
        assert!(
            (0.0..1.0).contains(&v),
            "escaped [0,1) on negative rate: {v}"
        );
    }
}

#[test]
fn prng_is_per_voice_decorrelated_and_deterministic() {
    let code = [Op::PushConst(0), Op::PushConst(1), Op::Rand];
    let script = make_script(code.to_vec(), vec![0.0, 1.0], 0, 0);
    let ctx = EvalContext::new(CR);

    let mut v0 = RegisterFile::new(0, SEED);
    let mut v1 = RegisterFile::new(1, SEED);
    let a0 = script.eval(&[], &mut v0, &ctx);
    let a1 = script.eval(&[], &mut v1, &ctx);
    assert!(a0 != a1, "different voices must decorrelate");
    assert!((0.0..1.0).contains(&a0));

    // Re-seed (note-on) → identical stream again (deterministic retrigger).
    v0.reset(0, SEED);
    let a0_again = script.eval(&[], &mut v0, &ctx);
    assert!(approx(a0, a0_again));
}

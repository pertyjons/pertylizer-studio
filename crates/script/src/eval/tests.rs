use super::*;
use crate::bytecode::Op;

mod blocks;
mod notes;
mod stateful;

const CR: f32 = 750.0; // 48 kHz / 64-sample blocks
const SEED: u64 = 0x5EED;

fn make_script(
    code: Vec<Op>,
    constants: Vec<f32>,
    source_count: u16,
    state_count: u16,
) -> CompiledScript {
    CompiledScript::try_new(code, constants, source_count, state_count).unwrap()
}

fn run(code: &[Op], constants: &[f32], sources: &[f32]) -> f32 {
    let script = make_script(code.to_vec(), constants.to_vec(), sources.len() as u16, 4);
    let mut regs = RegisterFile::new(0, SEED);
    script.eval(sources, &mut regs, &EvalContext::new(CR))
}

#[test]
fn try_new_propagates_verification_errors() {
    assert!(CompiledScript::try_new(vec![Op::Add], vec![], 0, 0).is_err());
    assert!(CompiledScript::try_new(vec![Op::PushConst(0)], vec![], 0, 0).is_err());
    // State index >= MAX_STATE must NOT truncate via u16 -> u8 to cell 0.
    assert!(CompiledScript::try_new(vec![Op::LoadState(256)], vec![], 0, 1).is_err());
    // Delay ops without declared delay descriptors must fail verification.
    assert!(
        CompiledScript::try_new(vec![Op::PushConst(0), Op::DelayRead(0)], vec![1.0], 0, 0).is_err()
    );
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn constant_and_arithmetic() {
    // 2 * 3 + 1 = 7
    let code = [
        Op::PushConst(0),
        Op::PushConst(1),
        Op::Mul,
        Op::PushConst(2),
        Op::Add,
    ];
    assert!(approx(run(&code, &[2.0, 3.0, 1.0], &[]), 7.0));
}

#[test]
fn reads_a_source() {
    assert!(approx(run(&[Op::PushSource(0)], &[], &[0.5]), 0.5));
}

#[test]
fn mtof_takes_raw_midi() {
    use crate::bytecode::Builtin;
    // Raw MIDI note in (industry standard): A4 = 69 → 440 Hz exactly,
    // middle C = 60 → ~261.63 Hz. (Not a normalized 0..1 note.)
    let code = [Op::PushConst(0), Op::Call(Builtin::Mtof)];
    assert!(approx(run(&code, &[69.0], &[]), 440.0));
    assert!((run(&code, &[60.0], &[]) - 261.6256).abs() < 0.01);
}

#[test]
fn select_is_eager_mux() {
    // cond ? then : els — cond true → then, cond false → els.
    let code = [
        Op::PushConst(0),
        Op::PushConst(1),
        Op::PushConst(2),
        Op::Select,
    ];
    assert!(approx(run(&code, &[1.0, 10.0, 20.0], &[]), 10.0));
    assert!(approx(run(&code, &[0.0, 10.0, 20.0], &[]), 20.0));
}

#[test]
fn division_by_zero_is_safe() {
    let code = [Op::PushConst(0), Op::PushConst(1), Op::Div];
    assert!(approx(run(&code, &[1.0, 0.0], &[]), 0.0));
}

#[test]
fn nan_does_not_poison_state() {
    // Feed a NaN constant into accum; the state cell and result must stay
    // finite (layer-2 sanitize).
    let script = make_script(vec![Op::PushConst(0), Op::Accum(0)], vec![f32::NAN], 0, 1);
    let mut regs = RegisterFile::new(0, SEED);
    let out = script.eval(&[], &mut regs, &EvalContext::new(CR));
    assert_eq!(out, 0.0);
    assert_eq!(regs.state_get(0), 0.0);
}

#[test]
fn index_const_reads_table_and_clamps() {
    // Table [10, 20, 30] baked at base 0; index from source[0].
    let consts = vec![10.0, 20.0, 30.0];
    let code = [Op::PushSource(0), Op::IndexConst { base: 0, len: 3 }];
    let run_idx = |i: f32| {
        let script = make_script(code.to_vec(), consts.clone(), 1, 0);
        let mut regs = RegisterFile::new(0, SEED);
        script.eval(&[i], &mut regs, &EvalContext::new(CR))
    };
    assert!(approx(run_idx(0.0), 10.0));
    assert!(approx(run_idx(1.9), 20.0)); // floor → 1
    assert!(approx(run_idx(2.0), 30.0));
    assert!(approx(run_idx(5.0), 30.0)); // clamp high
    assert!(approx(run_idx(-1.0), 10.0)); // clamp low
    assert!(approx(run_idx(f32::NAN), 10.0)); // NaN → 0
}

#[test]
fn index_const_with_base_offset() {
    // A second table living at base 2 inside the shared pool.
    let consts = vec![0.0, 0.0, 7.0, 8.0];
    let code = [
        Op::PushConst(0), /* push 0.0 as index */
        Op::IndexConst { base: 2, len: 2 },
    ];
    let script = make_script(code.to_vec(), consts, 0, 0);
    let mut regs = RegisterFile::new(0, SEED);
    assert!(approx(
        script.eval(&[], &mut regs, &EvalContext::new(CR)),
        7.0
    ));
}

#[test]
fn table_lin_interpolates_and_clamps() {
    // Table [0, 10, 20] at base 0; pos from source[0].
    let consts = vec![0.0, 10.0, 20.0];
    let code = [Op::PushSource(0), Op::TableLin { base: 0, len: 3 }];
    let at = |pos: f32| {
        let script = make_script(code.to_vec(), consts.clone(), 1, 0);
        let mut regs = RegisterFile::new(0, SEED);
        script.eval(&[pos], &mut regs, &EvalContext::new(CR))
    };
    assert!(approx(at(0.0), 0.0));
    assert!(approx(at(0.5), 5.0)); // halfway between 0 and 10
    assert!(approx(at(1.25), 12.5)); // 10 + 0.25*(20-10)
    assert!(approx(at(2.0), 20.0));
    assert!(approx(at(5.0), 20.0)); // clamp high
    assert!(approx(at(-1.0), 0.0)); // clamp low
    assert!(approx(at(f32::NAN), 0.0)); // NaN → 0
}

#[test]
fn scale_snap_is_octave_aware() {
    // Major scale pitch classes.
    let consts = vec![0.0, 2.0, 4.0, 5.0, 7.0, 9.0, 11.0];
    let code = [Op::PushSource(0), Op::ScaleSnap { base: 0, len: 7 }];
    let snap = |p: f32| {
        let script = make_script(code.to_vec(), consts.clone(), 1, 0);
        let mut regs = RegisterFile::new(0, SEED);
        script.eval(&[p], &mut regs, &EvalContext::new(CR))
    };
    assert!(approx(snap(0.2), 0.0)); // near C → C
    assert!(approx(snap(3.4), 4.0)); // between D# region → E (4)
    assert!(approx(snap(6.6), 7.0)); // → G
    // Octave-aware: 11.8 is numerically closest to 11 (B) but musically
    // closest to 12 (C of the next octave) via the +12 candidate.
    assert!(approx(snap(11.8), 12.0));
    // Works in a higher octave: 24.2 → 24 (C two octaves up).
    assert!(approx(snap(24.2), 24.0));
    // And below zero: -0.2 → 0 (root), -1.0 → -1 (B below, i.e. 11-12).
    assert!(approx(snap(-0.2), 0.0));
}

//! Audio blocks evaluated per sample.
use super::*;

// ---- Phase 4: audio-rate `eval_block` ---------------------------------

const SR: f32 = 48_000.0;

/// Run an audio-rate program over one block. `sources` is the pre-resolved
/// block-constant slice (audio-in slots are placeholders, overwritten by the
/// bindings); returns the (left, right) output buffers.
#[allow(clippy::too_many_arguments)]
fn run_block(
    code: &[Op],
    constants: &[f32],
    source_count: u16,
    state_count: u16,
    bindings: &AudioBindings,
    sources: &mut [f32],
    input: &[f32],
    first_block: bool,
) -> (Vec<f32>, Vec<f32>) {
    let script = make_script(code.to_vec(), constants.to_vec(), source_count, state_count);
    let mut regs = RegisterFile::new(0, SEED);
    let n = input.len();
    let mut l = vec![0.0; n];
    let mut r = vec![0.0; n];
    let inputs = AudioBlockInputs {
        in_left: input,
        in_right: input,
        note_hz: NoteFrequencyRange::default(),
        first_block,
    };
    let mut outputs = AudioBlockOutputs {
        left: &mut l,
        right: &mut r,
    };
    script
        .eval_block(
            sources,
            bindings,
            &inputs,
            &mut outputs,
            &mut regs,
            &EvalContext::audio(SR),
        )
        .unwrap();
    (l, r)
}

#[test]
fn eval_block_passthrough_is_bit_exact() {
    // `out = in` — left/right must equal the input sample-for-sample.
    let bindings = AudioBindings {
        in_left: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let input: Vec<f32> = (0..8).map(|i| (i as f32 * 0.131).sin()).collect();
    let mut sources = vec![0.0; 1];
    let (l, r) = run_block(
        &[Op::PushSource(0)],
        &[],
        1,
        0,
        &bindings,
        &mut sources,
        &input,
        true,
    );
    for i in 0..input.len() {
        assert_eq!(l[i], input[i], "left passthrough bit-exact");
        assert_eq!(r[i], input[i], "mono out duplicates to right");
    }
}

#[test]
fn eval_block_applies_per_sample_gain() {
    // `out = in * 0.5`.
    let bindings = AudioBindings {
        in_left: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let input: Vec<f32> = vec![1.0, -0.4, 0.8, -1.0];
    let mut sources = vec![0.0; 1];
    let (l, _r) = run_block(
        &[Op::PushSource(0), Op::PushConst(0), Op::Mul],
        &[0.5],
        1,
        0,
        &bindings,
        &mut sources,
        &input,
        true,
    );
    for i in 0..input.len() {
        assert!(approx(l[i], input[i] * 0.5));
    }
}

#[test]
fn eval_block_scripted_one_pole_matches_reference() {
    // A custom IIR via LoadState/StoreState: y = y + a*(x - y); out = y.
    //   LoadState(0) -> y
    //   PushSource(0) -> y, x
    //   LoadState(0) -> y, x, y
    //   Sub          -> y, (x - y)
    //   PushConst(0) -> y, (x-y), a
    //   Mul          -> y, a*(x-y)
    //   Add          -> y + a*(x-y)
    //   StoreState(0)-> []  state[0] = new y
    //   LoadState(0) -> new y (mono out)
    let a = 0.2_f32;
    let code = [
        Op::LoadState(0),
        Op::PushSource(0),
        Op::LoadState(0),
        Op::Sub,
        Op::PushConst(0),
        Op::Mul,
        Op::Add,
        Op::StoreState(0),
        Op::LoadState(0),
    ];
    let bindings = AudioBindings {
        in_left: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let input: Vec<f32> = (0..32).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect(); // impulse
    let mut sources = vec![0.0; 1];
    let (l, _r) = run_block(&code, &[a], 1, 1, &bindings, &mut sources, &input, true);

    // Reference one-pole.
    let mut y = 0.0_f32;
    for (i, &x) in input.iter().enumerate() {
        y += a * (x - y);
        assert!(approx(l[i], y), "sample {i}: {} != {y}", l[i]);
    }
}

#[test]
fn eval_block_multi_out_writes_independent_channels() {
    // out.left = in;  out.right = -in  (via StoreOut).
    //   PushSource(0); StoreOut(0)   -> left = in
    //   PushSource(0); Neg; StoreOut(1) -> right = -in
    let code = [
        Op::PushSource(0),
        Op::StoreOut(0),
        Op::PushSource(0),
        Op::Neg,
        Op::StoreOut(1),
    ];
    let bindings = AudioBindings {
        in_left: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let input: Vec<f32> = vec![0.25, -0.5, 1.0];
    let mut sources = vec![0.0; 1];
    let (l, r) = run_block(&code, &[], 1, 0, &bindings, &mut sources, &input, true);
    for i in 0..input.len() {
        assert!(approx(l[i], input[i]));
        assert!(approx(r[i], -input[i]));
    }
}

#[test]
fn eval_block_first_sample_fires_once_per_note() {
    // `out = first_sample` — 1 only at global sample 0, then 0 forever.
    let bindings = AudioBindings {
        first_sample: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let zeros = vec![0.0; 4];

    // First block: sample 0 reads 1, the rest 0.
    let mut sources = vec![0.0; 1];
    let (l0, _r) = run_block(
        &[Op::PushSource(0)],
        &[],
        1,
        0,
        &bindings,
        &mut sources,
        &zeros,
        true,
    );
    assert!(approx(l0[0], 1.0));
    assert!(l0[1..].iter().all(|&v| approx(v, 0.0)));

    // A non-first block never fires.
    let mut sources = vec![0.0; 1];
    let (l1, _r) = run_block(
        &[Op::PushSource(0)],
        &[],
        1,
        0,
        &bindings,
        &mut sources,
        &zeros,
        false,
    );
    assert!(l1.iter().all(|&v| approx(v, 0.0)));
}

#[test]
fn eval_block_interpolates_note_hz_per_sample() {
    let script = make_script(vec![Op::PushSource(0)], vec![], 1, 0);
    let bindings = AudioBindings {
        note_hz: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let mut sources = vec![0.0; 1];
    let mut left = vec![0.0; 4];
    let mut right = vec![0.0; 4];
    let mut regs = RegisterFile::new(0, SEED);
    let inputs = AudioBlockInputs {
        in_left: &[],
        in_right: &[],
        note_hz: NoteFrequencyRange::new(Hertz::new(100.0).unwrap(), Hertz::new(200.0).unwrap()),
        first_block: false,
    };
    let mut outputs = AudioBlockOutputs {
        left: &mut left,
        right: &mut right,
    };

    script
        .eval_block(
            &mut sources,
            &bindings,
            &inputs,
            &mut outputs,
            &mut regs,
            &EvalContext::audio(SR),
        )
        .unwrap();

    assert_eq!(left, vec![125.0, 150.0, 175.0, 200.0]);
    assert_eq!(right, left);
}

#[test]
fn eval_block_nan_in_feedback_is_clamped() {
    // A feedback loop fed a NaN must clamp the state to 0, never blow up:
    //   y = y + in;  out = y   (accumulate the input into state)
    // Feeding a NaN once must not poison subsequent samples.
    let code = [
        Op::LoadState(0),
        Op::PushSource(0),
        Op::Add,
        Op::StoreState(0),
        Op::LoadState(0),
    ];
    let bindings = AudioBindings {
        in_left: Some(ScriptRegister::new(0)),
        ..Default::default()
    };
    let input: Vec<f32> = vec![0.1, f32::NAN, 0.2, 0.3];
    let mut sources = vec![0.0; 1];
    let (l, _r) = run_block(&code, &[], 1, 1, &bindings, &mut sources, &input, true);
    // Every output is finite — the NaN never propagates past the state write.
    assert!(l.iter().all(|v| v.is_finite()), "outputs: {l:?}");
    // The NaN sample writes `finite_or_zero(NaN) = 0` into the accumulator, so
    // the loop resets to 0 there and resumes cleanly: 0.1, 0, 0.2, 0.5.
    assert!(approx(l[0], 0.1));
    assert!(approx(l[1], 0.0));
    assert!(approx(l[2], 0.2));
    assert!(approx(l[3], 0.5));
}

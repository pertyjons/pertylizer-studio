//! Note and multi-port outputs.
use super::*;

// ---- note_event dialect: `eval_note` ----------------------------------

#[test]
fn eval_note_captures_written_fields_only() {
    // out.pitch (slot 0) = source[0] + 12; no other slot written → None.
    let code = [
        Op::PushSource(0),
        Op::PushConst(0),
        Op::Add,
        Op::StoreOut(0),
    ];
    let script = make_script(code.to_vec(), vec![12.0], 1, 0);
    let mut regs = RegisterFile::new(0, SEED);
    let outs = script.eval_note_portable(&[60.0], &mut regs);
    assert_eq!(outs.pitch, Some(72.0));
    assert_eq!(outs.vel, None);
    assert_eq!(outs.dur, None);
    assert_eq!(outs.gate, None);
}

#[test]
fn eval_note_writes_every_slot_independently() {
    // Write all four slots from four distinct constants.
    let code = [
        Op::PushConst(0),
        Op::StoreOut(0), // pitch
        Op::PushConst(1),
        Op::StoreOut(1), // vel
        Op::PushConst(2),
        Op::StoreOut(2), // dur
        Op::PushConst(3),
        Op::StoreOut(3), // gate
    ];
    let script = make_script(code.to_vec(), vec![64.0, 0.5, 120.0, 0.9], 0, 0);
    let mut regs = RegisterFile::new(0, SEED);
    let outs = script.eval_note_portable(&[], &mut regs);
    assert_eq!(outs.pitch, Some(64.0));
    assert_eq!(outs.vel, Some(0.5));
    assert_eq!(outs.dur, Some(120.0));
    assert_eq!(outs.gate, Some(0.9));
}

#[test]
fn eval_note_sanitizes_nan_to_zero_on_store() {
    // A NaN written to a field is stored as 0 (never leaks NaN to the consumer).
    let code = [Op::PushConst(0), Op::StoreOut(1)];
    let script = make_script(code.to_vec(), vec![f32::NAN], 0, 0);
    let mut regs = RegisterFile::new(0, SEED);
    let outs = script.eval_note_portable(&[], &mut regs);
    assert_eq!(outs.vel, Some(0.0));
    assert_eq!(outs.pitch, None);
}

// ---- control-ports dialect: `eval_multi` ------------------------------

#[test]
fn eval_multi_captures_written_ports_only() {
    // out1 = 0.5 (slot 0); out3 = -0.25 (slot 2); out2/out4 unwritten → None.
    let code = [
        Op::PushConst(0),
        Op::StoreOut(0),
        Op::PushConst(1),
        Op::StoreOut(2),
    ];
    let script = make_script(code.to_vec(), vec![0.5, -0.25], 0, 0);
    let mut regs = RegisterFile::new(0, SEED);
    let outs = script.eval_multi(&[], &mut regs, &EvalContext::new(CR));
    assert_eq!(outs[0], Some(0.5));
    assert_eq!(outs[1], None);
    assert_eq!(outs[2], Some(-0.25));
    assert_eq!(outs[3], None);
}

#[test]
fn eval_multi_bare_out_falls_back_to_stack_top() {
    // A bare `out = expr` leaves its value on the stack (no store); slot 0
    // must fall back to it so `out` still means `out1`.
    let bare = make_script(vec![Op::PushConst(0)], vec![0.7], 0, 0);
    let mut regs = RegisterFile::new(0, SEED);
    let outs = bare.eval_multi(&[], &mut regs, &EvalContext::new(CR));
    assert_eq!(outs[0], Some(0.7));
    assert_eq!(outs[1], None);
    assert_eq!(outs[2], None);
    assert_eq!(outs[3], None);
}

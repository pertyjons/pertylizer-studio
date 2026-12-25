use super::*;
use crate::bytecode::Builtin;

#[test]
fn verify_reg_code_rejects_uninit_read_protected_write_and_oob_indices() {
    let layout = RegLayout {
        source_count: 2,
        state_count: 1,
        delay_count: 0,
        scalar_const_base: 0,
        scalar_const_count: 1,
        mono_reg: Some(3),
        reg_count: 4,
    };
    // Reading unassigned register r4 must fail.
    assert_eq!(
        verify_reg_code(&[RegOp::Add { dst: 3, a: 0, b: 4 }], layout, 1),
        Err(RegVerifyError::UninitializedRead { pc: 0, reg: 4 })
    );
    // Writing protected input register r0 or constant register r2 must fail.
    assert_eq!(
        verify_reg_code(&[RegOp::Add { dst: 0, a: 0, b: 1 }], layout, 1),
        Err(RegVerifyError::ProtectedWrite { pc: 0, reg: 0 })
    );
    assert_eq!(
        verify_reg_code(&[RegOp::Add { dst: 2, a: 0, b: 1 }], layout, 1),
        Err(RegVerifyError::ProtectedWrite { pc: 0, reg: 2 })
    );
    // Out-of-range output slot, state cell, delay line, and table range fail.
    assert_eq!(
        verify_reg_code(&[RegOp::StoreOut { slot: 4, src: 0 }], layout, 1),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    assert_eq!(
        verify_reg_code(
            &[RegOp::LoadState {
                dst: 3,
                cell: MAX_STATE as u8,
            }],
            layout,
            1
        ),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    assert_eq!(
        verify_reg_code(
            &[RegOp::DelayRead {
                dst: 3,
                delay: MAX_DELAYS as u8,
                tap: 0,
            }],
            layout,
            1
        ),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    assert_eq!(
        verify_reg_code(
            &[RegOp::TableWrap {
                dst: 3,
                pos: 0,
                base: 0,
                len: 2,
            }],
            layout,
            1
        ),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    // Valid 3-address op passes.
    assert_eq!(
        verify_reg_code(&[RegOp::Add { dst: 3, a: 0, b: 2 }], layout, 1),
        Ok(())
    );
    // Full multi-cell state footprint and state_count bounds are enforced.
    let max_state_layout = RegLayout {
        source_count: 1,
        state_count: MAX_STATE as u16,
        delay_count: 0,
        scalar_const_base: 0,
        scalar_const_count: 1,
        mono_reg: Some(2),
        reg_count: 3,
    };
    assert_eq!(
        verify_reg_code(
            &[RegOp::RandSmooth {
                dst: 2,
                cell: 15,
                rate: 0,
            }],
            max_state_layout,
            1
        ),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    assert_eq!(
        verify_reg_code(
            &[RegOp::DcBlock {
                dst: 2,
                cell: 15,
                x: 0,
            }],
            max_state_layout,
            1
        ),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    assert_eq!(
        verify_reg_code(
            &[RegOp::LoadState { dst: 3, cell: 1 }],
            layout, // state_count == 1
            1
        ),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    // Invalid LoadConst index and out-of-range scalar constant window fail.
    assert_eq!(
        verify_reg_code(&[RegOp::LoadConst { dst: 3, idx: 1 }], layout, 1),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
    assert_eq!(
        verify_reg_code(&[], layout, 0),
        Err(RegVerifyError::OutOfRangeIndex { pc: 0 })
    );
}

#[test]
fn dead_temp_recycling_handles_max_length_chain_and_large_constant_tables() {
    // 255 chained unary ops on 1 source: must recycle a single temp register!
    let mut ops = Vec::with_capacity(256);
    ops.push(Op::PushSource(0));
    for _ in 0..255 {
        ops.push(Op::Call(Builtin::Abs));
    }
    let (code, layout, admission) = lower_to_reg(&ops, &[], 1, 0, 0).unwrap();
    assert_eq!(code.len(), 255);
    assert_eq!(admission.logical_instructions, 256);
    assert_eq!(layout.reg_count, 2); // r0 = source, r1 = single recycled temp!

    // 512-element table + scalar constant after it: skips array window into LoadConst or scalar window.
    let mut constants = vec![0.25_f32; 512];
    constants.push(3.5);
    let ops = vec![
        Op::PushSource(0),
        Op::TableWrap { base: 0, len: 512 },
        Op::PushConst(512),
        Op::Add,
    ];
    let (code, layout, _) = lower_to_reg(&ops, &constants, 1, 0, 512).unwrap();
    assert_eq!(layout.scalar_const_base, 512);
    assert_eq!(layout.scalar_const_count, 1);
    assert_eq!(code.len(), 2); // TableWrap + Add (zero PushConst/LoadConst!)
}

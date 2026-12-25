//! Verify register code before it can run.
use super::*;

/// Register-VM lowering / verification error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RegVerifyError {
    #[error("stack verification failed before register lowering: {0}")]
    Stack(#[from] StackVerifyError),
    #[error("program exceeds register file capacity ({MAX_REGISTERS} registers)")]
    RegisterOverflow,
    #[error("register instruction {pc} reads uninitialized register r{reg}")]
    UninitializedRead { pc: usize, reg: u8 },
    #[error("register instruction {pc} writes protected input/constant register r{reg}")]
    ProtectedWrite { pc: usize, reg: u8 },
    #[error("register instruction {pc} has out-of-range index")]
    OutOfRangeIndex { pc: usize },
}

/// Verify definite assignment, protected input/constant ranges, and state/delay/slot
/// bounds on lowered [`RegOp`] bytecode (zero heap allocations).
pub fn verify_reg_code(
    code: &[RegOp],
    layout: RegLayout,
    constants_len: usize,
) -> Result<(), RegVerifyError> {
    let protected_end =
        usize::from(layout.source_count).saturating_add(usize::from(layout.scalar_const_count));
    if protected_end > MAX_REGISTERS || usize::from(layout.reg_count) > MAX_REGISTERS {
        return Err(RegVerifyError::RegisterOverflow);
    }
    let state_limit = usize::from(layout.state_count);
    if state_limit > MAX_STATE {
        return Err(RegVerifyError::OutOfRangeIndex { pc: 0 });
    }
    let delay_limit = usize::from(layout.delay_count);
    if delay_limit > MAX_DELAYS {
        return Err(RegVerifyError::OutOfRangeIndex { pc: 0 });
    }
    let const_window_end = usize::from(layout.scalar_const_base)
        .saturating_add(usize::from(layout.scalar_const_count));
    if const_window_end > constants_len {
        return Err(RegVerifyError::OutOfRangeIndex { pc: 0 });
    }
    let mut init = [false; MAX_REGISTERS];
    for slot in init.iter_mut().take(protected_end) {
        *slot = true;
    }

    let check_read =
        |init: &[bool; MAX_REGISTERS], pc: usize, reg: u8| -> Result<(), RegVerifyError> {
            if !init[usize::from(reg)] {
                return Err(RegVerifyError::UninitializedRead { pc, reg });
            }
            Ok(())
        };
    let check_write =
        |init: &mut [bool; MAX_REGISTERS], pc: usize, dst: u8| -> Result<(), RegVerifyError> {
            let idx = usize::from(dst);
            if idx < protected_end {
                return Err(RegVerifyError::ProtectedWrite { pc, reg: dst });
            }
            init[idx] = true;
            Ok(())
        };
    let check_state = |pc: usize, cell: u8, width: usize| -> Result<(), RegVerifyError> {
        let end = usize::from(cell).saturating_add(width);
        if end > state_limit {
            return Err(RegVerifyError::OutOfRangeIndex { pc });
        }
        Ok(())
    };

    for (pc, &op) in code.iter().enumerate() {
        match op {
            RegOp::LoadConst { dst, idx } => {
                if usize::from(idx) >= constants_len {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                check_write(&mut init, pc, dst)?;
            }
            RegOp::LoadZero { dst } => {
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Add { dst, a, b }
            | RegOp::Sub { dst, a, b }
            | RegOp::Mul { dst, a, b }
            | RegOp::Div { dst, a, b }
            | RegOp::Rem { dst, a, b }
            | RegOp::Eq { dst, a, b }
            | RegOp::Ne { dst, a, b }
            | RegOp::Lt { dst, a, b }
            | RegOp::Gt { dst, a, b }
            | RegOp::Le { dst, a, b }
            | RegOp::Ge { dst, a, b }
            | RegOp::And { dst, a, b }
            | RegOp::Or { dst, a, b }
            | RegOp::LagAlpha { dst, t: a, rate: b }
            | RegOp::Rand { dst, lo: a, hi: b }
            | RegOp::PulseNote {
                dst,
                beat: a,
                div: b,
            }
            | RegOp::Call2 { dst, a, b, .. } => {
                check_read(&init, pc, a)?;
                check_read(&init, pc, b)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Neg { dst, a } | RegOp::Not { dst, a } | RegOp::Call1 { dst, a, .. } => {
                check_read(&init, pc, a)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Select {
                dst,
                cond: a,
                then: b,
                els: c,
            }
            | RegOp::Call3 { dst, a, b, c, .. } => {
                check_read(&init, pc, a)?;
                check_read(&init, pc, b)?;
                check_read(&init, pc, c)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::LoadState { dst, cell } => {
                check_state(pc, cell, 1)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::StoreState { cell, src } => {
                check_state(pc, cell, 1)?;
                check_read(&init, pc, src)?;
            }
            RegOp::StoreOut { slot, src } => {
                if slot >= 4 {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                check_read(&init, pc, src)?;
            }
            RegOp::Lag {
                dst,
                cell,
                x,
                alpha,
            }
            | RegOp::Pulse {
                dst,
                cell,
                beat: x,
                div: alpha,
            } => {
                check_state(pc, cell, 1)?;
                check_read(&init, pc, x)?;
                check_read(&init, pc, alpha)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Sah {
                dst,
                cell,
                x,
                trig: alpha,
            }
            | RegOp::AccumReset {
                dst,
                cell,
                x,
                reset: alpha,
            }
            | RegOp::PhasorSync {
                dst,
                cell,
                rate: x,
                sync: alpha,
            } => {
                check_state(pc, cell, 2)?;
                check_read(&init, pc, x)?;
                check_read(&init, pc, alpha)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Slew {
                dst,
                cell,
                x,
                up,
                down,
            } => {
                check_state(pc, cell, 1)?;
                check_read(&init, pc, x)?;
                check_read(&init, pc, up)?;
                check_read(&init, pc, down)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Accum { dst, cell, x }
            | RegOp::Delta { dst, cell, x }
            | RegOp::Phasor { dst, cell, rate: x }
            | RegOp::Edge { dst, cell, x }
            | RegOp::Z1 { dst, cell, x } => {
                check_state(pc, cell, 1)?;
                check_read(&init, pc, x)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::Counter { dst, cell, trig: x } | RegOp::DcBlock { dst, cell, x } => {
                check_state(pc, cell, 2)?;
                check_read(&init, pc, x)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::RandSmooth { dst, cell, rate: x } => {
                check_state(pc, cell, 3)?;
                check_read(&init, pc, x)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::DcBlockFixed {
                dst,
                cell,
                x,
                coeff,
            } => {
                check_state(pc, cell, 2)?;
                check_read(&init, pc, x)?;
                check_read(&init, pc, coeff)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::IndexConst {
                dst,
                idx: a,
                base,
                len,
            }
            | RegOp::TableLin {
                dst,
                pos: a,
                base,
                len,
            }
            | RegOp::TableWrap {
                dst,
                pos: a,
                base,
                len,
            }
            | RegOp::ScaleSnap {
                dst,
                x: a,
                base,
                len,
            } => {
                let end = usize::from(base).saturating_add(usize::from(len));
                if len == 0 || end > constants_len {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                check_read(&init, pc, a)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::DelayRead { dst, delay, tap } => {
                if usize::from(delay) >= delay_limit {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                check_read(&init, pc, tap)?;
                check_write(&mut init, pc, dst)?;
            }
            RegOp::DelayWrite { delay, src } => {
                if usize::from(delay) >= delay_limit {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                check_read(&init, pc, src)?;
            }
        }
    }
    if let Some(mono) = layout.mono_reg
        && !init[usize::from(mono)]
    {
        return Err(RegVerifyError::UninitializedRead {
            pc: code.len(),
            reg: mono,
        });
    }
    Ok(())
}

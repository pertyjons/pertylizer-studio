//! Lower stack code to register code.
use super::*;

/// Lower verified stack-IR [`Op`]s to 3-address [`RegOp`]s without allocating
/// scratch heap memory, emitting each `RegOp` via `emit`.
///
/// Register layout:
/// - `0..source_count`: inputs
/// - `source_count..source_count + scalar_const_count`: pre-loaded scalar constants
///   from `constants[scalar_const_base..]`
/// - `source_count + scalar_const_count..reg_count`: SSA temporaries
pub(crate) fn lower_to_reg_into(
    ops: &[Op],
    constants: &[f32],
    layout_in: RegLayout,
    mut emit: impl FnMut(RegOp),
) -> Result<(RegLayout, ScriptAdmissionMeta), RegVerifyError> {
    let usage = verify_stack(ops, None)?;
    let source_count = layout_in.source_count;
    let state_count = layout_in.state_count;
    let delay_count = layout_in.delay_count;
    let scalar_const_base = layout_in.scalar_const_base;
    let src_count = usize::from(source_count);
    let temp_reserve = MAX_STACK + MAX_LOCALS;
    if src_count > MAX_REGISTERS {
        return Err(RegVerifyError::RegisterOverflow);
    }
    let max_const_regs = MAX_REGISTERS.saturating_sub(src_count.saturating_add(temp_reserve));
    let base_usize = if constants.len() <= max_const_regs {
        0
    } else {
        usize::from(scalar_const_base).min(constants.len())
    };
    let avail_consts = constants.len().saturating_sub(base_usize);
    let const_count = avail_consts.min(max_const_regs);
    let temp_base = src_count + const_count;
    let mut max_reg_used = temp_base;

    let mut stack = [0u8; MAX_STACK];
    let mut sp = 0usize;
    let mut local_map = [0u8; MAX_LOCALS];
    let mut local_init = [false; MAX_LOCALS];
    let mut max_local = 0usize;
    let mut vm_work = 0u64;

    let checked_cell = |cell: u16, pc: usize| -> Result<u8, RegVerifyError> {
        if usize::from(cell) >= MAX_STATE {
            Err(RegVerifyError::OutOfRangeIndex { pc })
        } else {
            Ok(cell as u8)
        }
    };

    let alloc_reg = |stack: &[u8; MAX_STACK],
                     sp: usize,
                     local_map: &[u8; MAX_LOCALS],
                     local_init: &[bool; MAX_LOCALS],
                     max_used: &mut usize|
     -> Result<u8, RegVerifyError> {
        let mut in_use = [false; MAX_REGISTERS];
        for &r in &stack[..sp] {
            in_use[usize::from(r)] = true;
        }
        for i in 0..MAX_LOCALS {
            if local_init[i] {
                in_use[usize::from(local_map[i])] = true;
            }
        }
        for (r, &used) in in_use.iter().enumerate().skip(temp_base) {
            if !used {
                if r + 1 > *max_used {
                    *max_used = r + 1;
                }
                return Ok(r as u8);
            }
        }
        Err(RegVerifyError::RegisterOverflow)
    };

    for (pc, &op) in ops.iter().enumerate() {
        let extra = match op {
            Op::ScaleSnap { len, .. } => 3 * u64::from(len),
            _ => 0,
        };
        vm_work = vm_work.saturating_add(1 + extra);

        match op {
            Op::PushSource(i) => {
                let idx = usize::from(i);
                if idx >= src_count {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                stack[sp] = idx as u8;
                sp += 1;
            }
            Op::PushConst(i) => {
                let idx = usize::from(i);
                if idx >= base_usize && idx - base_usize < const_count {
                    stack[sp] = (src_count + (idx - base_usize)) as u8;
                    sp += 1;
                } else {
                    let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                    emit(RegOp::LoadConst { dst, idx: i });
                    stack[sp] = dst;
                    sp += 1;
                }
            }
            Op::StoreLocal(i) => {
                let idx = usize::from(i);
                if idx >= MAX_LOCALS {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                max_local = max_local.max(idx + 1);
                sp -= 1;
                local_map[idx] = stack[sp];
                local_init[idx] = true;
            }
            Op::LoadLocal(i) => {
                let idx = usize::from(i);
                if idx >= MAX_LOCALS {
                    return Err(RegVerifyError::OutOfRangeIndex { pc });
                }
                max_local = max_local.max(idx + 1);
                if !local_init[idx] {
                    // Explicit zero load if an uninitialized local is read.
                    let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                    emit(RegOp::LoadZero { dst });
                    stack[sp] = dst;
                    sp += 1;
                } else {
                    stack[sp] = local_map[idx];
                    sp += 1;
                }
            }
            Op::LoadState(cell) => {
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::LoadState {
                    dst,
                    cell: checked_cell(cell, pc)?,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::StoreState(cell) => {
                sp -= 1;
                emit(RegOp::StoreState {
                    cell: checked_cell(cell, pc)?,
                    src: stack[sp],
                });
            }
            Op::StoreOut(slot) => {
                sp -= 1;
                emit(RegOp::StoreOut {
                    slot,
                    src: stack[sp],
                });
            }
            Op::DelayWrite(delay) => {
                sp -= 1;
                emit(RegOp::DelayWrite {
                    delay,
                    src: stack[sp],
                });
            }
            Op::Add => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Add { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Sub => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Sub { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Mul => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Mul { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Div => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Div { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Rem => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Rem { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Eq => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Eq { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Ne => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Ne { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Lt => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Lt { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Gt => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Gt { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Le => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Le { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Ge => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Ge { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::And => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::And { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Or => {
                let b = stack[sp - 1];
                let a = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Or { dst, a, b });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Neg => {
                sp -= 1;
                let a = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Neg { dst, a });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Not => {
                sp -= 1;
                let a = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Not { dst, a });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Select => {
                let els = stack[sp - 1];
                let then = stack[sp - 2];
                let cond = stack[sp - 3];
                sp -= 3;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Select {
                    dst,
                    cond,
                    then,
                    els,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Call(func) => match func.arity() {
                1 => {
                    sp -= 1;
                    let a = stack[sp];
                    let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                    emit(RegOp::Call1 { dst, func, a });
                    stack[sp] = dst;
                    sp += 1;
                }
                2 => {
                    let b = stack[sp - 1];
                    let a = stack[sp - 2];
                    sp -= 2;
                    let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                    emit(RegOp::Call2 { dst, func, a, b });
                    stack[sp] = dst;
                    sp += 1;
                }
                _ => {
                    let c = stack[sp - 1];
                    let b = stack[sp - 2];
                    let a = stack[sp - 3];
                    sp -= 3;
                    let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                    emit(RegOp::Call3 { dst, func, a, b, c });
                    stack[sp] = dst;
                    sp += 1;
                }
            },
            Op::LagAlpha => {
                let rate = stack[sp - 1];
                let t = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::LagAlpha { dst, t, rate });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Lag(cell) => {
                let alpha = stack[sp - 1];
                let x = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Lag {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                    alpha,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Slew(cell) => {
                let down = stack[sp - 1];
                let up = stack[sp - 2];
                let x = stack[sp - 3];
                sp -= 3;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Slew {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                    up,
                    down,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Sah(cell) => {
                let trig = stack[sp - 1];
                let x = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Sah {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                    trig,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Accum(cell) => {
                sp -= 1;
                let x = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Accum {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::AccumReset(cell) => {
                let reset = stack[sp - 1];
                let x = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::AccumReset {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                    reset,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Delta(cell) => {
                sp -= 1;
                let x = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Delta {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Phasor(cell) => {
                sp -= 1;
                let rate = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Phasor {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    rate,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::PhasorSync(cell) => {
                let sync = stack[sp - 1];
                let rate = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::PhasorSync {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    rate,
                    sync,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Edge(cell) => {
                sp -= 1;
                let x = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Edge {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Counter(cell) => {
                sp -= 1;
                let trig = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Counter {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    trig,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Rand => {
                let hi = stack[sp - 1];
                let lo = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Rand { dst, lo, hi });
                stack[sp] = dst;
                sp += 1;
            }
            Op::RandSmooth(cell) => {
                sp -= 1;
                let rate = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::RandSmooth {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    rate,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Z1(cell) => {
                sp -= 1;
                let x = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Z1 {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::DcBlock(cell) => {
                sp -= 1;
                let x = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::DcBlock {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    x,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::DcBlockFixed { state, coeff_idx } => {
                let x = stack[sp - 1];
                let cidx = usize::from(coeff_idx);
                let coeff = if cidx >= base_usize && cidx - base_usize < const_count {
                    (src_count + (cidx - base_usize)) as u8
                } else {
                    let c = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                    emit(RegOp::LoadConst {
                        dst: c,
                        idx: coeff_idx,
                    });
                    c
                };
                sp -= 1;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::DcBlockFixed {
                    dst,
                    cell: checked_cell(state, pc)?,
                    x,
                    coeff,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::Pulse(cell) => {
                let div = stack[sp - 1];
                let beat = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::Pulse {
                    dst,
                    cell: checked_cell(cell, pc)?,
                    beat,
                    div,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::PulseNote => {
                let div = stack[sp - 1];
                let beat = stack[sp - 2];
                sp -= 2;
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::PulseNote { dst, beat, div });
                stack[sp] = dst;
                sp += 1;
            }
            Op::IndexConst { base, len } => {
                sp -= 1;
                let idx = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::IndexConst {
                    dst,
                    idx,
                    base,
                    len,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::TableLin { base, len } => {
                sp -= 1;
                let pos = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::TableLin {
                    dst,
                    pos,
                    base,
                    len,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::TableWrap { base, len } => {
                sp -= 1;
                let pos = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::TableWrap {
                    dst,
                    pos,
                    base,
                    len,
                });
                stack[sp] = dst;
                sp += 1;
            }
            Op::ScaleSnap { base, len } => {
                sp -= 1;
                let x = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::ScaleSnap { dst, x, base, len });
                stack[sp] = dst;
                sp += 1;
            }
            Op::DelayRead(delay) => {
                sp -= 1;
                let tap = stack[sp];
                let dst = alloc_reg(&stack, sp, &local_map, &local_init, &mut max_reg_used)?;
                emit(RegOp::DelayRead { dst, delay, tap });
                stack[sp] = dst;
                sp += 1;
            }
        }
    }

    let mono_reg = (sp > 0).then(|| stack[sp - 1]);
    let layout = RegLayout {
        source_count,
        state_count,
        delay_count,
        scalar_const_base: base_usize as u16,
        scalar_const_count: const_count as u8,
        mono_reg,
        reg_count: max_reg_used as u16,
    };
    let admission = ScriptAdmissionMeta {
        logical_instructions: u16::try_from(ops.len()).unwrap_or(u16::MAX),
        max_stack_depth: u8::try_from(usage.max_depth).unwrap_or(u8::MAX),
        logical_locals: u8::try_from(max_local).unwrap_or(u8::MAX),
        vm_work_units: vm_work,
    };
    Ok((layout, admission))
}

/// Convenience allocating wrapper over `lower_to_reg_into` + [`verify_reg_code`].
pub fn lower_to_reg(
    ops: &[Op],
    constants: &[f32],
    source_count: u16,
    state_count: u16,
    scalar_const_base: u16,
) -> Result<(Vec<RegOp>, RegLayout, ScriptAdmissionMeta), RegVerifyError> {
    let mut code = Vec::with_capacity(ops.len());
    let (layout, admission) = lower_to_reg_into(
        ops,
        constants,
        RegLayout {
            source_count,
            state_count,
            scalar_const_base,
            ..RegLayout::default()
        },
        |op| code.push(op),
    )?;
    verify_reg_code(&code, layout, constants.len())?;
    Ok((code, layout, admission))
}

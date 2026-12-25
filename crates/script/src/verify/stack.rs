//! Stack effects and stack verification.
use super::*;

impl Op {
    /// Operand-stack effect `(pops, pushes)` of this instruction.
    /// Single source of truth shared by the compiler verifier and Core V2 admission.
    #[must_use]
    pub fn stack_effect(self) -> (usize, usize) {
        match self {
            Self::PushConst(_) | Self::PushSource(_) | Self::LoadLocal(_) | Self::LoadState(_) => {
                (0, 1)
            }
            Self::StoreLocal(_) | Self::StoreState(_) | Self::StoreOut(_) | Self::DelayWrite(_) => {
                (1, 0)
            }
            Self::Call(function) => (function.arity(), 1),
            Self::Select | Self::Slew(_) => (3, 1),
            Self::Add
            | Self::Sub
            | Self::Mul
            | Self::Div
            | Self::Rem
            | Self::Eq
            | Self::Ne
            | Self::Lt
            | Self::Gt
            | Self::Le
            | Self::Ge
            | Self::And
            | Self::Or
            | Self::LagAlpha
            | Self::Lag(_)
            | Self::Sah(_)
            | Self::AccumReset(_)
            | Self::PhasorSync(_)
            | Self::Rand
            | Self::Pulse(_)
            | Self::PulseNote => (2, 1),
            Self::IndexConst { .. }
            | Self::Neg
            | Self::Not
            | Self::Accum(_)
            | Self::Delta(_)
            | Self::Phasor(_)
            | Self::Edge(_)
            | Self::Counter(_)
            | Self::RandSmooth(_)
            | Self::TableLin { .. }
            | Self::TableWrap { .. }
            | Self::ScaleSnap { .. }
            | Self::Z1(_)
            | Self::DcBlock(_)
            | Self::DcBlockFixed { .. }
            | Self::DelayRead(_) => (1, 1),
        }
    }
}

/// Verified stack usage summary for one bytecode sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct StackUsage {
    pub max_depth: usize,
    pub final_depth: usize,
}

/// Bytecode evaluation-stack verification error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StackVerifyError {
    #[error("bytecode underflows evaluation stack at instruction {pc}")]
    Underflow { pc: usize },
    #[error("script exceeds evaluation stack depth ({depth} > {limit})")]
    Overflow { depth: usize, limit: usize },
    #[error("bytecode ends with evaluation stack depth {actual} (expected {expected})")]
    FinalDepth { actual: usize, expected: usize },
}

/// Verify evaluation-stack safety (no underflow, peak depth `<= MAX_STACK`, and
/// optional exact terminal stack depth) over `code`.
pub fn verify_stack(
    code: &[Op],
    expected_final: Option<usize>,
) -> Result<StackUsage, StackVerifyError> {
    let mut depth = 0usize;
    let mut max_depth = 0usize;
    for (pc, op) in code.iter().enumerate() {
        let (pops, pushes) = op.stack_effect();
        if depth < pops {
            return Err(StackVerifyError::Underflow { pc });
        }
        depth = depth - pops + pushes;
        if depth > MAX_STACK {
            return Err(StackVerifyError::Overflow {
                depth,
                limit: MAX_STACK,
            });
        }
        max_depth = max_depth.max(depth);
    }
    if let Some(expected) = expected_final
        && depth != expected
    {
        return Err(StackVerifyError::FinalDepth {
            actual: depth,
            expected,
        });
    }
    Ok(StackUsage {
        max_depth,
        final_depth: depth,
    })
}

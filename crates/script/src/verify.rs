//! Authoritative off-thread bytecode stack verifier for YAMS.
//!
//! Kept outside `bytecode.rs` so error-derive attributes stay out of the
//! real-time VM region scanned by `render_loop_purity`.

use crate::bytecode::{
    MAX_DELAYS, MAX_LOCALS, MAX_REGISTERS, MAX_STACK, MAX_STATE, Op, RegLayout, RegOp,
    ScriptAdmissionMeta,
};

mod lowering;
pub use lowering::*;
mod registers;
pub use registers::*;
mod stack;
pub use stack::*;

#[cfg(test)]
mod tests;

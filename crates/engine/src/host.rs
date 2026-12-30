//! Playback sessions and live input over a compiled plan.
//!
//! The engine opens no device. A caller owns the output and pulls blocks from here.

pub mod live;
pub mod session;

use crate::diagnostics::CompileError;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Process-wide identity of a session or an input source, minted independently of
/// renderer epochs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ConnectionGeneration(u64);

impl ConnectionGeneration {
    /// An identity that nothing else in the process has.
    pub fn issue() -> Result<Self, HostError> {
        NEXT_GENERATION
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
                last.checked_add(1)
            })
            .map(|last| Self(last + 1))
            .map_err(|_| HostError::GenerationExhausted)
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Error)]
pub enum HostError {
    #[error(transparent)]
    Session(#[from] session::SessionError),
    #[error("connection generation space exhausted")]
    GenerationExhausted,
    #[error("plan preparation failed: {0}")]
    Compile(#[from] CompileError),
}

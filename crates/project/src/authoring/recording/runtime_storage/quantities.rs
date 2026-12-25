//! Runtime storage quantities, snapshots and errors.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RuntimeBytes(pub(super) u64);
impl RuntimeBytes {
    pub const fn new(bytes: u64) -> Self {
        Self(bytes)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeProgramLimit(pub(super) u8);
impl RuntimeProgramLimit {
    pub fn try_new(programs: u8) -> Result<Self, RuntimeStorageError> {
        if (1..=3).contains(&programs) {
            Ok(Self(programs))
        } else {
            Err(RuntimeStorageError::ProgramLimit)
        }
    }
    pub const fn get(self) -> u8 {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeStorageLimits {
    pub bytes: RuntimeBytes,
    pub programs: RuntimeProgramLimit,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeProgramStage {
    Pending,
    Live,
    Retiring,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeStorageHealth {
    Healthy,
    Poisoned,
    Inconsistent,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeDiagnosticLoanCount(pub(super) usize);
impl RuntimeDiagnosticLoanCount {
    pub const fn get(self) -> usize {
        self.0
    }
}
/// Number of immutable confirmation bodies whose byte loans remain live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeConfirmationLoanCount(pub(super) usize);
impl RuntimeConfirmationLoanCount {
    pub const fn get(self) -> usize {
        self.0
    }
}
/// Independently retained runtime owners, without a program-slot lifetime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeBackingLoanCount(pub(super) usize);
impl RuntimeBackingLoanCount {
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeStorageSnapshot {
    pub charged: RuntimeBytes,
    pub diagnostics: RuntimeBytes,
    pub diagnostic_loans: RuntimeDiagnosticLoanCount,
    pub confirmations: RuntimeBytes,
    pub confirmation_loans: RuntimeConfirmationLoanCount,
    pub backing: RuntimeBytes,
    pub backing_loans: RuntimeBackingLoanCount,
    pub pending: bool,
    pub live: bool,
    pub retiring: bool,
    pub health: RuntimeStorageHealth,
}
impl RuntimeStorageSnapshot {
    pub const fn is_empty(self) -> bool {
        !self.pending
            && !self.live
            && !self.retiring
            && self.charged.0 == 0
            && self.diagnostic_loans.0 == 0
            && self.confirmation_loans.0 == 0
            && self.backing.0 == 0
            && self.backing_loans.0 == 0
            && matches!(self.health, RuntimeStorageHealth::Healthy)
    }
    /// Program and independent runtime backing ownership is gone. Diagnostic
    /// payloads and immutable confirmation observations may remain in readers
    /// and stay charged. This observes the entire ledger; a host sharing it with
    /// unrelated runtime owners must observe its own custody for local closure.
    pub const fn programs_released(self) -> bool {
        !self.pending
            && !self.live
            && !self.retiring
            && self.backing.0 == 0
            && self.backing_loans.0 == 0
            && match self.diagnostics.0.checked_add(self.confirmations.0) {
                Some(read_bytes) => self.charged.0 == read_bytes,
                None => false,
            }
            && matches!(self.health, RuntimeStorageHealth::Healthy)
    }
}
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RuntimeStorageError {
    #[error("runtime program limit must be between one and three")]
    ProgramLimit,
    #[error("runtime storage layout arithmetic overflow")]
    Overflow,
    #[error("runtime byte requirement {required:?} exceeds available {available:?}")]
    Bytes {
        required: RuntimeBytes,
        available: RuntimeBytes,
    },
    #[error("runtime program role {0:?} is still retained")]
    RoleBusy(RuntimeProgramStage),
    #[error("runtime program count limit is exhausted")]
    Programs,
    #[error("runtime storage ledger is poisoned")]
    Poisoned,
    #[error("runtime storage ledger is inconsistent")]
    Inconsistent,
    #[error("runtime reservation does not belong to the current pending program")]
    NotPending,
}

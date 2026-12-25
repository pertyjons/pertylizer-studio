//! Memory, diagnostic, confirmation and backing reservations.
use super::*;

/// Native storage remains charged even if the corresponding program is dropped.
/// The private host must destroy its actual native owners before this reservation.
#[must_use]
pub struct RuntimeMemoryReservation {
    pub(super) lease: Lease,
}
impl RuntimeMemoryReservation {
    pub fn charged_bytes(&self) -> RuntimeBytes {
        RuntimeBytes(self.lease.bytes)
    }
    pub fn reserve_more(&mut self, bytes: RuntimeBytes) -> Result<(), RuntimeStorageError> {
        self.lease.grow(bytes)
    }
}

/// Cold byte-only entitlement for one diagnostic payload. It never owns or
/// promotes a program slot. Owners must destroy their data before this value.
#[must_use]
pub struct RuntimeDiagnosticReservation {
    pub(super) shared: Arc<Shared>,
    pub(super) bytes: u64,
}
impl RuntimeDiagnosticReservation {
    pub const fn charged_bytes(&self) -> RuntimeBytes {
        RuntimeBytes(self.bytes)
    }
}
impl std::fmt::Debug for RuntimeDiagnosticReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeDiagnosticReservation")
            .field("bytes", &self.charged_bytes())
            .finish()
    }
}
impl Drop for RuntimeDiagnosticReservation {
    fn drop(&mut self) {
        let mut state = match self.shared.state.lock() {
            Ok(state) => state,
            Err(error) => error.into_inner(),
        };
        let Some(members) = state.diagnostic_members.0.checked_sub(1) else {
            state.inconsistent = true;
            return;
        };
        let Some(diagnostic_bytes) = state.diagnostic_bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        let Some(total) = state.bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        if (members == 0) != (diagnostic_bytes == 0) {
            state.inconsistent = true;
            return;
        }
        state.diagnostic_members = RuntimeDiagnosticLoanCount(members);
        state.diagnostic_bytes = diagnostic_bytes;
        state.bytes = total;
    }
}

/// A non-duplicable byte loan, held inside one shared immutable read body.
/// It retains no program role; the data must be destroyed before this loan.
#[must_use]
pub struct RuntimeConfirmationReservation {
    pub(super) shared: Arc<Shared>,
    pub(super) bytes: u64,
}
impl RuntimeConfirmationReservation {
    pub const fn charged_bytes(&self) -> RuntimeBytes {
        RuntimeBytes(self.bytes)
    }
}
impl std::fmt::Debug for RuntimeConfirmationReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeConfirmationReservation")
            .field("bytes", &self.charged_bytes())
            .finish()
    }
}
impl Drop for RuntimeConfirmationReservation {
    fn drop(&mut self) {
        let mut state = match self.shared.state.lock() {
            Ok(state) => state,
            Err(error) => error.into_inner(),
        };
        let Some(members) = state.confirmation_members.0.checked_sub(1) else {
            state.inconsistent = true;
            return;
        };
        let Some(bytes) = state.confirmation_bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        let Some(total) = state.bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        if (members == 0) != (bytes == 0) {
            state.inconsistent = true;
            return;
        }
        state.confirmation_members = RuntimeConfirmationLoanCount(members);
        state.confirmation_bytes = bytes;
        state.bytes = total;
    }
}

/// A non-duplicable cold loan for a retained runtime owner or returned report.
/// It keeps no program slot alive. It must live inside the trusted host's
/// ownership wrapper, after its data fields, and must never be dropped on audio.
#[must_use]
pub struct RuntimeBackingReservation {
    pub(super) shared: Arc<Shared>,
    pub(super) bytes: u64,
    pub(super) payload: RuntimeBytes,
}
impl RuntimeBackingReservation {
    /// The payload bound plus this inline reservation header, before allocation.
    pub fn required_bytes(payload: RuntimeBytes) -> Result<RuntimeBytes, RuntimeStorageError> {
        payload
            .0
            .checked_add(header::<Self>()?)
            .map(RuntimeBytes)
            .ok_or(RuntimeStorageError::Overflow)
    }
    pub const fn charged_bytes(&self) -> RuntimeBytes {
        RuntimeBytes(self.bytes)
    }
    /// The caller's backing allowance, excluding this reservation's own header.
    pub const fn payload_bytes(&self) -> RuntimeBytes {
        self.payload
    }
}
impl std::fmt::Debug for RuntimeBackingReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeBackingReservation")
            .field("bytes", &self.charged_bytes())
            .finish()
    }
}
impl Drop for RuntimeBackingReservation {
    fn drop(&mut self) {
        let mut state = match self.shared.state.lock() {
            Ok(state) => state,
            Err(error) => error.into_inner(),
        };
        let Some(members) = state.backing_members.0.checked_sub(1) else {
            state.inconsistent = true;
            return;
        };
        let Some(backing) = state.backing_bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        let Some(total) = state.bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        if (members == 0) != (backing == 0) {
            state.inconsistent = true;
            return;
        }
        state.backing_members = RuntimeBackingLoanCount(members);
        state.backing_bytes = backing;
        state.bytes = total;
    }
}

//! Cold program/native storage entitlements. This ledger is not an allocation
//! inspector or native-source proof: the private host must establish every heap
//! quote before constructing its buffers. Never use these locks or drop these
//! reservations on the real-time path.
use std::{
    marker::PhantomData,
    sync::{Arc, Mutex, MutexGuard},
};
use thiserror::Error;

mod ledger;
use ledger::*;
mod loans;
pub use loans::*;
mod program;
pub use program::*;
mod quantities;
pub use quantities::*;
/// Cloneable access to one immutable aggregate limit. Cloning never duplicates
/// a program reservation or creates a new budget.
#[derive(Clone)]
#[must_use]
pub struct RuntimeStorage {
    shared: Arc<Shared>,
}
impl RuntimeStorage {
    pub fn new(limits: RuntimeStorageLimits) -> Self {
        Self {
            shared: Arc::new(Shared {
                limits,
                state: Mutex::new(State {
                    slots: [Slot::EMPTY; 3],
                    bytes: 0,
                    diagnostic_bytes: 0,
                    diagnostic_members: RuntimeDiagnosticLoanCount(0),
                    confirmation_bytes: 0,
                    confirmation_members: RuntimeConfirmationLoanCount(0),
                    backing_bytes: 0,
                    backing_members: RuntimeBackingLoanCount(0),
                    inconsistent: false,
                }),
            }),
        }
    }
    pub fn limits(&self) -> RuntimeStorageLimits {
        self.shared.limits
    }
    /// Ledger identity, independent of equal numeric limits or current balances.
    #[must_use]
    pub fn shares_ledger(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
    pub fn owns_reservation<T>(&self, reservation: &ProgramStorageReservation<T>) -> bool {
        Arc::ptr_eq(&self.shared, &reservation.lease.shared)
    }
    pub fn owns_program<T>(&self, program: &RetainedRuntimeProgram<T>) -> bool {
        self.owns_reservation(&program.reservation)
    }
    /// Fixed Rust storage to include in the recording backend's base charge.
    /// Allocator bookkeeping is outside this payload/capacity accounting.
    pub fn fixed_bytes() -> Result<RuntimeBytes, RuntimeStorageError> {
        // Shared payload, two shared-ownership words and the public handle.
        // This is conservative Rust storage, not an allocator/RSS measurement.
        let ownership = header::<Arc<Shared>>()?
            .checked_mul(2)
            .ok_or(RuntimeStorageError::Overflow)?;
        let shared = header::<Shared>()?;
        let handle = header::<Self>()?;
        Ok(RuntimeBytes(
            shared
                .checked_add(ownership)
                .and_then(|n| n.checked_add(handle))
                .ok_or(RuntimeStorageError::Overflow)?,
        ))
    }
    /// Reserve before invoking the builder. The builder runs cold, outside the
    /// ledger lock, and must keep every heap capacity within its quote. A
    /// fallible compiler can use a Result payload: its error storage then stays
    /// charged until the retained result is destroyed too.
    pub fn build_program<T, F>(
        &self,
        heap: RuntimeBytes,
        build: F,
    ) -> Result<RetainedRuntimeProgram<T>, RuntimeStorageError>
    where
        F: FnOnce(&mut ProgramStorageReservation<T>) -> T,
    {
        let mut reservation = self.reserve_program::<T>(heap)?;
        let payload = build(&mut reservation);
        Ok(reservation.retain(payload))
    }
    pub fn snapshot(&self) -> RuntimeStorageSnapshot {
        // Poison remains visible. Observation never repairs or empties the state.
        let (state, poisoned) = match self.shared.state.lock() {
            Ok(s) => (s, false),
            Err(e) => (e.into_inner(), true),
        };
        let has = |stage| state.slots.iter().any(|s| s.stage == Some(stage));
        RuntimeStorageSnapshot {
            charged: RuntimeBytes(state.bytes),
            diagnostics: RuntimeBytes(state.diagnostic_bytes),
            diagnostic_loans: state.diagnostic_members,
            confirmations: RuntimeBytes(state.confirmation_bytes),
            confirmation_loans: state.confirmation_members,
            backing: RuntimeBytes(state.backing_bytes),
            backing_loans: state.backing_members,
            pending: has(RuntimeProgramStage::Pending),
            live: has(RuntimeProgramStage::Live),
            retiring: has(RuntimeProgramStage::Retiring),
            health: if state.inconsistent
                || ((state.diagnostic_members.0 == 0) != (state.diagnostic_bytes == 0))
                || ((state.confirmation_members.0 == 0) != (state.confirmation_bytes == 0))
                || ((state.backing_members.0 == 0) != (state.backing_bytes == 0))
            {
                RuntimeStorageHealth::Inconsistent
            } else if poisoned {
                RuntimeStorageHealth::Poisoned
            } else {
                RuntimeStorageHealth::Healthy
            },
        }
    }
    /// Cold diagnostic storage uses the same total byte limit without retaining
    /// a program role. This low-level loan alone certifies no payload or source;
    /// a trusted constructor must establish the complete backing before use.
    pub fn reserve_diagnostic(
        &self,
        payload: RuntimeBytes,
    ) -> Result<RuntimeDiagnosticReservation, RuntimeStorageError> {
        let bytes = payload
            .0
            .checked_add(header::<RuntimeDiagnosticReservation>()?)
            .ok_or(RuntimeStorageError::Overflow)?;
        let mut state = self.shared.lock()?;
        let members = state
            .diagnostic_members
            .0
            .checked_add(1)
            .ok_or(RuntimeStorageError::Overflow)?;
        let diagnostic_bytes = state
            .diagnostic_bytes
            .checked_add(bytes)
            .ok_or(RuntimeStorageError::Overflow)?;
        let total = self.shared.add_bytes(&state, bytes)?;
        state.diagnostic_members = RuntimeDiagnosticLoanCount(members);
        state.diagnostic_bytes = diagnostic_bytes;
        state.bytes = total;
        drop(state);
        Ok(RuntimeDiagnosticReservation {
            shared: Arc::clone(&self.shared),
            bytes,
        })
    }
    /// Cold byte-only loan for one immutable confirmation observation. This
    /// establishes accounting only; it never certifies a native acknowledgement.
    pub fn reserve_confirmation(
        &self,
        payload: RuntimeBytes,
    ) -> Result<RuntimeConfirmationReservation, RuntimeStorageError> {
        let bytes = payload
            .0
            .checked_add(header::<RuntimeConfirmationReservation>()?)
            .ok_or(RuntimeStorageError::Overflow)?;
        let mut state = self.shared.lock()?;
        let members = state
            .confirmation_members
            .0
            .checked_add(1)
            .ok_or(RuntimeStorageError::Overflow)?;
        let confirmation_bytes = state
            .confirmation_bytes
            .checked_add(bytes)
            .ok_or(RuntimeStorageError::Overflow)?;
        let total = self.shared.add_bytes(&state, bytes)?;
        state.confirmation_members = RuntimeConfirmationLoanCount(members);
        state.confirmation_bytes = confirmation_bytes;
        state.bytes = total;
        drop(state);
        Ok(RuntimeConfirmationReservation {
            shared: Arc::clone(&self.shared),
            bytes,
        })
    }
    pub fn owns_confirmation(&self, reservation: &RuntimeConfirmationReservation) -> bool {
        Arc::ptr_eq(&self.shared, &reservation.shared)
    }
    /// Reserve cold backing independently of program roles, before creating or
    /// taking its actual owners. The trusted host must keep those owners within
    /// the payload bound and destroy them before this loan. This is accounting,
    /// not an owner, admission proof, or permission to allocate on audio.
    pub fn reserve_backing(
        &self,
        payload: RuntimeBytes,
    ) -> Result<RuntimeBackingReservation, RuntimeStorageError> {
        let bytes = RuntimeBackingReservation::required_bytes(payload)?.0;
        let mut state = self.shared.lock()?;
        let members = state
            .backing_members
            .0
            .checked_add(1)
            .ok_or(RuntimeStorageError::Overflow)?;
        let backing = state
            .backing_bytes
            .checked_add(bytes)
            .ok_or(RuntimeStorageError::Overflow)?;
        let total = self.shared.add_bytes(&state, bytes)?;
        state.backing_members = RuntimeBackingLoanCount(members);
        state.backing_bytes = backing;
        state.bytes = total;
        drop(state);
        Ok(RuntimeBackingReservation {
            shared: Arc::clone(&self.shared),
            bytes,
            payload,
        })
    }
    pub fn owns_backing(&self, reservation: &RuntimeBackingReservation) -> bool {
        Arc::ptr_eq(&self.shared, &reservation.shared)
    }
    /// Reserve the full inline wrapper header plus an independently justified
    /// heap quote BEFORE constructing T's heap storage. Allocator bookkeeping is
    /// excluded. A qualified private host keeps RetainedRuntimeProgram inline;
    /// any external box/container needs its own retained charge.
    pub fn reserve_program<T>(
        &self,
        heap: RuntimeBytes,
    ) -> Result<ProgramStorageReservation<T>, RuntimeStorageError> {
        let bytes = heap
            .0
            .checked_add(header::<RetainedRuntimeProgram<T>>()?)
            .ok_or(RuntimeStorageError::Overflow)?;
        let mut state = self.shared.lock()?;
        if state
            .slots
            .iter()
            .any(|s| s.stage == Some(RuntimeProgramStage::Pending))
        {
            return Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Pending));
        }
        let occupied = state.slots.iter().filter(|s| s.stage.is_some()).count();
        if occupied >= usize::from(self.shared.limits.programs.0) {
            return Err(RuntimeStorageError::Programs);
        }
        let index = state
            .slots
            .iter()
            .position(|s| s.stage.is_none())
            .ok_or(RuntimeStorageError::Programs)?;
        let generation = state.slots[index]
            .generation
            .checked_add(1)
            .ok_or(RuntimeStorageError::Overflow)?;
        let total = self.shared.add_bytes(&state, bytes)?;
        state.slots[index] = Slot {
            generation,
            stage: Some(RuntimeProgramStage::Pending),
            members: 1,
            bytes,
        };
        state.bytes = total;
        drop(state);
        Ok(ProgramStorageReservation {
            lease: Lease {
                shared: Arc::clone(&self.shared),
                token: SlotToken { index, generation },
                bytes,
            },
            payload: PhantomData,
        })
    }
}

#[cfg(test)]
mod tests;

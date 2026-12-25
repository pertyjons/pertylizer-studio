//! Shared ledger state behind every reservation.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) struct SlotToken {
    pub(super) index: usize,
    pub(super) generation: u64,
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Slot {
    pub(super) generation: u64,
    pub(super) stage: Option<RuntimeProgramStage>,
    pub(super) members: usize,
    pub(super) bytes: u64,
}
impl Slot {
    pub(super) const EMPTY: Self = Self {
        generation: 0,
        stage: None,
        members: 0,
        bytes: 0,
    };
}
pub(super) struct State {
    pub(super) slots: [Slot; 3],
    pub(super) bytes: u64,
    pub(super) diagnostic_bytes: u64,
    pub(super) diagnostic_members: RuntimeDiagnosticLoanCount,
    pub(super) confirmation_bytes: u64,
    pub(super) confirmation_members: RuntimeConfirmationLoanCount,
    pub(super) backing_bytes: u64,
    pub(super) backing_members: RuntimeBackingLoanCount,
    pub(super) inconsistent: bool,
}
pub(super) struct Shared {
    pub(super) limits: RuntimeStorageLimits,
    pub(super) state: Mutex<State>,
}
impl Shared {
    pub(super) fn lock(&self) -> Result<MutexGuard<'_, State>, RuntimeStorageError> {
        let state = self
            .state
            .lock()
            .map_err(|_| RuntimeStorageError::Poisoned)?;
        if state.inconsistent
            || ((state.diagnostic_members.0 == 0) != (state.diagnostic_bytes == 0))
            || ((state.confirmation_members.0 == 0) != (state.confirmation_bytes == 0))
            || ((state.backing_members.0 == 0) != (state.backing_bytes == 0))
        {
            Err(RuntimeStorageError::Inconsistent)
        } else {
            Ok(state)
        }
    }
    pub(super) fn add_bytes(&self, state: &State, bytes: u64) -> Result<u64, RuntimeStorageError> {
        let total = state
            .bytes
            .checked_add(bytes)
            .ok_or(RuntimeStorageError::Overflow)?;
        if total > self.limits.bytes.0 {
            return Err(RuntimeStorageError::Bytes {
                required: RuntimeBytes(bytes),
                available: RuntimeBytes(self.limits.bytes.0 - state.bytes),
            });
        }
        Ok(total)
    }
    pub(super) fn supplement(
        self: &Arc<Self>,
        token: SlotToken,
        payload: RuntimeBytes,
    ) -> Result<RuntimeMemoryReservation, RuntimeStorageError> {
        let bytes = payload
            .0
            .checked_add(header::<RuntimeMemoryReservation>()?)
            .ok_or(RuntimeStorageError::Overflow)?;
        let mut state = self.lock()?;
        let slot = state
            .slots
            .get(token.index)
            .filter(|s| s.generation == token.generation && s.stage.is_some())
            .ok_or(RuntimeStorageError::Inconsistent)?;
        let members = slot
            .members
            .checked_add(1)
            .ok_or(RuntimeStorageError::Overflow)?;
        let slot_bytes = slot
            .bytes
            .checked_add(bytes)
            .ok_or(RuntimeStorageError::Overflow)?;
        let total = self.add_bytes(&state, bytes)?;
        state.slots[token.index].members = members;
        state.slots[token.index].bytes = slot_bytes;
        state.bytes = total;
        drop(state);
        Ok(RuntimeMemoryReservation {
            lease: Lease {
                shared: Arc::clone(self),
                token,
                bytes,
            },
        })
    }
}
pub(super) fn header<T>() -> Result<u64, RuntimeStorageError> {
    u64::try_from(size_of::<T>()).map_err(|_| RuntimeStorageError::Overflow)
}

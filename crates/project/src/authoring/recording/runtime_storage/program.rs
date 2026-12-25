//! Program leases, reservations and retained programs.
use super::*;

pub(super) struct Lease {
    pub(super) shared: Arc<Shared>,
    pub(super) token: SlotToken,
    pub(super) bytes: u64,
}
impl Lease {
    pub(super) fn grow(&mut self, bytes: RuntimeBytes) -> Result<(), RuntimeStorageError> {
        let mut state = self.shared.lock()?;
        let slot = state
            .slots
            .get(self.token.index)
            .filter(|s| s.generation == self.token.generation && s.stage.is_some())
            .ok_or(RuntimeStorageError::Inconsistent)?;
        let slot_bytes = slot
            .bytes
            .checked_add(bytes.0)
            .ok_or(RuntimeStorageError::Overflow)?;
        let own_bytes = self
            .bytes
            .checked_add(bytes.0)
            .ok_or(RuntimeStorageError::Overflow)?;
        let total = self.shared.add_bytes(&state, bytes.0)?;
        state.slots[self.token.index].bytes = slot_bytes;
        state.bytes = total;
        self.bytes = own_bytes;
        Ok(())
    }
    fn check_pending(&self, state: &State) -> Result<(), RuntimeStorageError> {
        let pending = state.slots.get(self.token.index).is_some_and(|s| {
            s.generation == self.token.generation && s.stage == Some(RuntimeProgramStage::Pending)
        });
        if !pending {
            return Err(RuntimeStorageError::NotPending);
        }
        if state
            .slots
            .iter()
            .any(|s| s.stage == Some(RuntimeProgramStage::Retiring))
        {
            return Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Retiring));
        }
        Ok(())
    }
    fn preflight(&self) -> Result<(), RuntimeStorageError> {
        let state = self.shared.lock()?;
        self.check_pending(&state)
    }
    fn promote(&mut self) -> Result<(), RuntimeStorageError> {
        let mut state = self.shared.lock()?;
        self.check_pending(&state)?;
        for slot in &mut state.slots {
            if slot.stage == Some(RuntimeProgramStage::Live) {
                slot.stage = Some(RuntimeProgramStage::Retiring);
            }
        }
        state.slots[self.token.index].stage = Some(RuntimeProgramStage::Live);
        Ok(())
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        // No user code runs under this lock. All normal mutations commit only
        // after checked arithmetic; poison stays reported and blocks admission.
        let mut state = match self.shared.state.lock() {
            Ok(s) => s,
            Err(e) => e.into_inner(),
        };
        let Some(slot) = state
            .slots
            .get(self.token.index)
            .filter(|s| s.generation == self.token.generation && s.stage.is_some())
        else {
            state.inconsistent = true;
            return;
        };
        let Some(members) = slot.members.checked_sub(1) else {
            state.inconsistent = true;
            return;
        };
        let Some(slot_bytes) = slot.bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        let Some(total) = state.bytes.checked_sub(self.bytes) else {
            state.inconsistent = true;
            return;
        };
        if members == 0 && slot_bytes != 0 {
            state.inconsistent = true;
            return;
        }
        state.slots[self.token.index].members = members;
        state.slots[self.token.index].bytes = slot_bytes;
        if members == 0 {
            state.slots[self.token.index].stage = None;
        }
        state.bytes = total;
    }
}
/// Typed, non-cloneable pre-compilation entitlement. Not native-source evidence.
#[must_use]
pub struct ProgramStorageReservation<T> {
    pub(super) lease: Lease,
    pub(super) payload: PhantomData<fn() -> T>,
}
impl<T> ProgramStorageReservation<T> {
    pub fn reserve_more_heap(&mut self, bytes: RuntimeBytes) -> Result<(), RuntimeStorageError> {
        self.lease.grow(bytes)
    }
    pub fn charged_bytes(&self) -> RuntimeBytes {
        RuntimeBytes(self.lease.bytes)
    }
    /// Call only after every owned payload/capacity fits the reserved quote.
    #[must_use = "retain the payload together with its storage entitlement"]
    pub fn retain(self, payload: T) -> RetainedRuntimeProgram<T> {
        RetainedRuntimeProgram {
            payload,
            reservation: self,
        }
    }
}
/// Payload is destroyed before its credit. No owned extraction or mutable T
/// access is exposed; the selected host's compiler and wrappers remain private.
#[must_use]
pub struct RetainedRuntimeProgram<T> {
    payload: T,
    pub(super) reservation: ProgramStorageReservation<T>,
}
impl<T> RetainedRuntimeProgram<T> {
    pub const fn payload(&self) -> &T {
        &self.payload
    }
    pub fn charged_bytes(&self) -> RuntimeBytes {
        self.reservation.charged_bytes()
    }
    pub fn reserve_native(
        &self,
        owned_bytes: RuntimeBytes,
    ) -> Result<RuntimeMemoryReservation, RuntimeStorageError> {
        self.reservation
            .lease
            .shared
            .supplement(self.reservation.lease.token, owned_bytes)
    }
    /// Cold accounting preflight before taking an activation token or preparing
    /// native owners. Actual native eligibility and adoption are separate laws.
    pub fn check_activation_slot(&self) -> Result<(), RuntimeStorageError> {
        self.reservation.lease.preflight()
    }
    /// Cold accounting transition after actual adoption. Preflight Retiring
    /// readiness BEFORE native preparation; this method is not an adoption proof.
    pub fn promote_live(&mut self) -> Result<(), RuntimeStorageError> {
        self.reservation.lease.promote()
    }
}

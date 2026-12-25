//! Immutable acknowledgement observations, separate from the unique fault notice.
use super::{
    CompilationSequence, ConfirmedActivation, RuntimeObservation, RuntimeOwnerIdentity,
    RuntimeSessionId, Work,
};
use crate::authoring::{
    recording::{
        RuntimeBytes, RuntimeConfirmationReservation, RuntimeStorage, RuntimeStorageError,
    },
    revision::ProjectRevision,
};
use std::{alloc::Layout, sync::Arc, sync::atomic::AtomicUsize};
use thiserror::Error;

#[derive(Debug)]
struct ConfirmationFacts {
    owner: RuntimeOwnerIdentity,
    session: RuntimeSessionId,
    work: Work,
    // Facts and their identity view are destroyed before their byte loan.
    reservation: Option<RuntimeConfirmationReservation>,
}

/// Shared read facts only. Neither a native-source certificate nor the unique
/// capability used to report an unavailable activation. Clones keep the original
/// body's byte loan alive; no read view can recreate that report capability.
///
/// ```compile_fail
/// use perty_project::authoring::compilation::{ConfirmationView, ConfirmedActivation};
/// fn report(view: ConfirmationView) -> ConfirmedActivation { view.into_notice() }
/// ```
#[derive(Debug, Clone)]
#[must_use]
pub struct ConfirmationView(Arc<ConfirmationFacts>);
impl ConfirmationView {
    pub fn owner_identity(&self) -> &RuntimeOwnerIdentity {
        &self.0.owner
    }
    pub fn session(&self) -> RuntimeSessionId {
        self.0.session
    }
    pub fn sequence(&self) -> CompilationSequence {
        self.0.work.sequence
    }
    pub fn revision(&self) -> ProjectRevision {
        self.0.work.revision
    }
    pub fn matches(&self, observation: &RuntimeObservation) -> bool {
        !observation.ended
            && self.0.owner == observation.owner
            && self.0.session == observation.session
            && Some(self.0.work.sequence) == observation.audible_sequence
            && Some(self.0.work.revision) == observation.audible
    }
    pub fn same_observation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    /// Accounting provenance only. A native host must additionally check its
    /// original arm observation, actual plan/epoch, source and custody itself.
    pub fn is_charged_to(&self, storage: &RuntimeStorage) -> bool {
        self.0
            .reservation
            .as_ref()
            .is_some_and(|loan| storage.owns_confirmation(loan))
    }
    /// Independent supported-build body/identity/ledger backing view. Wrapper
    /// headers are separate. No allocator metadata or native authority is priced.
    pub fn backing_bytes() -> Result<RuntimeBytes, RuntimeStorageError> {
        let body = Layout::new::<[AtomicUsize; 2]>()
            .extend(Layout::new::<ConfirmationFacts>())
            .map_err(|_| RuntimeStorageError::Overflow)?
            .0
            .pad_to_align()
            .size();
        let body = u64::try_from(body).map_err(|_| RuntimeStorageError::Overflow)?;
        let ledger = RuntimeStorage::fixed_bytes()?.as_u64();
        let bytes = body
            .checked_add(RuntimeOwnerIdentity::backing_bytes()?.as_u64())
            .and_then(|n| n.checked_add(ledger))
            .ok_or(RuntimeStorageError::Overflow)?;
        Ok(RuntimeBytes::new(bytes))
    }
}

/// Original non-Clone report capability plus one separately shareable read view.
/// Construction records coordinator facts; qualification of a native pair remains
/// the private host's duty. All construction and destruction is cold.
#[derive(Debug)]
#[must_use]
pub struct ActiveConfirmation {
    notice: ConfirmedActivation,
    view: ConfirmationView,
}
impl ActiveConfirmation {
    fn new(
        notice: ConfirmedActivation,
        reservation: Option<RuntimeConfirmationReservation>,
    ) -> Self {
        let view = ConfirmationView(Arc::new(ConfirmationFacts {
            owner: notice.owner.clone(),
            session: notice.session,
            work: notice.work,
            reservation,
        }));
        Self { notice, view }
    }
    /// Caller-owned synthetic/legacy observation, outside native accounting.
    /// This supplies no native certification; qualified native evidence must
    /// refuse an unbooked read view.
    pub fn unbooked(notice: ConfirmedActivation) -> Self {
        Self::new(notice, None)
    }
    pub const fn notice(&self) -> &ConfirmedActivation {
        &self.notice
    }
    pub const fn view(&self) -> &ConfirmationView {
        &self.view
    }
    /// Consumes the only report carrier. Historical readers retain only facts.
    pub fn into_notice(self) -> ConfirmedActivation {
        self.notice
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfirmationStorageError {
    #[error(transparent)]
    Storage(#[from] RuntimeStorageError),
    #[error("confirmation grant belongs to another runtime storage ledger")]
    ForeignStorage,
}

/// Pre-token reservation for the eventual immutable read body. It owns no facts,
/// report capability, program role, Core pair or source registration.
#[derive(Debug)]
#[must_use]
pub struct ConfirmationGrant {
    reservation: RuntimeConfirmationReservation,
}
impl ConfirmationGrant {
    pub fn storage_bytes() -> Result<RuntimeBytes, RuntimeStorageError> {
        let bytes = ConfirmationView::backing_bytes()?
            .as_u64()
            .checked_add(
                u64::try_from(size_of::<Self>()).map_err(|_| RuntimeStorageError::Overflow)?,
            )
            .ok_or(RuntimeStorageError::Overflow)?;
        Ok(RuntimeBytes::new(bytes))
    }
    pub fn reserve(storage: &RuntimeStorage) -> Result<Self, ConfirmationStorageError> {
        Ok(Self {
            reservation: storage.reserve_confirmation(Self::storage_bytes()?)?,
        })
    }
    /// Compare against the host's own expected ledger. On mismatch the original
    /// unique notice is returned and the unused grant is refunded cold.
    pub fn bind(
        self,
        notice: ConfirmedActivation,
        expected_storage: &RuntimeStorage,
    ) -> Result<ActiveConfirmation, (ConfirmedActivation, ConfirmationStorageError)> {
        if !expected_storage.owns_confirmation(&self.reservation) {
            return Err((notice, ConfirmationStorageError::ForeignStorage));
        }
        Ok(ActiveConfirmation::new(notice, Some(self.reservation)))
    }
}

#[cfg(test)]
mod tests;

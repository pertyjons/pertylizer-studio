//! Cold host-wide file authority. Concrete archive and filesystem adapters remain separate.
mod types;
pub use types::*;
mod fresh;
pub use fresh::*;
mod lifecycle;
pub use lifecycle::{PreparedSaveClose, PreparedSaveReplacement};
mod root;
pub use root::*;
mod managed;
pub use managed::*;
mod publication;
mod recovery;

use super::{
    application::ApplicationService,
    operations::{ApplicationCore, ApplicationLimits, CanonicalCapture, HistoryStateId},
    revision::{ExpectedRevision, OpenInstanceRegistry, ProjectRevision, SnapshotLifetime},
};
use crate::snapshot_storage::{SnapshotStorageBytes, SnapshotStorageError, arc_body, bytes};
use std::{collections::VecDeque, sync::Arc};
use types::{RecoveryIncarnation, SessionOrdinal};

type HostResult<T, B> = Result<T, SaveError<<B as SaveBackend>::Error>>;
struct PendingSave {
    id: SaveRequestId,
    capture: CanonicalCapture,
    intent: SaveIntent,
}
struct SessionState {
    staged_for: Option<SessionOrdinal>,
    id: SaveSessionId,
    lifetime: SnapshotLifetime,
    active: Option<SavePath>,
    saved: Option<(HistoryStateId, ProjectRevision)>,
    saved_marker_validity: SavedMarkerValidity,
    uncertain_destinations: Vec<(SavePath, Option<crate::format::PublicationId>)>,
    saved_publication: Option<crate::format::PublicationId>,
    recovery_base_publication: Option<crate::format::PublicationId>,
    last_sequence: SaveSequence,
    recovery_allocation_failed: bool,
    recovery_seed: Option<RecoveryLineSeed>,
    failed_recovery_seed: Option<RecoveryLineSeed>,
}
struct SessionSlot {
    state: Option<SessionState>,
    queue: VecDeque<PendingSave>,
}
struct RecoveryRow<B: SaveBackend> {
    line: B::RecoveryLine,
    head: Option<B::RecoveryHead>,
    incarnation: RecoveryIncarnation,
    owner: Option<SessionOrdinal>,
    retiring: bool,
    inspection: bool,
    present: bool,
}

#[must_use]
pub struct SaveHost<B: SaveBackend> {
    backend: B,
    staging_for: Option<SessionOrdinal>,
    recovery_policy: RecoveryPolicy,
    root: Arc<()>,
    limits: SaveLimits,
    sessions: Vec<SessionSlot>,
    recovery: Vec<Option<RecoveryRow<B>>>,
    last_session: SessionOrdinal,
    last_recovery: RecoveryIncarnation,
    offer: Option<RecoveryIncarnation>,
}
#[derive(thiserror::Error)]
#[error("save host construction refused: {cause}")]
pub struct SaveBuildError<B: SaveBackend> {
    pub backend: B,
    pub cause: SaveError<B::Error>,
}
impl<B: SaveBackend> std::fmt::Debug for SaveBuildError<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveBuildError")
            .field("cause", &self.cause)
            .finish_non_exhaustive()
    }
}
impl<B: SaveBackend> SaveHost<B> {
    pub fn new(backend: B, limits: SaveLimits) -> Result<Self, SaveBuildError<B>> {
        let storage = (|| {
            let recovery_capacity = limits
                .recovery_slots
                .get()
                .checked_add(limits.recovery_inspections.get())
                .ok_or(SnapshotStorageError)?;
            let minimum = bytes::<Self>(1)?
                .add(arc_body::<()>()?)?
                .add(bytes::<SessionSlot>(limits.sessions.get())?)?
                .add(bytes::<PendingSave>(
                    limits
                        .queued_per_session
                        .get()
                        .checked_mul(limits.sessions.get())
                        .ok_or(SnapshotStorageError)?,
                )?)?
                .add(bytes::<Option<RecoveryRow<B>>>(recovery_capacity)?)?;
            if minimum > limits.storage {
                return Err(SaveError::Capacity);
            }
            let mut sessions = Vec::new();
            sessions.try_reserve_exact(limits.sessions.get())?;
            for _ in 0..limits.sessions.get() {
                let mut queue = VecDeque::new();
                queue.try_reserve_exact(limits.queued_per_session.get())?;
                sessions.push(SessionSlot { state: None, queue });
            }
            let mut recovery = Vec::new();
            recovery.try_reserve_exact(recovery_capacity)?;
            recovery.resize_with(recovery_capacity, || None);
            Ok((sessions, recovery))
        })();
        let (sessions, recovery) = match storage {
            Ok(storage) => storage,
            Err(cause) => return Err(SaveBuildError { backend, cause }),
        };
        let host = Self {
            staging_for: None,
            recovery_policy: backend.recovery_policy(),
            backend,
            root: Arc::new(()),
            limits,
            sessions,
            recovery,
            last_session: SessionOrdinal(0),
            last_recovery: RecoveryIncarnation(0),
            offer: None,
        };
        if let Err(cause) = host.check_extra(SnapshotStorageBytes::NONE) {
            return Err(SaveBuildError {
                backend: host.backend,
                cause,
            });
        }
        Ok(host)
    }

    pub fn retained_storage_bytes(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        let mut total = bytes::<Self>(1)?
            .add(arc_body::<()>()?)?
            .add(bytes::<SessionSlot>(self.sessions.capacity())?)?
            .add(bytes::<Option<RecoveryRow<B>>>(self.recovery.capacity())?)?;
        for slot in &self.sessions {
            total = total.add(bytes::<PendingSave>(slot.queue.capacity())?)?;
            if let Some(state) = &slot.state {
                total = total.add(arc_body::<()>()?)?.add(arc_body::<()>()?)?;
                total = total.add(bytes::<(SavePath, Option<crate::format::PublicationId>)>(
                    state.uncertain_destinations.capacity(),
                )?)?;
                for (path, _) in &state.uncertain_destinations {
                    total = total.add(path.storage()?)?;
                }
                if let Some(path) = &state.active {
                    total = total.add(path.storage()?)?;
                }
            }
            for pending in &slot.queue {
                total = total
                    .add(arc_body::<()>()?)?
                    .add(pending.capture.storage_bytes())?
                    .add(pending.intent.storage()?)?;
            }
        }
        // Line/head backing and durable archive leases are owned by the
        // backend's separate recovery grant, never the manual capture grant.
        Ok(total)
    }
    fn check_extra(&self, extra: SnapshotStorageBytes) -> HostResult<(), B> {
        if self.retained_storage_bytes()?.add(extra)? > self.limits.storage {
            return Err(SaveError::Capacity);
        }
        Ok(())
    }
    fn check_published_session(&self, id: &SaveSessionId) -> HostResult<(), B> {
        let state = self.state(self.session_index(id)?)?;
        if state.staged_for.is_some_and(|incumbent| {
            self.sessions
                .iter()
                .filter_map(|row| row.state.as_ref())
                .any(|row| row.id.ordinal == incumbent)
        }) {
            return Err(SaveError::ReplacementChanged);
        }
        Ok(())
    }
    fn session_index(&self, id: &SaveSessionId) -> HostResult<usize, B> {
        if !Arc::ptr_eq(&self.root, &id.root) {
            return Err(SaveError::ForeignHost);
        }
        self.sessions
            .iter()
            .position(|slot| {
                slot.state
                    .as_ref()
                    .is_some_and(|s| s.id.ordinal == id.ordinal)
            })
            .ok_or(SaveError::ExpiredSession)
    }
    fn state(&self, index: usize) -> HostResult<&SessionState, B> {
        self.sessions
            .get(index)
            .and_then(|s| s.state.as_ref())
            .ok_or(SaveError::ExpiredSession)
    }
    fn state_mut(&mut self, index: usize) -> HostResult<&mut SessionState, B> {
        self.sessions
            .get_mut(index)
            .and_then(|s| s.state.as_mut())
            .ok_or(SaveError::ExpiredSession)
    }
    fn check_application<P>(
        &self,
        index: usize,
        application: &ApplicationService<P>,
    ) -> HostResult<(), B> {
        if !self
            .state(index)?
            .lifetime
            .matches(application.read().snapshot())
        {
            return Err(SaveError::ForeignApplication);
        }
        Ok(())
    }
    pub fn observe<P>(
        &self,
        id: &SaveSessionId,
        application: &ApplicationService<P>,
    ) -> HostResult<SaveObservation, B> {
        let index = self.session_index(id)?;
        self.check_application(index, application)?;
        let current = application.history_state()?;
        let state = self.state(index)?;
        let dirty = match state.saved {
            None => DirtyState::Unsaved,
            Some((saved, _))
                if saved == current
                    && state.saved_marker_validity == SavedMarkerValidity::Current =>
            {
                DirtyState::Clean
            }
            Some(_) => DirtyState::Dirty,
        };
        Ok(SaveObservation {
            observed_revision: application.read().snapshot().revision(),
            observed_state: current,
            saved_state: state.saved.map(|s| s.0),
            saved_revision: state.saved.map(|s| s.1),
            saved_marker_validity: state.saved_marker_validity,
            saved_publication: state.saved_publication,
            recovery_base_publication: state.recovery_base_publication,
            dirty,
            recovery_blocked_by_offer: self.offer.is_some(),
            recovery_allocation_failed: state.recovery_allocation_failed,
        })
    }
    pub fn active_path(&self, id: &SaveSessionId) -> HostResult<Option<&SavePath>, B> {
        Ok(self.state(self.session_index(id)?)?.active.as_ref())
    }
    pub fn request<P>(
        &mut self,
        id: &SaveSessionId,
        application: &ApplicationService<P>,
        expected: ExpectedRevision,
        intent: SaveIntent,
    ) -> HostResult<SaveRequestId, B> {
        let index = self.session_index(id)?;
        self.check_application(index, application)?;
        self.check_published_session(id)?;
        if matches!(intent, SaveIntent::Autosave)
            && self.recovery_policy == RecoveryPolicy::Disabled
        {
            return Err(SaveError::RecoveryUnavailable);
        }
        let slot = self.sessions.get(index).ok_or(SaveError::ExpiredSession)?;
        if slot.queue.len() >= self.limits.queued_per_session.get() {
            return Err(SaveError::Capacity);
        }
        let sequence = self
            .state(index)?
            .last_sequence
            .next()
            .ok_or(SaveError::CounterExhausted)?;
        let capture = application.capture(expected, self.limits.capture_storage)?;
        self.check_extra(
            capture
                .storage_bytes()
                .add(intent.storage()?)?
                .add(arc_body::<()>()?)?,
        )?;
        let request = SaveRequestId {
            session: id.clone(),
            sequence,
        };
        self.state_mut(index)?.last_sequence = sequence;
        self.sessions
            .get_mut(index)
            .ok_or(SaveError::ExpiredSession)?
            .queue
            .push_back(PendingSave {
                id: request.clone(),
                capture,
                intent,
            });
        Ok(request)
    }
    pub fn queued_capture(&self, id: &SaveRequestId) -> HostResult<&CanonicalCapture, B> {
        let index = self.session_index(&id.session)?;
        self.sessions
            .get(index)
            .and_then(|s| s.queue.iter().find(|p| p.id == *id))
            .map(|p| &p.capture)
            .ok_or(SaveError::ExpiredSession)
    }
    pub fn cancel(&mut self, id: &SaveRequestId) -> HostResult<SaveRequestId, B> {
        let index = self.session_index(&id.session)?;
        let queue = &mut self
            .sessions
            .get_mut(index)
            .ok_or(SaveError::ExpiredSession)?
            .queue;
        let position = queue
            .iter()
            .position(|p| p.id == *id)
            .ok_or(SaveError::ExpiredSession)?;
        let cancelled = queue.remove(position).ok_or(SaveError::ExpiredSession)?;
        Ok(cancelled.id)
    }
}

#[cfg(test)]
mod tests;

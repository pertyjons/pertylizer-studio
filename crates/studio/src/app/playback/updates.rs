//! Hands the latest arrangement to the compiler thread.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
pub(in crate::app) struct SeekGeneration(u64);

pub(in crate::app) struct ArrangementUpdates {
    seek_generation: std::sync::atomic::AtomicU64,
    pub(super) pending: std::sync::Mutex<Option<ProjectSnapshot>>,
    pub(super) latest_ordinal: std::sync::atomic::AtomicU64,
    pub(super) wake: std::sync::Condvar,
}

impl ArrangementUpdates {
    pub(super) fn new(initial: ProjectRevision) -> Self {
        Self {
            seek_generation: Default::default(),
            pending: std::sync::Mutex::new(None),
            latest_ordinal: std::sync::atomic::AtomicU64::new(initial.ordinal().as_u64()),
            wake: std::sync::Condvar::new(),
        }
    }

    pub(super) fn advance_seek(&self) {
        self.seek_generation.fetch_add(1, Ordering::Release);
    }

    pub(in crate::app) fn seek_generation(&self) -> SeekGeneration {
        SeekGeneration(self.seek_generation.load(Ordering::Acquire))
    }

    pub(super) fn push(&self, snapshot: ProjectSnapshot) -> Result<(), &'static str> {
        let mut slot = self
            .pending
            .lock()
            .map_err(|_| "Playback update queue unavailable")?;
        self.latest_ordinal
            .fetch_max(snapshot.revision().ordinal().as_u64(), Ordering::AcqRel);
        *slot = Some(snapshot);
        drop(slot);
        self.wake.notify_one();
        Ok(())
    }

    pub(super) fn advance_synced_ordinal(&self, revision: ProjectRevision) {
        self.latest_ordinal
            .fetch_max(revision.ordinal().as_u64(), Ordering::AcqRel);
    }

    pub(in crate::app) fn latest_ordinal(&self) -> u64 {
        self.latest_ordinal.load(Ordering::Acquire)
    }

    pub(super) fn has_newer(&self, revision: ProjectRevision) -> bool {
        self.latest_ordinal() > revision.ordinal().as_u64()
    }

    pub(in crate::app) fn wake(&self) {
        self.wake.notify_all();
    }

    pub(in crate::app) fn push_if_latest(
        &self,
        snapshot: ProjectSnapshot,
    ) -> Result<bool, perty_render::owned_patch::jobs::JobError> {
        let mut slot = self
            .pending
            .lock()
            .map_err(|_| perty_render::owned_patch::jobs::JobError::Poisoned)?;
        let ordinal = snapshot.revision().ordinal().as_u64();
        if slot.is_none() && ordinal >= self.latest_ordinal.load(Ordering::Acquire) {
            *slot = Some(snapshot);
            drop(slot);
            self.wake.notify_one();
            return Ok(true);
        }
        Ok(false)
    }

    pub(in crate::app) fn take_or_wait(
        &self,
        stopped: impl Fn() -> bool,
    ) -> Result<Option<ProjectSnapshot>, perty_render::owned_patch::jobs::JobError> {
        let mut slot = self
            .pending
            .lock()
            .map_err(|_| perty_render::owned_patch::jobs::JobError::Poisoned)?;
        loop {
            if let Some(snapshot) = slot.take() {
                return Ok(Some(snapshot));
            }
            if stopped() {
                return Ok(None);
            }
            let (guard, _) = self
                .wake
                .wait_timeout(slot, std::time::Duration::from_millis(25))
                .map_err(|_| perty_render::owned_patch::jobs::JobError::Poisoned)?;
            slot = guard;
        }
    }
}

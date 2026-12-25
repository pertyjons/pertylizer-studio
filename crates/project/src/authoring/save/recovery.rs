use super::*;

impl<B: SaveBackend> SaveHost<B> {
    pub(super) fn recovery_id(&self, incarnation: RecoveryIncarnation) -> RecoveryId {
        RecoveryId {
            root: Arc::clone(&self.root),
            incarnation,
        }
    }
    fn recovery_index(&self, id: &RecoveryId) -> HostResult<usize, B> {
        if !Arc::ptr_eq(&self.root, &id.root) {
            return Err(SaveError::ForeignHost);
        }
        self.recovery
            .iter()
            .position(|row| {
                row.as_ref()
                    .is_some_and(|row| row.incarnation == id.incarnation)
            })
            .ok_or(SaveError::ExpiredRecovery)
    }
    pub(super) fn next_recovery(&self) -> HostResult<RecoveryIncarnation, B> {
        self.last_recovery
            .0
            .checked_add(1)
            .map(RecoveryIncarnation)
            .ok_or(SaveError::CounterExhausted)
    }
    fn vacant_recovery(&self) -> HostResult<usize, B> {
        self.recovery
            .iter()
            .take(self.limits.recovery_slots.get())
            .position(Option::is_none)
            .ok_or(SaveError::Capacity)
    }
    fn vacant_inspection(&self) -> HostResult<usize, B> {
        let offset = self.limits.recovery_slots.get();
        self.recovery
            .iter()
            .enumerate()
            .skip(offset)
            .find_map(|(index, row)| row.is_none().then_some(index))
            .ok_or(SaveError::Capacity)
    }
    pub(super) fn ensure_session_recovery(
        &mut self,
        owner: SessionOrdinal,
    ) -> HostResult<usize, B> {
        if let Some(index) = self
            .recovery
            .iter()
            .position(|row| row.as_ref().is_some_and(|row| row.owner == Some(owner)))
        {
            return Ok(index);
        }
        let index = self.vacant_recovery()?;
        let incarnation = self.next_recovery()?;
        let session_index = self
            .sessions
            .iter()
            .position(|slot| {
                slot.state
                    .as_ref()
                    .is_some_and(|state| state.id.ordinal == owner)
            })
            .ok_or(SaveError::ExpiredSession)?;
        if self.state(session_index)?.recovery_allocation_failed {
            return Err(SaveError::RecoveryUnavailable);
        }
        let seed = self
            .state(session_index)?
            .recovery_seed
            .ok_or(SaveError::RecoveryUnavailable)?;
        let line = match self.backend.new_recovery_line(seed) {
            Ok(line) => line,
            Err(error) => {
                if !self.backend.recovery_allocation_retryable(&error) {
                    let state = self.state_mut(session_index)?;
                    state.recovery_allocation_failed = true;
                    state.failed_recovery_seed = Some(seed);
                }
                return Err(SaveError::Backend(error));
            }
        };
        self.state_mut(session_index)?.failed_recovery_seed = None;
        self.last_recovery = incarnation;
        self.recovery[index] = Some(RecoveryRow {
            line,
            head: None,
            present: false,
            incarnation,
            owner: Some(owner),
            retiring: false,
            inspection: false,
        });
        Ok(index)
    }
    pub const fn recovery_policy(&self) -> RecoveryPolicy {
        self.recovery_policy
    }

    /// Inspect the selected archive under its exact retained claim, without
    /// consuming the offer or registering any open document.
    pub fn preview_recovery(&mut self, id: &RecoveryId) -> HostResult<LoadedProject, B> {
        let index = self.recovery_index(id)?;
        let row = self.recovery[index]
            .as_ref()
            .ok_or(SaveError::ExpiredRecovery)?;
        if row.owner.is_some() || (self.offer != Some(id.incarnation) && !row.inspection) {
            return Err(SaveError::ExpiredRecovery);
        }
        let head = row.head.as_ref().ok_or(SaveError::ExpiredRecovery)?;
        match self
            .backend
            .load_recovery(&row.line, head, RecoveryOpenMode::Unsaved)
            .map_err(SaveError::Backend)?
        {
            RecoveryRead::Ready { project, .. } => Ok(*project),
            RecoveryRead::Inspection(source) => Err(SaveError::RecoveryInspection {
                id: id.clone(),
                source,
            }),
        }
    }

    pub fn offer_recovery(&mut self) -> HostResult<RecoveryDiscovery, B> {
        if self.recovery_policy == RecoveryPolicy::Disabled {
            return Ok(RecoveryDiscovery::Exhausted);
        }
        if self.offer.is_some() {
            return Err(SaveError::RecoveryOfferPending);
        }
        let index = self.vacant_inspection()?;
        let incarnation = self.next_recovery()?;
        let Some(offered) = self
            .backend
            .offered_recovery()
            .map_err(SaveError::Backend)?
        else {
            return Ok(RecoveryDiscovery::Exhausted);
        };
        let inspection = offered.kind == RecoveryOfferKind::Inspection;
        self.last_recovery = incarnation;
        self.recovery[index] = Some(RecoveryRow {
            line: offered.line,
            head: Some(offered.head),
            present: true,
            incarnation,
            owner: None,
            retiring: false,
            inspection,
        });
        if inspection {
            Ok(RecoveryDiscovery::Inspection(self.recovery_id(incarnation)))
        } else {
            self.offer = Some(incarnation);
            Ok(RecoveryDiscovery::Offer(self.recovery_id(incarnation)))
        }
    }
    pub(super) fn retire_row(
        backend: &mut B,
        row: &mut RecoveryRow<B>,
        id: RecoveryId,
    ) -> RecoveryCleanup<B::Error> {
        let Some(head) = &row.head else {
            row.retiring = false;
            return RecoveryCleanup::Superseded(id);
        };
        match backend.retire_recovery(&row.line, head) {
            Ok(RecoveryMutation::Durable(retired)) => {
                // Preserve the session's line and its monotonic retired head for
                // subsequent autosaves and Save As; no path-based reallocation.
                row.head = Some(retired);
                row.retiring = false;
                row.present = false;
                RecoveryCleanup::Removed(id)
            }
            Ok(RecoveryMutation::CleanupPending { head, error }) => {
                row.head = Some(head);
                row.present = false;
                RecoveryCleanup::Failed { id, error }
            }
            Ok(RecoveryMutation::Uncertain { head, error }) => {
                row.head = Some(head);
                RecoveryCleanup::Failed { id, error }
            }
            Err(error) => RecoveryCleanup::Failed { id, error },
        }
    }
    /// An answered discard which fails moves to inspection rather than holding
    /// every document's autosave gate. It is never reported as successful discard.
    pub fn discard_offer(&mut self, id: &RecoveryId) -> HostResult<RecoveryCleanup<B::Error>, B> {
        let index = self.recovery_index(id)?;
        let row = self.recovery[index]
            .as_mut()
            .ok_or(SaveError::ExpiredRecovery)?;
        if row.owner.is_some() || (self.offer != Some(id.incarnation) && !row.inspection) {
            return Err(SaveError::ExpiredRecovery);
        }
        row.retiring = true;
        let outcome = Self::retire_row(&mut self.backend, row, id.clone());
        if self.offer == Some(id.incarnation) {
            self.offer = None;
        }
        if matches!(outcome, RecoveryCleanup::Removed(_)) {
            let _retired = self.recovery[index].take();
        } else {
            row.inspection = true;
        }
        Ok(outcome)
    }
    pub(super) fn preflight_recovery_open<P>(
        &self,
        offer: &RecoveryId,
    ) -> HostResult<(usize, RecoveryIncarnation, usize), B> {
        if bytes::<SaveRecoveryOpen<P, B::Error>>(1)? > self.limits.receipt_storage {
            return Err(SaveError::Capacity);
        }
        let index = self.recovery_index(offer)?;
        let row = self.recovery[index]
            .as_ref()
            .ok_or(SaveError::ExpiredRecovery)?;
        if row.owner.is_some() || (self.offer != Some(offer.incarnation) && !row.inspection) {
            return Err(SaveError::ExpiredRecovery);
        }
        if !self.sessions.iter().any(|slot| slot.state.is_none()) {
            return Err(SaveError::Capacity);
        }
        if index < self.limits.recovery_slots.get() {
            return Err(SaveError::ExpiredRecovery);
        }
        Ok((index, self.next_recovery()?, self.vacant_recovery()?))
    }
    pub fn open_recovered<P>(
        &mut self,
        offer: &RecoveryId,
        instances: &mut OpenInstanceRegistry,
        limits: ApplicationLimits,
    ) -> HostResult<SaveRecoveryOpen<P, B::Error>, B> {
        self.open_recovery_as(offer, instances, limits, RecoveryOpenMode::Reconnect)
    }
    /// Explicit inspection always opens a new unsaved, untitled document.
    pub fn open_recovery_unsaved<P>(
        &mut self,
        offer: &RecoveryId,
        instances: &mut OpenInstanceRegistry,
        limits: ApplicationLimits,
    ) -> HostResult<SaveRecoveryOpen<P, B::Error>, B> {
        self.open_recovery_as(offer, instances, limits, RecoveryOpenMode::Unsaved)
    }
    fn open_recovery_as<P>(
        &mut self,
        offer: &RecoveryId,
        instances: &mut OpenInstanceRegistry,
        limits: ApplicationLimits,
        mode: RecoveryOpenMode,
    ) -> HostResult<SaveRecoveryOpen<P, B::Error>, B> {
        let (recovery_index, incarnation, destination) =
            self.preflight_recovery_open::<P>(offer)?;
        let row = self.recovery[recovery_index]
            .as_ref()
            .ok_or(SaveError::ExpiredRecovery)?;
        let head = row.head.as_ref().ok_or(SaveError::ExpiredRecovery)?;
        let loaded = self
            .backend
            .load_recovery(&row.line, head, mode)
            .map_err(SaveError::Backend)?;
        let (loaded, connection) = match loaded {
            RecoveryRead::Ready {
                project,
                connection,
            } => (*project, connection),
            RecoveryRead::Inspection(source) => {
                if self.offer == Some(offer.incarnation) {
                    self.offer = None;
                }
                self.recovery[recovery_index]
                    .as_mut()
                    .ok_or(SaveError::ExpiredRecovery)?
                    .inspection = true;
                return Err(SaveError::RecoveryInspection {
                    id: offer.clone(),
                    source,
                });
            }
        };
        let (path, base) = match (mode, connection) {
            (RecoveryOpenMode::Reconnect, RecoveryConnection::Manual { path, publication }) => {
                (Some(path), Some(publication))
            }
            _ => (None, None),
        };
        if let Err(error) = self.preflight_registration(path.as_ref(), None) {
            if self.offer == Some(offer.incarnation) {
                self.offer = None;
            }
            self.recovery[recovery_index]
                .as_mut()
                .ok_or(SaveError::ExpiredRecovery)?
                .inspection = true;
            return Err(error);
        }
        // The capture's publication never becomes a manual witness.
        let application = Self::open_loaded(loaded, instances, limits)?;
        let (index, mut state) = self.prepare_registration(&application, path, false, None)?;
        state.recovery_base_publication = base;
        let ordinal = state.id.ordinal;
        let id = state.id.clone();
        let session = self
            .sessions
            .get_mut(index)
            .ok_or(SaveError::ExpiredSession)?;
        let offset = self.limits.recovery_slots.get();
        let (active, inspections) = self.recovery.split_at_mut(offset);
        let source = inspections
            .get_mut(recovery_index - offset)
            .ok_or(SaveError::ExpiredRecovery)?;
        let target = active.get_mut(destination).ok_or(SaveError::Capacity)?;
        let mut row = source.take().ok_or(SaveError::ExpiredRecovery)?;
        let cleanup = row
            .retiring
            .then(|| RecoveryCleanup::Superseded(offer.clone()));
        row.incarnation = incarnation;
        row.owner = Some(ordinal);
        row.retiring = false;
        row.inspection = false;
        // All fallible admission and lookups precede this ownership transfer.
        *target = Some(row);
        session.state = Some(state);
        self.last_session = ordinal;
        self.last_recovery = incarnation;
        if self.offer == Some(offer.incarnation) {
            self.offer = None;
        }
        Ok(SaveRecoveryOpen {
            session: id,
            application,
            cleanup,
        })
    }
    pub fn retry_cleanup(&mut self, id: &RecoveryId) -> HostResult<RecoveryCleanup<B::Error>, B> {
        let index = self.recovery_index(id)?;
        let row = self.recovery[index]
            .as_mut()
            .ok_or(SaveError::ExpiredRecovery)?;
        if !row.retiring {
            return Err(SaveError::ExpiredRecovery);
        }
        let outcome = Self::retire_row(&mut self.backend, row, id.clone());
        if matches!(outcome, RecoveryCleanup::Removed(_)) && row.owner.is_none() {
            let _retired = self.recovery[index].take();
        }
        Ok(outcome)
    }
    /// Release a claimed line without reading, retiring or deleting any file.
    /// This is an explicit abandonment decision, including for stale/corrupt
    /// inspection and failed cleanup. Dropping the row releases its backend
    /// lifetime claim and bounded registry slot. A live owner stops autosaving
    /// until explicitly retried, when it allocates a fresh independent line.
    pub fn abandon_recovery(&mut self, id: &RecoveryId) -> HostResult<RecoveryAbandonment, B> {
        let index = self.recovery_index(id)?;
        let owner = self.recovery[index]
            .as_ref()
            .ok_or(SaveError::ExpiredRecovery)?
            .owner;
        let session = if let Some(owner) = owner {
            let state = self
                .sessions
                .iter_mut()
                .find_map(|slot| {
                    slot.state
                        .as_mut()
                        .filter(|state| state.id.ordinal == owner)
                })
                .ok_or(SaveError::ExpiredSession)?;
            state.recovery_allocation_failed = true;
            state.recovery_seed = None;
            state.failed_recovery_seed = None;
            Some(state.id.clone())
        } else {
            None
        };
        let _abandoned = self.recovery[index].take();
        if self.offer == Some(id.incarnation) {
            self.offer = None;
        }
        Ok(RecoveryAbandonment {
            recovery: id.clone(),
            session,
        })
    }
    /// The session's exact current claim, for an explicit abandonment decision.
    pub fn session_recovery(&self, id: &SaveSessionId) -> HostResult<Option<RecoveryId>, B> {
        let _index = self.session_index(id)?;
        Ok(self
            .recovery
            .iter()
            .flatten()
            .find(|row| row.owner == Some(id.ordinal))
            .map(|row| self.recovery_id(row.incarnation)))
    }
    /// Abandon a partially allocated identity without touching its possible
    /// files. A later explicit retry reserves a fresh identity. Claimed lines
    /// require abandon_recovery instead; a healthy reservation cannot be lost.
    pub fn abandon_recovery_allocation(
        &mut self,
        id: &SaveSessionId,
    ) -> HostResult<RecoveryAllocationAbandonment, B> {
        let index = self.session_index(id)?;
        if self.session_recovery(id)?.is_some() || self.state(index)?.failed_recovery_seed.is_none()
        {
            return Err(SaveError::NoFailedRecoveryAllocation);
        }
        let seed = self
            .state_mut(index)?
            .recovery_seed
            .take()
            .ok_or(SaveError::NoFailedRecoveryAllocation)?;
        self.state_mut(index)?.failed_recovery_seed = None;
        self.state_mut(index)?.recovery_allocation_failed = true;
        Ok(RecoveryAllocationAbandonment {
            session: id.clone(),
            seed,
        })
    }
    /// Explicit retry after an allocation failure; no cache work occurs here.
    /// Retains the same identity unless `abandon_recovery_allocation` was called.
    /// If a failure left persistent entries that prevent allocation under that
    /// identity, abandon it explicitly before retrying. Retry never adopts or
    /// removes those entries and cannot make an occupied identity reusable.
    pub fn retry_recovery_allocation(&mut self, id: &SaveSessionId) -> HostResult<(), B> {
        let index = self.session_index(id)?;
        if self.recovery_policy == RecoveryPolicy::Enabled
            && self.state(index)?.recovery_seed.is_none()
        {
            self.state_mut(index)?.recovery_seed = Some(RecoveryLineSeed::generate()?);
        }
        self.state_mut(index)?.recovery_allocation_failed = false;
        Ok(())
    }
    pub fn pending_cleanup(&self) -> impl Iterator<Item = RecoveryId> + '_ {
        self.recovery
            .iter()
            .flatten()
            .filter(|row| row.retiring)
            .map(|row| self.recovery_id(row.incarnation))
    }
    pub fn recovery_inspections(&self) -> impl Iterator<Item = RecoveryId> + '_ {
        self.recovery
            .iter()
            .flatten()
            .filter(|row| row.inspection)
            .map(|row| self.recovery_id(row.incarnation))
    }
}

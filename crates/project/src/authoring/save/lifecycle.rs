use super::*;

impl<B: SaveBackend> SaveHost<B> {
    pub(super) fn check_destination(
        &mut self,
        path: &SavePath,
        own: Option<usize>,
        export: bool,
    ) -> HostResult<(), B> {
        for (index, slot) in self.sessions.iter().enumerate() {
            if let Some(active) = slot.state.as_ref().and_then(|state| state.active.as_ref())
                && self
                    .backend
                    .same_destination(active, path)
                    .map_err(SaveError::Backend)?
            {
                if export {
                    return Err(SaveError::ActiveExportDestination);
                }
                if own != Some(index) {
                    return Err(SaveError::DestinationOwned);
                }
            }
        }
        self.backend
            .admit_project_path(path)
            .map_err(SaveError::Backend)?;
        Ok(())
    }
    /// Ordinary file-registration checks independent of a new application.
    /// Run before minting a new lifetime; preparation reuses this same policy.
    pub(super) fn preflight_registration(
        &mut self,
        active: Option<&SavePath>,
    ) -> HostResult<(usize, SessionOrdinal), B> {
        if let Some(path) = active {
            let incumbent = self.staging_for.and_then(|id| {
                self.sessions.iter().position(|row| {
                    row.state
                        .as_ref()
                        .is_some_and(|state| state.id.ordinal == id)
                })
            });
            self.check_destination(path, incumbent, false)?;
        }
        let index = self
            .sessions
            .iter()
            .position(|slot| slot.state.is_none())
            .ok_or(SaveError::Capacity)?;
        let ordinal = SessionOrdinal(
            self.last_session
                .0
                .checked_add(1)
                .ok_or(SaveError::CounterExhausted)?,
        );
        let mut extra = arc_body::<()>()?.add(arc_body::<()>()?)?;
        if let Some(path) = active {
            extra = extra.add(path.storage()?)?;
        }
        self.check_extra(extra)?;
        Ok((index, ordinal))
    }
    pub(super) fn prepare_registration<P>(
        &mut self,
        application: &ApplicationService<P>,
        active: Option<SavePath>,
        saved: bool,
    ) -> HostResult<(usize, SessionState), B> {
        let read = application.read();
        if self
            .sessions
            .iter()
            .filter_map(|slot| slot.state.as_ref())
            .any(|state| state.lifetime.matches(read.snapshot()))
        {
            return Err(SaveError::AlreadyRegistered);
        }
        let (index, ordinal) = self.preflight_registration(active.as_ref())?;
        let state = SessionState {
            staged_for: self.staging_for,
            id: SaveSessionId {
                root: Arc::clone(&self.root),
                ordinal,
            },
            lifetime: read.snapshot().lifetime(),
            active,
            saved: if saved {
                Some((application.history_state()?, read.snapshot().revision()))
            } else {
                None
            },
            saved_marker_validity: if saved {
                SavedMarkerValidity::Current
            } else {
                SavedMarkerValidity::NoMarker
            },
            uncertain_destinations: Vec::new(),
            saved_publication: None,
            recovery_base_publication: None,
            last_sequence: SaveSequence::ZERO,
            recovery_allocation_failed: false,
            failed_recovery_seed: None,
            recovery_seed: if self.recovery_policy == RecoveryPolicy::Enabled {
                Some(RecoveryLineSeed::generate()?)
            } else {
                None
            },
        };
        Ok((index, state))
    }
    pub(super) fn install_registration(
        &mut self,
        index: usize,
        state: SessionState,
    ) -> HostResult<SaveSessionId, B> {
        let slot = self
            .sessions
            .get_mut(index)
            .ok_or(SaveError::ExpiredSession)?;
        let id = state.id.clone();
        self.last_session = state.id.ordinal;
        slot.state = Some(state);
        Ok(id)
    }
    /// Attach an existing Application as unsaved; this does not perform a load.
    pub fn register_new<P>(
        &mut self,
        application: &ApplicationService<P>,
    ) -> HostResult<SaveSessionId, B> {
        let (index, state) = self.prepare_registration(application, None, false)?;
        self.install_registration(index, state)
    }
    /// The trusted loader MUST read/validate this path synchronously. Holding the
    /// root borrow fences all other host reads, writes and binds through completion.
    pub fn open_saved<P>(
        &mut self,
        path: SavePath,
        instances: &mut OpenInstanceRegistry,
        limits: ApplicationLimits,
    ) -> HostResult<(SaveSessionId, ApplicationService<P>), B> {
        let _registration = self.preflight_registration(Some(&path))?;
        let loaded = self
            .backend
            .load_project(&path)
            .map_err(SaveError::Backend)?;
        let publication = loaded.publication();
        let application = Self::open_loaded(loaded, instances, limits)?;
        let (index, mut state) = self.prepare_registration(&application, Some(path), true)?;
        state.saved_publication = publication;
        state.recovery_base_publication = publication;
        let id = self.install_registration(index, state)?;
        Ok((id, application))
    }
    /// Native and recovered opens mint through the registry supplied by their
    /// trusted caller; the backend cannot choose a token. ProjectFileRoot shares
    /// this mint with its initial and imported opens; standalone trusted callers
    /// must retain that same application-wide ownership rule.
    pub(super) fn open_loaded<P>(
        loaded: LoadedProject,
        instances: &mut OpenInstanceRegistry,
        limits: ApplicationLimits,
    ) -> HostResult<ApplicationService<P>, B> {
        let owner = instances.open_prepared(loaded.0, getrandom::fill)?;
        Ok(ApplicationService::new(ApplicationCore::new(
            owner, limits,
        )?))
    }
    pub(super) fn check_close<P>(
        &self,
        index: usize,
        application: &ApplicationService<P>,
        disposition: CloseDisposition,
    ) -> HostResult<(), B> {
        self.check_application(index, application)?;
        if self.sessions.get(index).is_none_or(|s| !s.queue.is_empty()) {
            return Err(SaveError::PendingWrites);
        }
        if disposition == CloseDisposition::Clean
            && self.observe(&self.state(index)?.id, application)?.dirty != DirtyState::Clean
        {
            return Err(SaveError::UnsavedChanges);
        }
        Ok(())
    }
    fn finish_close(
        &mut self,
        closed: SessionState,
        mut cleanup: Vec<RecoveryCleanup<B::Error>>,
    ) -> SaveSessionClosure<B::Error> {
        for entry in &mut self.recovery {
            let Some(row) = entry else {
                continue;
            };
            if row.owner != Some(closed.id.ordinal) {
                continue;
            }
            row.owner = None;
            if !row.present && !row.retiring {
                let _empty = entry.take();
                continue;
            }
            // Clean close also retires an autosave left by an edit followed by
            // undo. A different line's unanswered offer cannot own this head.
            row.retiring = true;
            let id = RecoveryId {
                root: Arc::clone(&self.root),
                incarnation: row.incarnation,
            };
            let outcome = Self::retire_row(&mut self.backend, row, id);
            if matches!(outcome, RecoveryCleanup::Removed(_)) {
                let _retired = entry.take();
            }
            cleanup.push(outcome);
        }
        SaveSessionClosure {
            abandoned_allocation: closed.failed_recovery_seed.map(|seed| {
                RecoveryAllocationAbandonment {
                    session: closed.id.clone(),
                    seed,
                }
            }),
            session: closed.id,
            cleanup,
        }
    }
    /// Close an idle document. A playing one first ends its runtime session.
    pub fn close<P>(
        &mut self,
        id: &SaveSessionId,
        application: &ApplicationService<P>,
        disposition: CloseDisposition,
    ) -> HostResult<SaveSessionClosure<B::Error>, B> {
        if application.read().runtime().has_runtime_claims() {
            return Err(SaveError::RuntimeStillActive);
        }
        let index = self.session_index(id)?;
        self.check_close(index, application, disposition)?;
        let cleanup = self.receipt::<SaveSessionClosure<B::Error>>()?;
        let closed = self
            .sessions
            .get_mut(index)
            .and_then(|slot| slot.state.take())
            .ok_or(SaveError::ExpiredSession)?;
        Ok(self.finish_close(closed, cleanup))
    }
}

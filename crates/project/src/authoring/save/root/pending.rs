//! Native pending-open reservation and staged-document admission on `ProjectFileRoot`.
//! Private root/request provenance survives off-thread preparation and staging.
use super::*;
mod runtime;
pub use runtime::*;

/// Opaque, non-cloneable reservation for a pending document open. Dropping it
/// does not pretend to cancel the root reservation: explicit cancellation is
/// required to free pending capacity.
#[must_use]
pub struct PendingOpenReservation {
    root: Arc<()>,
    identity: Arc<()>,
    session: SaveSessionId,
    intent: ManagedReplacementIntent,
    namespace: ProjectNamespace,
}
impl PendingOpenReservation {
    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }
    pub const fn session(&self) -> &SaveSessionId {
        &self.session
    }
    pub const fn intent(&self) -> ManagedReplacementIntent {
        self.intent
    }
}

#[must_use]
pub struct StagedPendingApplication<P> {
    reservation: PendingOpenReservation,
    application: ApplicationService<P>,
}
impl<P> StagedPendingApplication<P> {
    pub const fn reservation(&self) -> &PendingOpenReservation {
        &self.reservation
    }
    pub const fn application(&self) -> &ApplicationService<P> {
        &self.application
    }
}

#[must_use]
pub struct PendingStagingRefusal<E: std::error::Error + 'static> {
    pub reservation: PendingOpenReservation,
    pub reason: FileOpenError<E>,
}
impl<E: std::error::Error + 'static> std::fmt::Debug for PendingStagingRefusal<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingStagingRefusal")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

impl<B: SaveBackend> ProjectFileRoot<B> {
    pub fn reserve_pending_open<P>(
        &mut self,
        session: &SaveSessionId,
        incumbent: &ApplicationService<P>,
        intent: ManagedReplacementIntent,
        excluded_namespaces: &[ProjectNamespace],
    ) -> OpenResult<PendingOpenReservation, B> {
        self.reserve_pending_open_with(
            session,
            incumbent,
            intent,
            excluded_namespaces,
            getrandom::fill,
        )
    }

    /// Trusted entropy injection for collision controls. Production callers must
    /// supply OS randomness; ordinary callers use `reserve_pending_open`.
    pub fn reserve_pending_open_with<P>(
        &mut self,
        session: &SaveSessionId,
        incumbent: &ApplicationService<P>,
        intent: ManagedReplacementIntent,
        excluded_namespaces: &[ProjectNamespace],
        fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> OpenResult<PendingOpenReservation, B> {
        let index = self.host.session_index(session)?;
        self.host.check_close(index, incumbent, intent.close)?;
        Self::check_intent(incumbent, intent)?;
        if !self.pending.iter().any(Option::is_none) {
            return Err(FileOpenError::Capacity);
        }
        let namespace = self.namespace_with(excluded_namespaces, fill)?;
        let identity = Arc::new(());
        let row = self
            .pending
            .iter_mut()
            .find(|row| row.is_none())
            .ok_or(FileOpenError::Capacity)?;
        *row = Some(PendingNamespace {
            session: session.clone(),
            identity: Arc::clone(&identity),
            namespace,
        });
        Ok(PendingOpenReservation {
            root: Arc::clone(&self.identity),
            identity,
            session: session.clone(),
            intent,
            namespace,
        })
    }

    fn check_intent<P>(
        application: &ApplicationService<P>,
        intent: ManagedReplacementIntent,
    ) -> OpenResult<(), B> {
        if application.read().snapshot().revision().expected() != intent.expected
            || application.history_state().map_err(SaveError::from)? != intent.history
        {
            return Err(FileOpenError::ChangedIncumbent);
        }
        Ok(())
    }

    fn pending_slot(&self, reservation: &PendingOpenReservation) -> OpenResult<usize, B> {
        if !Arc::ptr_eq(&self.identity, &reservation.root) {
            return Err(FileOpenError::ExpiredRequest);
        }
        self.pending
            .iter()
            .position(|row| {
                row.as_ref().is_some_and(|row| {
                    Arc::ptr_eq(&row.identity, &reservation.identity)
                        && row.namespace == reservation.namespace
                })
            })
            .ok_or(FileOpenError::ExpiredRequest)
    }

    pub fn check_pending_open<P>(
        &self,
        reservation: &PendingOpenReservation,
        incumbent: &ApplicationService<P>,
    ) -> OpenResult<(), B> {
        self.pending_slot(reservation)?;
        let index = self.host.session_index(&reservation.session)?;
        self.host
            .check_close(index, incumbent, reservation.intent.close)?;
        Self::check_intent(incumbent, reservation.intent)
    }

    pub fn cancel_pending_open(
        &mut self,
        reservation: &PendingOpenReservation,
    ) -> OpenResult<(), B> {
        let index = self.pending_slot(reservation)?;
        let row = self
            .pending
            .get_mut(index)
            .ok_or(FileOpenError::ExpiredRequest)?;
        let _cancelled = row.take();
        Ok(())
    }

    /// Cancel all pending requests for a live session, including requests whose
    /// external worker/job handle was dropped. Captured owners remain with their
    /// holders; cancellation grants no runtime disposal acknowledgement.
    pub fn cancel_pending_opens(
        &mut self,
        session: &SaveSessionId,
    ) -> OpenResult<PendingProjectOpenCount, B> {
        self.host.session_index(session)?;
        let mut cancelled = 0;
        for pending in &mut self.pending {
            if pending.as_ref().is_some_and(|row| &row.session == session) {
                let _cancelled = pending.take();
                cancelled += 1;
            }
        }
        Ok(PendingProjectOpenCount::new(cancelled))
    }

    /// Prepare an unpublished application with this root's shared instance mint.
    /// The reservation remains pending: no file registration, runtime retirement,
    /// saved marker or document replacement occurs here.
    pub fn stage_pending_open<P, Q>(
        &mut self,
        reservation: PendingOpenReservation,
        loaded: LoadedProject,
        incumbent: &ApplicationService<P>,
        limits: ApplicationLimits,
    ) -> Result<StagedPendingApplication<Q>, Box<PendingStagingRefusal<B::Error>>> {
        if let Err(reason) = self.check_pending_open(&reservation, incumbent) {
            return Err(Box::new(PendingStagingRefusal {
                reservation,
                reason,
            }));
        }
        if loaded.document().data().allocation.namespace() != reservation.namespace {
            return Err(Box::new(PendingStagingRefusal {
                reservation,
                reason: FileOpenError::NamespaceMismatch,
            }));
        }
        match SaveHost::<B>::open_loaded(loaded, &mut self.instances, limits) {
            Ok(application) => Ok(StagedPendingApplication {
                reservation,
                application,
            }),
            Err(error) => Err(Box::new(PendingStagingRefusal {
                reservation,
                reason: error.into(),
            })),
        }
    }
}

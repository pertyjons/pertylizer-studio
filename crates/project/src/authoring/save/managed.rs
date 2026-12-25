//! Trusted managed-lifetime/file-registration cut. Native/import handlers must
//! additionally own decoding, job/namespace provenance and the shared mint.
use super::lifecycle::ClosePreparation;
use super::*;
use crate::authoring::{
    application::ApplicationRead,
    recording::{
        CaptureBackend, CaptureRuntimeBackend, RecordingError, RecordingOwner, RecordingRelease,
        RuntimeCollectionReply,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct ManagedReplacementIntent {
    pub expected: ExpectedRevision,
    pub history: HistoryStateId,
    pub close: CloseDisposition,
}

#[derive(Debug, thiserror::Error)]
pub enum ManagedReplacementError<E: std::error::Error + 'static> {
    #[error(transparent)]
    File(#[from] SaveError<E>),
    #[error(transparent)]
    Recording(#[from] RecordingError),
    #[error("successor needs current prepared admission or editing-only diagnostics")]
    UnpreparedSuccessor,
}

#[must_use]
pub struct ManagedReplacementOwners<P, C: CaptureBackend, Q, D: CaptureBackend> {
    pub incumbent: RecordingOwner<P, C>,
    pub successor: RecordingOwner<Q, D>,
}

#[must_use]
pub struct ManagedReplacementRefusal<
    P,
    C: CaptureBackend,
    Q,
    D: CaptureBackend,
    E: std::error::Error + 'static,
> {
    pub owners: ManagedReplacementOwners<P, C, Q, D>,
    pub reason: ManagedReplacementError<E>,
}
pub type ManagedReplacementPreparation<'a, S, P, C, Q, D> = Result<
    PreparedManagedReplacement<'a, S, P, C, Q, D>,
    Box<ManagedReplacementRefusal<P, C, Q, D, <S as SaveBackend>::Error>>,
>;
impl<P, C: CaptureBackend, Q, D: CaptureBackend, E: std::error::Error + 'static> std::fmt::Debug
    for ManagedReplacementRefusal<P, C, Q, D, E>
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManagedReplacementRefusal")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// Registration owns no successor application; the managed recorder owns it.
struct PreparedRegistration<'a, S: SaveBackend> {
    incumbent: &'a mut SessionState,
    successor: SessionState,
    last_session: &'a mut SessionOrdinal,
    root: &'a Arc<()>,
    recovery: &'a mut [Option<RecoveryRow<S>>],
    offer_pending: bool,
    disposition: CloseDisposition,
    cleanup: ClosePreparation<S::Error>,
}
impl<S: SaveBackend> PreparedRegistration<'_, S> {
    fn commit(self) -> (SaveSessionId, SaveSessionClosure<S::Error>) {
        let id = self.successor.id.clone();
        *self.last_session = self.successor.id.ordinal;
        let closed = std::mem::replace(self.incumbent, self.successor);
        let receipt = SaveHost::<S>::finish_close_deferred(
            self.root,
            self.offer_pending,
            self.recovery,
            closed,
            self.disposition,
            self.cleanup,
        );
        (id, receipt)
    }
}

/// Own both recording backends through retirement. No edit, arm, input, save or
/// restart interface is available. Dropping is not a retirement acknowledgement;
/// trusted hosts must retain this value or explicitly recover both owners.
#[must_use]
pub struct PreparedManagedReplacement<
    'a,
    S: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    registration: PreparedRegistration<'a, S>,
    owners: ManagedReplacementOwners<P, C, Q, D>,
}

#[must_use]
pub enum ManagedReplacementProgress<
    'a,
    S: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    Pending {
        prepared: PreparedManagedReplacement<'a, S, P, C, Q, D>,
        reason: RecordingError,
    },
    Ready(ReadyManagedReplacement<'a, S, P, C, Q, D>),
}

/// Only actual managed closure can construct this final commit capability.
#[must_use]
pub struct ReadyManagedReplacement<
    'a,
    S: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    registration: PreparedRegistration<'a, S>,
    successor: RecordingOwner<Q, D>,
    retired_application: ApplicationService<P>,
    retired_backend: C,
}

#[must_use]
pub struct ManagedReplacement<
    P,
    C: CaptureBackend,
    Q,
    D: CaptureBackend,
    E: std::error::Error + 'static,
> {
    pub session: SaveSessionId,
    pub current: RecordingOwner<Q, D>,
    pub closed: SaveSessionClosure<E>,
    pub retired_application: ApplicationService<P>,
    pub retired_backend: C,
}

impl<'a, S: SaveBackend, P, C: CaptureRuntimeBackend<P>, Q, D: CaptureRuntimeBackend<Q>>
    PreparedManagedReplacement<'a, S, P, C, Q, D>
{
    pub fn read(&self) -> ApplicationRead {
        self.owners.incumbent.read()
    }
    pub fn successor_read(&self) -> ApplicationRead {
        self.owners.successor.read()
    }
    pub fn runtime_backend_status(&self) -> &C::RuntimeStatus {
        self.owners.incumbent.runtime_backend_status()
    }
    pub fn request_runtime_end(&mut self) -> Result<(), RecordingError> {
        self.owners.incumbent.request_runtime_end()
    }
    pub fn collect_runtime(&mut self) -> Result<RuntimeCollectionReply, RecordingError> {
        self.owners.incumbent.collect_runtime()
    }
    /// Existing incumbent callback progress only; never renders the successor.
    pub fn render_incumbent(&mut self, input: C::RenderInput<'_>) -> C::RenderReceipt {
        self.owners.incumbent.render_runtime(input)
    }
    pub fn abort(self) -> ManagedReplacementOwners<P, C, Q, D> {
        self.owners
    }
    pub fn try_finish(self) -> ManagedReplacementProgress<'a, S, P, C, Q, D> {
        if !self.owners.incumbent.read().runtime().is_ended() {
            return ManagedReplacementProgress::Pending {
                prepared: self,
                reason: RecordingError::Unresolved,
            };
        }
        let Self {
            registration,
            owners:
                ManagedReplacementOwners {
                    incumbent,
                    successor,
                },
        } = self;
        match incumbent.release_with_reason() {
            RecordingRelease::Retained {
                owner: incumbent,
                reason,
            } => ManagedReplacementProgress::Pending {
                prepared: Self {
                    registration,
                    owners: ManagedReplacementOwners {
                        incumbent,
                        successor,
                    },
                },
                reason,
            },
            RecordingRelease::Closed {
                application,
                backend,
            } => ManagedReplacementProgress::Ready(ReadyManagedReplacement {
                registration,
                successor,
                retired_application: application,
                retired_backend: backend,
            }),
        }
    }
}
impl<S: SaveBackend, P, C: CaptureRuntimeBackend<P>, Q, D: CaptureRuntimeBackend<Q>>
    ReadyManagedReplacement<'_, S, P, C, Q, D>
{
    /// No allocation, minting, validation, application binding or fallible content
    /// publication remains. Recovery I/O is deferred in the close receipt; call
    /// SaveHost::retry_cleanup only after this committed outcome is observable.
    pub fn commit(self) -> ManagedReplacement<P, C, Q, D, S::Error> {
        let (session, closed) = self.registration.commit();
        ManagedReplacement {
            session,
            current: self.successor,
            closed,
            retired_application: self.retired_application,
            retired_backend: self.retired_backend,
        }
    }
}

/// Internal registration provenance; Native is used only after a trusted read
/// under the root's uninterrupted exclusive file authority.
pub(super) enum ManagedRegistration {
    Unsaved,
    Native(SavePath, Option<crate::format::PublicationId>),
}

impl<S: SaveBackend> SaveHost<S> {
    /// Trusted unsaved lifetime-replacement component, not a native/import
    /// product handler. Prepare the successor's actual compilation/admission,
    /// independent ledger and complete backing before invoking this method.
    /// The product handler additionally owns namespace/job/instance provenance.
    pub fn prepare_managed_replacement<
        P,
        C: CaptureRuntimeBackend<P>,
        Q,
        D: CaptureRuntimeBackend<Q>,
    >(
        &mut self,
        id: &SaveSessionId,
        incumbent: RecordingOwner<P, C>,
        successor: RecordingOwner<Q, D>,
        intent: ManagedReplacementIntent,
    ) -> ManagedReplacementPreparation<'_, S, P, C, Q, D> {
        self.prepare_managed_replacement_for(
            id,
            incumbent,
            successor,
            intent,
            ManagedRegistration::Unsaved,
        )
    }
    pub(super) fn prepare_managed_replacement_for<
        P,
        C: CaptureRuntimeBackend<P>,
        Q,
        D: CaptureRuntimeBackend<Q>,
    >(
        &mut self,
        id: &SaveSessionId,
        incumbent: RecordingOwner<P, C>,
        successor: RecordingOwner<Q, D>,
        intent: ManagedReplacementIntent,
        registration: ManagedRegistration,
    ) -> ManagedReplacementPreparation<'_, S, P, C, Q, D> {
        let preparation = (|| {
            incumbent.preflight_replacement_capture()?;
            successor.preflight_replacement_successor()?;
            let app = incumbent.application();
            if app.read().snapshot().revision().expected() != intent.expected
                || app.history_state().map_err(SaveError::from)? != intent.history
            {
                return Err(ManagedReplacementError::File(SaveError::ReplacementChanged));
            }
            let index = self.session_index(id)?;
            self.check_close(index, app, intent.close)?;
            let next = successor.application();
            let read = next.read();
            if read.snapshot().revision().ordinal().as_u64() != 0 || !next.history().is_empty() {
                return Err(ManagedReplacementError::File(SaveError::NotFreshLoad));
            }
            let revision = read.snapshot().revision();
            let runtime = read.runtime();
            let failed = !runtime.has_runtime_claims()
                && runtime.last_failure().is_some_and(|failure| {
                    failure.revision() == revision && failure.session() == runtime.session()
                });
            if runtime.is_ended()
                || runtime.compiling().is_some()
                || runtime.audible().is_some()
                || (runtime.installing() != Some(revision) && !failed)
            {
                return Err(ManagedReplacementError::UnpreparedSuccessor);
            }
            let cleanup = self.prepare_close_cleanup(index, intent.close)?;
            let (active, saved, publication) = match registration {
                ManagedRegistration::Unsaved => (None, false, None),
                ManagedRegistration::Native(path, publication) => (Some(path), true, publication),
            };
            let (index, mut state) = self.prepare_registration(next, active, saved, Some(index))?;
            state.saved_publication = publication;
            state.recovery_base_publication = publication;
            Ok((index, state, cleanup))
        })();
        let owners = ManagedReplacementOwners {
            incumbent,
            successor,
        };
        let (index, state, cleanup) = match preparation {
            Ok(value) => value,
            Err(reason) => return Err(Box::new(ManagedReplacementRefusal { owners, reason })),
        };
        let Some(incumbent) = self
            .sessions
            .get_mut(index)
            .and_then(|slot| slot.state.as_mut())
        else {
            return Err(Box::new(ManagedReplacementRefusal {
                owners,
                reason: ManagedReplacementError::File(SaveError::ExpiredSession),
            }));
        };
        Ok(PreparedManagedReplacement {
            owners,
            registration: PreparedRegistration {
                incumbent,
                successor: state,
                last_session: &mut self.last_session,
                root: &self.root,
                recovery: &mut self.recovery,
                offer_pending: self.offer.is_some(),
                disposition: intent.close,
                cleanup,
            },
        })
    }
}

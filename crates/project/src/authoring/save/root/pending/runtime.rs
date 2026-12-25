//! Native pending-open provenance meets managed custody and file registration.
use super::*;
use crate::authoring::{
    application::ApplicationRead,
    recording::{
        CaptureBackend, CaptureRuntimeBackend, PreparedProjectRecording, ProjectOverlapBytes,
        ProjectRecordingRefusal, RecordingError, RecordingLimits, RecordingOwner,
        RuntimeCollectionReply,
    },
    revision::OpenInstanceId,
};

#[must_use]
pub struct PreparedPendingRecording<P, D: CaptureBackend> {
    reservation: PendingOpenReservation,
    prepared: PreparedProjectRecording<P, D>,
}
impl<P, D: CaptureBackend> PreparedPendingRecording<P, D> {
    pub const fn reservation(&self) -> &PendingOpenReservation {
        &self.reservation
    }
    pub fn read(&self) -> ApplicationRead {
        self.prepared.read()
    }
    /// Abort is explicit custody recovery. Cancel the root's reservation and close
    /// the returned recorder through its actual lifecycle; no forced disposal.
    pub fn abort(self) -> PendingRecordingAbort<P, D> {
        PendingRecordingAbort {
            reservation: self.reservation,
            owner: self.prepared.abort(),
        }
    }
}
impl<P, D: CaptureRuntimeBackend<P>> PreparedPendingRecording<P, D> {
    pub fn compile_runtime(
        &mut self,
    ) -> Result<Option<crate::authoring::compilation::CompilationCompletion<P>>, RecordingError>
    {
        self.prepared.compile_runtime()
    }
    pub fn prepare_runtime_activation(&mut self) -> Result<bool, RecordingError> {
        self.prepared.prepare_runtime_activation()
    }
    pub fn runtime_backend_status(&self) -> &D::RuntimeStatus {
        self.prepared.runtime_backend_status()
    }
}

#[must_use]
pub struct PendingRecordingAbort<P, D: CaptureBackend> {
    pub reservation: PendingOpenReservation,
    pub owner: RecordingOwner<P, D>,
}

#[must_use]
pub enum PendingRecordingRefusal<E: std::error::Error + 'static, P, D: CaptureBackend> {
    Request {
        staged: Box<StagedPendingApplication<P>>,
        backend: D,
        reason: FileOpenError<E>,
    },
    Recorder {
        reservation: PendingOpenReservation,
        refusal: Box<ProjectRecordingRefusal<P, D>>,
    },
}
pub type PendingRecordingPreparation<E, P, D> =
    Result<PreparedPendingRecording<P, D>, Box<PendingRecordingRefusal<E, P, D>>>;
impl<E: std::error::Error + 'static, P, D: CaptureBackend> std::fmt::Debug
    for PendingRecordingRefusal<E, P, D>
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Request { reason, .. } => f
                .debug_struct("Request")
                .field("reason", reason)
                .finish_non_exhaustive(),
            Self::Recorder { refusal, .. } => f
                .debug_struct("Recorder")
                .field("refusal", refusal)
                .finish_non_exhaustive(),
        }
    }
}

impl<B: SaveBackend> ProjectFileRoot<B> {
    /// Validate the still-pending reservation under root authority, then build the
    /// exact successor with combined overlap admission before native binding.
    pub fn prepare_pending_recording<P, C: CaptureBackend, Q, D: CaptureBackend>(
        &mut self,
        staged: StagedPendingApplication<Q>,
        incumbent: &RecordingOwner<P, C>,
        backend: D,
        limits: RecordingLimits,
        budget: ProjectOverlapBytes,
    ) -> PendingRecordingPreparation<B::Error, Q, D> {
        if let Err(reason) = self.check_pending_open(&staged.reservation, incumbent.application()) {
            return Err(Box::new(PendingRecordingRefusal::Request {
                staged: Box::new(staged),
                backend,
                reason,
            }));
        }
        let StagedPendingApplication {
            reservation,
            application,
        } = staged;
        match incumbent.build_project_successor(application, backend, limits, budget) {
            Ok(prepared) => Ok(PreparedPendingRecording {
                reservation,
                prepared,
            }),
            Err(refusal) => Err(Box::new(PendingRecordingRefusal::Recorder {
                reservation,
                refusal,
            })),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PendingReplacementError<E: std::error::Error + 'static> {
    #[error(transparent)]
    Request(#[from] FileOpenError<E>),
    #[error(transparent)]
    Recording(#[from] RecordingError),
}

#[must_use]
pub enum PendingReplacementRefusal<
    E: std::error::Error + 'static,
    P,
    C: CaptureBackend,
    Q,
    D: CaptureBackend,
> {
    Request {
        incumbent: RecordingOwner<P, C>,
        successor: PreparedPendingRecording<Q, D>,
        reason: PendingReplacementError<E>,
    },
    Managed {
        owners: ManagedReplacementOwners<P, C, Q, D>,
        reservation: PendingOpenReservation,
        reason: ManagedReplacementError<E>,
    },
}
impl<E: std::error::Error + 'static, P, C: CaptureBackend, Q, D: CaptureBackend> std::fmt::Debug
    for PendingReplacementRefusal<E, P, C, Q, D>
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Request { reason, .. } => f
                .debug_struct("Request")
                .field("reason", reason)
                .finish_non_exhaustive(),
            Self::Managed { reason, .. } => f
                .debug_struct("Managed")
                .field("reason", reason)
                .finish_non_exhaustive(),
        }
    }
}

struct PendingCommitMetadata {
    reservation: PendingOpenReservation,
    opened: OpenInstanceId,
}

#[must_use]
pub struct PreparedPendingReplacement<
    'a,
    B: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    transition: PreparedManagedReplacement<'a, B, P, C, Q, D>,
    admission: &'a mut Option<AdmittedNamespace>,
    pending: &'a mut [Option<PendingNamespace>],
    metadata: PendingCommitMetadata,
}

#[must_use]
pub struct ReadyPendingReplacement<
    'a,
    B: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    transition: ReadyManagedReplacement<'a, B, P, C, Q, D>,
    admission: &'a mut Option<AdmittedNamespace>,
    pending: &'a mut [Option<PendingNamespace>],
    metadata: PendingCommitMetadata,
}

#[must_use]
pub enum PendingReplacementProgress<
    'a,
    B: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    Pending {
        prepared: PreparedPendingReplacement<'a, B, P, C, Q, D>,
        reason: RecordingError,
    },
    Ready(ReadyPendingReplacement<'a, B, P, C, Q, D>),
}

#[must_use]
pub struct PendingReplacementAbort<P, C: CaptureBackend, Q, D: CaptureBackend> {
    pub owners: ManagedReplacementOwners<P, C, Q, D>,
    pub reservation: PendingOpenReservation,
}

#[must_use]
pub struct CommittedPendingReplacement<
    P,
    C: CaptureBackend,
    Q,
    D: CaptureBackend,
    E: std::error::Error + 'static,
> {
    pub previous: OpenInstanceId,
    pub opened: OpenInstanceId,
    pub replacement: ManagedReplacement<P, C, Q, D, E>,
}

pub type PendingReplacementPreparation<'a, B, P, C, Q, D> = Result<
    PreparedPendingReplacement<'a, B, P, C, Q, D>,
    Box<PendingReplacementRefusal<<B as SaveBackend>::Error, P, C, Q, D>>,
>;

impl<B: SaveBackend> ProjectFileRoot<B> {
    /// Recheck reservation and actual overlap under whole-owner custody before the
    /// managed guard may begin retirement. Every refusal retains both owners.
    pub fn prepare_pending_replacement<
        P,
        C: CaptureRuntimeBackend<P>,
        Q,
        D: CaptureRuntimeBackend<Q>,
    >(
        &mut self,
        incumbent: RecordingOwner<P, C>,
        successor: PreparedPendingRecording<Q, D>,
    ) -> PendingReplacementPreparation<'_, B, P, C, Q, D> {
        let checked = (|| {
            self.check_pending_open(&successor.reservation, incumbent.application())?;
            Ok::<_, PendingReplacementError<B::Error>>(
                successor.prepared.check_incumbent(&incumbent)?,
            )
        })();
        if let Err(reason) = checked {
            return Err(Box::new(PendingReplacementRefusal::Request {
                incumbent,
                successor,
                reason,
            }));
        }
        let Some(admission) = self.admitted.iter_mut().find(|row| {
            row.as_ref()
                .is_some_and(|row| row.session == successor.reservation.session)
        }) else {
            return Err(Box::new(PendingReplacementRefusal::Request {
                incumbent,
                successor,
                reason: FileOpenError::File(SaveError::ExpiredSession).into(),
            }));
        };
        let opened = successor.read().snapshot().revision().instance();
        let PreparedPendingRecording {
            reservation,
            prepared,
        } = successor;
        match self.host.prepare_managed_replacement(
            &reservation.session,
            incumbent,
            prepared.into_managed_owner(),
            reservation.intent,
        ) {
            Ok(transition) => Ok(PreparedPendingReplacement {
                transition,
                admission,
                pending: &mut self.pending,
                metadata: PendingCommitMetadata {
                    reservation,
                    opened,
                },
            }),
            Err(refusal) => {
                let ManagedReplacementRefusal { owners, reason } = *refusal;
                Err(Box::new(PendingReplacementRefusal::Managed {
                    owners,
                    reservation,
                    reason,
                }))
            }
        }
    }
}

impl<'a, B: SaveBackend, P, C: CaptureRuntimeBackend<P>, Q, D: CaptureRuntimeBackend<Q>>
    PreparedPendingReplacement<'a, B, P, C, Q, D>
{
    pub fn read(&self) -> ApplicationRead {
        self.transition.read()
    }
    pub fn successor_read(&self) -> ApplicationRead {
        self.transition.successor_read()
    }
    pub fn runtime_backend_status(&self) -> &C::RuntimeStatus {
        self.transition.runtime_backend_status()
    }
    pub fn request_runtime_end(&mut self) -> Result<(), RecordingError> {
        self.transition.request_runtime_end()
    }
    pub fn collect_runtime(&mut self) -> Result<RuntimeCollectionReply, RecordingError> {
        self.transition.collect_runtime()
    }
    pub fn render_incumbent(&mut self, input: C::RenderInput<'_>) -> C::RenderReceipt {
        self.transition.render_incumbent(input)
    }
    pub fn abort(self) -> PendingReplacementAbort<P, C, Q, D> {
        PendingReplacementAbort {
            owners: self.transition.abort(),
            reservation: self.metadata.reservation,
        }
    }
    pub fn try_finish(self) -> PendingReplacementProgress<'a, B, P, C, Q, D> {
        let Self {
            transition,
            admission,
            pending,
            metadata,
        } = self;
        match transition.try_finish() {
            ManagedReplacementProgress::Pending { prepared, reason } => {
                PendingReplacementProgress::Pending {
                    prepared: Self {
                        transition: prepared,
                        admission,
                        pending,
                        metadata,
                    },
                    reason,
                }
            }
            ManagedReplacementProgress::Ready(transition) => {
                PendingReplacementProgress::Ready(ReadyPendingReplacement {
                    transition,
                    admission,
                    pending,
                    metadata,
                })
            }
        }
    }
}

impl<B: SaveBackend, P, C: CaptureRuntimeBackend<P>, Q, D: CaptureRuntimeBackend<Q>>
    ReadyPendingReplacement<'_, B, P, C, Q, D>
{
    /// Metadata-only infallible cut. Admission storage was prepared before
    /// retirement. Backend cleanup remains explicit afterwards.
    pub fn commit(self) -> CommittedPendingReplacement<P, C, Q, D, B::Error> {
        let replacement = self.transition.commit();
        *self.admission = Some(AdmittedNamespace {
            session: replacement.session.clone(),
            namespace: self.metadata.reservation.namespace,
        });
        for pending in self.pending {
            if pending
                .as_ref()
                .is_some_and(|row| row.session == self.metadata.reservation.session)
            {
                let _cancelled = pending.take();
            }
        }
        CommittedPendingReplacement {
            previous: self.metadata.reservation.intent.expected.instance(),
            opened: self.metadata.opened,
            replacement,
        }
    }
}

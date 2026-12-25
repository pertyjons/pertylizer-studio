//! Synchronous native read and replacement under uninterrupted file authority.
use super::super::managed::ManagedRegistration;
use super::*;
use crate::authoring::{
    application::ApplicationRead,
    compilation::{CompilationCompletion, RuntimeDiagnostics},
    recording::{
        CaptureBackend, CaptureRuntimeBackend, PreparedProjectRecording, ProjectOverlapBytes,
        ProjectRecordingRefusal, RecordingError, RecordingLimits, RecordingOwner,
        RuntimeCollectionReply,
    },
    revision::OpenInstanceId,
};

#[derive(Debug, Clone, Copy)]
pub struct ProjectReplacementLimits {
    pub application: ApplicationLimits,
    pub recording: RecordingLimits,
    pub overlap: ProjectOverlapBytes,
}
#[must_use]
pub struct NativeOpenIntent {
    pub session: SaveSessionId,
    pub path: SavePath,
    pub replacement: ManagedReplacementIntent,
}
#[derive(Debug, thiserror::Error)]
pub enum NativeOpenError<E: std::error::Error + 'static> {
    #[error(transparent)]
    File(#[from] SaveError<E>),
    #[error(transparent)]
    Recording(#[from] RecordingError),
    #[error("fresh native successor returned no current compilation outcome")]
    Compilation,
    #[error("fresh native successor did not prepare its activation")]
    Activation,
}
#[must_use]
pub enum NativeReplacementRefusal<
    E: std::error::Error + 'static,
    P,
    C: CaptureBackend,
    Q,
    D: CaptureBackend,
> {
    Before {
        incumbent: RecordingOwner<P, C>,
        backend: D,
        reason: NativeOpenError<E>,
    },
    Recorder {
        incumbent: RecordingOwner<P, C>,
        refusal: Box<ProjectRecordingRefusal<Q, D>>,
    },
    Prepared {
        incumbent: RecordingOwner<P, C>,
        successor: Box<PreparedProjectRecording<Q, D>>,
        reason: NativeOpenError<E>,
        superseded: Option<Box<Result<Q, RuntimeDiagnostics>>>,
    },
    Managed {
        owners: Box<ManagedReplacementOwners<P, C, Q, D>>,
        reason: ManagedReplacementError<E>,
    },
}
impl<E: std::error::Error + 'static, P, C: CaptureBackend, Q, D: CaptureBackend> std::fmt::Debug
    for NativeReplacementRefusal<E, P, C, Q, D>
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Before { reason, .. } => f
                .debug_struct("Before")
                .field("reason", reason)
                .finish_non_exhaustive(),
            Self::Recorder { refusal, .. } => f
                .debug_struct("Recorder")
                .field("refusal", refusal)
                .finish_non_exhaustive(),
            Self::Prepared { reason, .. } => f
                .debug_struct("Prepared")
                .field("reason", reason)
                .finish_non_exhaustive(),
            Self::Managed { reason, .. } => f
                .debug_struct("Managed")
                .field("reason", reason)
                .finish_non_exhaustive(),
        }
    }
}
struct NativeCommitMetadata {
    previous_session: SaveSessionId,
    previous: OpenInstanceId,
    opened: OpenInstanceId,
    namespace: ProjectNamespace,
}
#[must_use]
pub struct PreparedNativeReplacement<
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
    metadata: NativeCommitMetadata,
}
#[must_use]
pub struct ReadyNativeReplacement<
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
    metadata: NativeCommitMetadata,
}
#[must_use]
pub enum NativeReplacementProgress<
    'a,
    B: SaveBackend,
    P,
    C: CaptureRuntimeBackend<P>,
    Q,
    D: CaptureRuntimeBackend<Q>,
> {
    Pending {
        prepared: PreparedNativeReplacement<'a, B, P, C, Q, D>,
        reason: RecordingError,
    },
    Ready(ReadyNativeReplacement<'a, B, P, C, Q, D>),
}
#[must_use]
pub struct NativeProjectReplacement<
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
pub type NativeReplacementPreparation<'a, B, P, C, Q, D> = Result<
    PreparedNativeReplacement<'a, B, P, C, Q, D>,
    Box<NativeReplacementRefusal<<B as SaveBackend>::Error, P, C, Q, D>>,
>;

impl<B: SaveBackend> ProjectFileRoot<B> {
    /// Own the incumbent before ordinary checks/minting. Read the exact path
    /// while exclusively borrowing the file root, and retain that borrow through
    /// retirement and publication/refusal. A prepared application supplied by a
    /// frontend can never grant native saved-file authority through this entry.
    ///
    /// The read authority remains exclusive while the returned guard is live:
    /// ```compile_fail,E0502
    /// use perty_project::authoring::{
    ///     recording::{CaptureRuntimeBackend, RecordingOwner},
    ///     save::{NativeOpenIntent, ProjectFileRoot, ProjectReplacementLimits, SaveBackend},
    /// };
    /// fn fenced<B: SaveBackend, P, C: CaptureRuntimeBackend<P>, Q, D: CaptureRuntimeBackend<Q>>(
    ///     root: &mut ProjectFileRoot<B>, incumbent: RecordingOwner<P, C>, backend: D,
    ///     intent: NativeOpenIntent, limits: ProjectReplacementLimits,
    /// ) {
    ///     let guard = root.prepare_native_replacement::<P, C, Q, D>(incumbent, backend, intent, limits).unwrap();
    ///     let _files = root.files();
    ///     let _current = guard.read();
    /// }
    /// ```
    pub fn prepare_native_replacement<
        P,
        C: CaptureRuntimeBackend<P>,
        Q,
        D: CaptureRuntimeBackend<Q>,
    >(
        &mut self,
        incumbent: RecordingOwner<P, C>,
        backend: D,
        intent: NativeOpenIntent,
        limits: ProjectReplacementLimits,
    ) -> NativeReplacementPreparation<'_, B, P, C, Q, D> {
        let prepared = (|| {
            let index = self.host.session_index(&intent.session)?;
            self.host
                .check_close(index, incumbent.application(), intent.replacement.close)?;
            if incumbent.read().snapshot().revision().expected() != intent.replacement.expected
                || incumbent
                    .application()
                    .history_state()
                    .map_err(SaveError::from)?
                    != intent.replacement.history
            {
                return Err(NativeOpenError::File(SaveError::ReplacementChanged));
            }
            incumbent.preflight_project_backend(&backend, limits.recording, limits.overlap)?;
            let _registration = self
                .host
                .preflight_registration(Some(&intent.path), Some(index))?;
            if !self
                .admitted
                .iter()
                .flatten()
                .any(|row| row.session == intent.session)
            {
                return Err(NativeOpenError::File(SaveError::ExpiredSession));
            }
            let loaded = self
                .host
                .backend
                .load_project(&intent.path)
                .map_err(SaveError::Backend)?;
            let publication = loaded.publication();
            let application =
                SaveHost::<B>::open_loaded(loaded, &mut self.instances, limits.application)?;
            Ok::<_, NativeOpenError<B::Error>>((application, publication))
        })();
        let (application, publication) = match prepared {
            Ok(application) => application,
            Err(reason) => {
                return Err(Box::new(NativeReplacementRefusal::Before {
                    incumbent,
                    backend,
                    reason,
                }));
            }
        };
        let mut successor = match incumbent.build_project_successor(
            application,
            backend,
            limits.recording,
            limits.overlap,
        ) {
            Ok(successor) => successor,
            Err(refusal) => {
                return Err(Box::new(NativeReplacementRefusal::Recorder {
                    incumbent,
                    refusal,
                }));
            }
        };
        let completion = successor.compile_runtime();
        let refusal = match completion {
            Ok(Some(CompilationCompletion::Prepared)) => {
                match successor.prepare_runtime_activation() {
                    Ok(true) => None,
                    Ok(false) => {
                        let read = successor.read();
                        let runtime = read.runtime();
                        let failed = !runtime.has_runtime_claims()
                            && runtime.last_failure().is_some_and(|failure| {
                                failure.revision() == read.snapshot().revision()
                                    && failure.session() == runtime.session()
                            });
                        if failed {
                            None
                        } else {
                            Some((NativeOpenError::Activation, None))
                        }
                    }
                    Err(reason) => Some((reason.into(), None)),
                }
            }
            Ok(Some(CompilationCompletion::Failed)) => None,
            Ok(Some(CompilationCompletion::Superseded(outcome))) => {
                Some((NativeOpenError::Compilation, Some(Box::new(outcome))))
            }
            Ok(None) => Some((NativeOpenError::Compilation, None)),
            Err(reason) => Some((reason.into(), None)),
        };
        if let Some((reason, superseded)) = refusal {
            return Err(Box::new(NativeReplacementRefusal::Prepared {
                incumbent,
                successor: Box::new(successor),
                reason,
                superseded,
            }));
        }
        if let Err(reason) = successor.check_incumbent(&incumbent) {
            return Err(Box::new(NativeReplacementRefusal::Prepared {
                incumbent,
                successor: Box::new(successor),
                reason: reason.into(),
                superseded: None,
            }));
        }
        let Some(admission) = self.admitted.iter_mut().find(|row| {
            row.as_ref()
                .is_some_and(|row| row.session == intent.session)
        }) else {
            return Err(Box::new(NativeReplacementRefusal::Prepared {
                incumbent,
                successor: Box::new(successor),
                reason: SaveError::ExpiredSession.into(),
                superseded: None,
            }));
        };
        let read = successor.read();
        let metadata = NativeCommitMetadata {
            previous_session: intent.session.clone(),
            previous: intent.replacement.expected.instance(),
            opened: read.snapshot().revision().instance(),
            namespace: read.snapshot().document().data().allocation.namespace(),
        };
        match self.host.prepare_managed_replacement_for(
            &intent.session,
            incumbent,
            successor.into_managed_owner(),
            intent.replacement,
            ManagedRegistration::Native(intent.path, publication),
        ) {
            Ok(transition) => Ok(PreparedNativeReplacement {
                transition,
                admission,
                pending: &mut self.pending,
                metadata,
            }),
            Err(refusal) => {
                let ManagedReplacementRefusal { owners, reason } = *refusal;
                Err(Box::new(NativeReplacementRefusal::Managed {
                    owners: Box::new(owners),
                    reason,
                }))
            }
        }
    }
}
impl<'a, B: SaveBackend, P, C: CaptureRuntimeBackend<P>, Q, D: CaptureRuntimeBackend<Q>>
    PreparedNativeReplacement<'a, B, P, C, Q, D>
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
    /// Return actual owner states; interruption already observed is not undone.
    pub fn abort(self) -> ManagedReplacementOwners<P, C, Q, D> {
        self.transition.abort()
    }
    pub fn try_finish(self) -> NativeReplacementProgress<'a, B, P, C, Q, D> {
        let Self {
            transition,
            admission,
            pending,
            metadata,
        } = self;
        match transition.try_finish() {
            ManagedReplacementProgress::Pending { prepared, reason } => {
                NativeReplacementProgress::Pending {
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
                NativeReplacementProgress::Ready(ReadyNativeReplacement {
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
    ReadyNativeReplacement<'_, B, P, C, Q, D>
{
    pub fn commit(self) -> NativeProjectReplacement<P, C, Q, D, B::Error> {
        let replacement = self.transition.commit();
        *self.admission = Some(AdmittedNamespace {
            session: replacement.session.clone(),
            namespace: self.metadata.namespace,
        });
        for pending in self.pending {
            if pending
                .as_ref()
                .is_some_and(|row| row.session == self.metadata.previous_session)
            {
                let _cancelled = pending.take();
            }
        }
        NativeProjectReplacement {
            previous: self.metadata.previous,
            opened: self.metadata.opened,
            replacement,
        }
    }
}

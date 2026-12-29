//! Serial ownership of file authority and the retained instance mint.

use super::*;
use crate::{
    authoring::{NamespaceGenerationError, NamespaceGenerator, revision::OpenInstanceCount},
    identity::ProjectNamespace,
};

#[derive(Debug, thiserror::Error)]
pub enum FileOpenError<E: std::error::Error + 'static> {
    #[error(transparent)]
    File(#[from] SaveError<E>),
    #[error(transparent)]
    Namespace(#[from] NamespaceGenerationError),
    #[error(transparent)]
    Initial(#[from] FreshProjectRootError),
    #[error("loaded project namespace does not match the generated namespace")]
    NamespaceMismatch,
}
type OpenResult<T, B> = Result<T, FileOpenError<<B as SaveBackend>::Error>>;

struct AdmittedNamespace {
    session: SaveSessionId,
    namespace: ProjectNamespace,
}

/// Keep one root for the application lifetime. Its mint is private and never
/// releases issued tokens. No mutable SaveHost or registry escape is provided.
/// Cold opens create separate lifetimes.
#[must_use]
pub struct ProjectFileRoot<B: SaveBackend> {
    host: SaveHost<B>,
    instances: OpenInstanceRegistry,
    admitted: Vec<Option<AdmittedNamespace>>,
}
impl<B: SaveBackend> ProjectFileRoot<B> {
    pub fn new(
        backend: B,
        saves: SaveLimits,
        instances: OpenInstanceCount,
    ) -> Result<Self, SaveBuildError<B>> {
        let metadata = (|| {
            let mut admitted = Vec::new();
            admitted.try_reserve_exact(saves.sessions.get())?;
            admitted.resize_with(saves.sessions.get(), || None);
            Ok::<_, std::collections::TryReserveError>(admitted)
        })();
        let admitted = match metadata {
            Ok(value) => value,
            Err(error) => {
                return Err(SaveBuildError {
                    backend,
                    cause: SaveError::Allocation(error),
                });
            }
        };
        Ok(Self {
            host: SaveHost::new(backend, saves)?,
            instances: OpenInstanceRegistry::new(instances),
            admitted,
        })
    }

    pub fn registered_instance_count(&self) -> OpenInstanceCount {
        self.instances.registered_count()
    }
    /// Read-only file state. All mutation stays serialized through this root.
    pub fn files(&self) -> &SaveHost<B> {
        &self.host
    }

    /// Keep exclusive file authority across a separately prepared export. Every live project path and the recovery namespace are
    /// excluded. The caller owns the synchronous export writer and its result.
    pub fn publish_export<T, E>(
        &mut self,
        session: &SaveSessionId,
        path: &SavePath,
        writer: impl FnOnce(&SavePath) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<FileOpenError<B::Error>>,
    {
        self.check_session(session)?;
        self.host
            .check_published_session(session)
            .map_err(FileOpenError::from)?;
        self.host
            .check_destination(path, None, true)
            .map_err(FileOpenError::from)?;
        writer(path)
    }

    /// Verify that `session` is currently admitted on this file root.
    pub fn check_session(&self, session: &SaveSessionId) -> OpenResult<(), B> {
        self.host.session_index(session)?;
        self.admitted
            .iter()
            .flatten()
            .find(|row| &row.session == session)
            .ok_or(SaveError::ExpiredSession)?;
        Ok(())
    }
    fn vacant_admission(&mut self) -> OpenResult<&mut Option<AdmittedNamespace>, B> {
        self.admitted
            .iter_mut()
            .find(|row| row.is_none())
            .ok_or_else(|| SaveError::Capacity.into())
    }
    fn namespace_with(
        &self,
        fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> OpenResult<ProjectNamespace, B> {
        let mut excluded = Vec::new();
        excluded
            .try_reserve_exact(self.admitted.len())
            .map_err(SaveError::from)?;
        excluded.extend(self.admitted.iter().flatten().map(|row| row.namespace));
        Ok(NamespaceGenerator::generate_with(&excluded, fill)?)
    }

    /// New untitled document with a root-selected namespace and no saved marker.
    pub fn create_initial<P>(
        &mut self,
        application_limits: ApplicationLimits,
    ) -> OpenResult<(SaveSessionId, ApplicationService<P>), B> {
        let (session, application, ()) =
            self.create_unsaved_with(application_limits, |namespace| {
                let root = prepare_fresh_project_root(namespace)?;
                let loaded =
                    LoadedProject::new(root.candidate, crate::assets::CanonicalAssets::default())
                        .map_err(SaveError::from)?;
                Ok::<_, FileOpenError<B::Error>>((loaded, ()))
            })?;
        Ok((session, application))
    }

    /// Build a separate untitled document in a fresh root-selected namespace.
    /// The producer can retain session evidence alongside the loaded content.
    /// No incumbent is retired and no source path is registered. The exclusive
    /// borrow spans construction, validation and admission. An untitled
    /// session never inherits a publication ID from its source.
    pub fn create_unsaved_with<P, T, E>(
        &mut self,
        application_limits: ApplicationLimits,
        build: impl FnOnce(ProjectNamespace) -> Result<(LoadedProject, T), E>,
    ) -> Result<(SaveSessionId, ApplicationService<P>, T), E>
    where
        E: From<FileOpenError<B::Error>>,
    {
        let _registration = self
            .host
            .preflight_registration(None)
            .map_err(FileOpenError::from)?;
        self.vacant_admission()?;
        let namespace = self.namespace_with(getrandom::fill)?;
        let (loaded, evidence) = build(namespace)?;
        if loaded.document().data().allocation.namespace() != namespace {
            return Err(FileOpenError::NamespaceMismatch.into());
        }
        let (session, application) = self.open_detached(loaded, application_limits)?;
        Ok((session, application, evidence))
    }

    /// Open an already validated native document without a file association.
    /// Bundled examples retain their authored IDs and cannot confer a saved marker
    /// or manual publication witness. The open instance is always fresh.
    pub fn open_detached<P>(
        &mut self,
        loaded: LoadedProject,
        application_limits: ApplicationLimits,
    ) -> OpenResult<(SaveSessionId, ApplicationService<P>), B> {
        let _registration = self.host.preflight_registration(None)?;
        let namespace = loaded.document().data().allocation.namespace();
        let row = self
            .admitted
            .iter_mut()
            .find(|row| row.is_none())
            .ok_or(SaveError::Capacity)
            .map_err(FileOpenError::from)?;
        let application =
            SaveHost::<B>::open_loaded(loaded, &mut self.instances, application_limits)
                .map_err(FileOpenError::from)?;
        let session = self
            .host
            .register_new(&application)
            .map_err(FileOpenError::from)?;
        *row = Some(AdmittedNamespace {
            session: session.clone(),
            namespace,
        });
        Ok((session, application))
    }

    /// Trusted synchronous read under file authority into a distinct lifetime.
    /// Equal persisted namespaces across native files are deliberately allowed.
    pub fn open_native<P>(
        &mut self,
        path: SavePath,
        application_limits: ApplicationLimits,
    ) -> OpenResult<(SaveSessionId, ApplicationService<P>), B> {
        // A live writer must first confirm the replacement. Rereading its
        // visible bytes cannot mint a clean marker, including through an alias.
        for state in self
            .host
            .sessions
            .iter()
            .filter_map(|slot| slot.state.as_ref())
        {
            for (pending, _) in &state.uncertain_destinations {
                if self
                    .host
                    .backend
                    .same_destination(pending, &path)
                    .map_err(SaveError::Backend)?
                {
                    return Err(SaveError::UnconfirmedDestination.into());
                }
            }
        }
        let _registration = self.host.preflight_registration(Some(&path))?;
        let row = self
            .admitted
            .iter_mut()
            .find(|row| row.is_none())
            .ok_or(SaveError::Capacity)?;
        let (session, application) =
            self.host
                .open_saved(path, &mut self.instances, application_limits)?;
        let namespace = application
            .read()
            .snapshot()
            .document()
            .data()
            .allocation
            .namespace();
        *row = Some(AdmittedNamespace {
            session: session.clone(),
            namespace,
        });
        Ok((session, application))
    }

    /// Stage a cold successor for mounting. Its manual, recovery and export
    /// writes remain fenced until the identified incumbent is actually closed.
    pub fn stage_cold_open<P>(
        &mut self,
        incumbent: &SaveSessionId,
        owner: &ApplicationService<P>,
        intent: ColdOpenIntent,
        limits: ApplicationLimits,
    ) -> OpenResult<SaveRecoveryOpen<P, B::Error>, B> {
        self.check_session(incumbent)?;
        let index = self.host.session_index(incumbent)?;
        self.host.check_application(index, owner)?;
        if owner.read().runtime().has_runtime_claims() {
            return Err(SaveError::RuntimeStillActive.into());
        }
        self.host.check_published_session(incumbent)?;
        if self
            .host
            .sessions
            .iter()
            .filter_map(|slot| slot.state.as_ref())
            .any(|row| row.staged_for == Some(incumbent.ordinal))
        {
            return Err(SaveError::Capacity.into());
        }
        self.host.staging_for = Some(incumbent.ordinal);
        let opened = match intent {
            ColdOpenIntent::Native(path) => {
                self.open_native(path, limits)
                    .map(|(session, application)| SaveRecoveryOpen {
                        session,
                        application,
                        cleanup: None,
                    })
            }
            ColdOpenIntent::Recovery(id, mode) => self.open_recovery_as(&id, limits, mode),
        };
        self.host.staging_for = None;
        opened
    }

    pub fn preview_recovery(&mut self, id: &RecoveryId) -> OpenResult<LoadedProject, B> {
        Ok(self.host.preview_recovery(id)?)
    }
    pub fn offer_recovery(&mut self) -> OpenResult<RecoveryDiscovery, B> {
        Ok(self.host.offer_recovery()?)
    }
    pub fn open_recovered<P>(
        &mut self,
        offer: &RecoveryId,
        application_limits: ApplicationLimits,
    ) -> OpenResult<SaveRecoveryOpen<P, B::Error>, B> {
        self.open_recovery_as(offer, application_limits, RecoveryOpenMode::Reconnect)
    }
    pub fn open_recovery_unsaved<P>(
        &mut self,
        offer: &RecoveryId,
        application_limits: ApplicationLimits,
    ) -> OpenResult<SaveRecoveryOpen<P, B::Error>, B> {
        self.open_recovery_as(offer, application_limits, RecoveryOpenMode::Unsaved)
    }
    fn open_recovery_as<P>(
        &mut self,
        offer: &RecoveryId,
        application_limits: ApplicationLimits,
        mode: RecoveryOpenMode,
    ) -> OpenResult<SaveRecoveryOpen<P, B::Error>, B> {
        let _recovery = self.host.preflight_recovery_open::<P>(offer)?;
        let row = self
            .admitted
            .iter_mut()
            .find(|row| row.is_none())
            .ok_or(SaveError::Capacity)?;
        let opened = match mode {
            RecoveryOpenMode::Reconnect => {
                self.host
                    .open_recovered(offer, &mut self.instances, application_limits)?
            }
            RecoveryOpenMode::Unsaved => {
                self.host
                    .open_recovery_unsaved(offer, &mut self.instances, application_limits)?
            }
        };
        let namespace = opened
            .application
            .read()
            .snapshot()
            .document()
            .data()
            .allocation
            .namespace();
        *row = Some(AdmittedNamespace {
            session: opened.session.clone(),
            namespace,
        });
        Ok(opened)
    }
    pub fn request<P>(
        &mut self,
        session: &SaveSessionId,
        application: &ApplicationService<P>,
        expected: ExpectedRevision,
        intent: SaveIntent,
    ) -> OpenResult<SaveRequestId, B> {
        Ok(self.host.request(session, application, expected, intent)?)
    }
    pub fn cancel(&mut self, request: &SaveRequestId) -> OpenResult<SaveRequestId, B> {
        Ok(self.host.cancel(request)?)
    }
    pub fn publish_next(
        &mut self,
        session: &SaveSessionId,
    ) -> Result<Option<SavePublication<B::Error>>, SaveFailure<B::Error>> {
        self.host.publish_next(session)
    }
    pub fn retry_cleanup(
        &mut self,
        recovery: &RecoveryId,
    ) -> OpenResult<RecoveryCleanup<B::Error>, B> {
        Ok(self.host.retry_cleanup(recovery)?)
    }
    pub fn discard_offer(
        &mut self,
        recovery: &RecoveryId,
    ) -> OpenResult<RecoveryCleanup<B::Error>, B> {
        Ok(self.host.discard_offer(recovery)?)
    }
    pub fn abandon_recovery(
        &mut self,
        recovery: &RecoveryId,
    ) -> OpenResult<RecoveryAbandonment, B> {
        Ok(self.host.abandon_recovery(recovery)?)
    }
    pub fn retry_recovery_allocation(&mut self, session: &SaveSessionId) -> OpenResult<(), B> {
        Ok(self.host.retry_recovery_allocation(session)?)
    }
    pub fn abandon_recovery_allocation(
        &mut self,
        session: &SaveSessionId,
    ) -> OpenResult<RecoveryAllocationAbandonment, B> {
        Ok(self.host.abandon_recovery_allocation(session)?)
    }
    /// Trusted cold close; a live recorder must first obtain its real Closed witness.
    pub fn close<P>(
        &mut self,
        session: &SaveSessionId,
        application: &ApplicationService<P>,
        disposition: CloseDisposition,
    ) -> OpenResult<SaveSessionClosure<B::Error>, B> {
        self.host.session_index(session)?;
        let row = self
            .admitted
            .iter_mut()
            .find(|row| row.as_ref().is_some_and(|row| &row.session == session))
            .ok_or(SaveError::ExpiredSession)?;
        let receipt = self.host.close(session, application, disposition)?;
        let _closed = row.take();
        Ok(receipt)
    }
}

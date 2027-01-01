//! The application core behind an open Studio document.
mod close;
mod history;
mod limits;
mod workspace;
pub(crate) use close::CloseDocument;
use history::reclaim;
pub(crate) use limits::application_limits;
use limits::snapshot_budget;
pub(crate) use workspace::Workspace;
mod recovery;
pub(crate) use recovery::Offer;
mod takes;
pub(crate) use takes::OpenTake;
pub(crate) mod render;
use pert_ui::{ApplicationError, RuntimeError};
use perty_project::{
    assets::CanonicalAssets,
    authoring::{operations::*, revision::OpenInstanceCount},
};

/// The most operations one edit may hold. Saving a canvas layout for the first
/// time takes one for each module of an instrument. The same application-wide
/// budget bounds multi-note and multi-clip edits in a single undo step.
pub(crate) const OPERATIONS: usize = 1024;
const RETAINED_HISTORY: usize = 32;

pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

pub(crate) fn app_error(error: Error) -> RuntimeError {
    ApplicationError::from(error).into()
}

use perty_files::native_project::{
    InitialProjectIntent, NativeDocumentId, NativeFileLimits, NativeProjectFiles,
    NativeRecoveryRoot,
};
use perty_project::{
    archive::ArchiveLimits,
    authoring::{
        revision::{ExpectedRevision, ProjectSnapshot},
        save::*,
    },
};
use std::{cell::RefCell, path::Path, rc::Rc};

pub(crate) type SnapshotObserver = Box<dyn Fn(&ProjectSnapshot) -> Result<(), RuntimeError>>;

/// A mounted document holds an immutable observation of its current revision.
/// The workspace retains the sole mutable application and file authority.
pub(crate) struct Document {
    #[cfg(test)]
    pub(crate) last_operation: Option<OperationResult>,
    pub projection: Option<SnapshotObserver>,
    pub workspace: Workspace,
    pub(crate) id: NativeDocumentId,
    /// What a new project or an example held before anything was changed in it. Nothing is
    /// lost when that is left, although it was never saved.
    pristine: Option<HistoryStateId>,
    snapshot: ProjectSnapshot,
    pub status: Option<crate::console::Status>,
}
impl Document {
    pub fn stage_open(&self, path: &Path) -> Result<Self, Error> {
        self.check_take()?;
        let path = SavePath::try_from(std::path::absolute(path)?)?;
        let (id, cleanup) = self
            .workspace
            .files
            .borrow_mut()
            .stage_cold_open(&self.id, ColdOpenIntent::Native(path))?;
        let successor = self
            .workspace
            .with_candidate(&id, false, || self.workspace.document(id.clone()))?;
        if let Some(cleanup) = cleanup {
            successor.report_status(format!("Open cleanup: {cleanup:?}"));
        }
        Ok(successor)
    }
    /// Stages a project that has no file, such as a new one or an example.
    pub fn stage_detached(&self, project: LoadedProject) -> Result<Self, Error> {
        self.check_take()?;
        let id = self.workspace.files.borrow_mut().open_detached(project)?;
        self.workspace.with_candidate(&id, false, || {
            self.workspace.document(id.clone())?.pristine()
        })
    }
    /// Takes the content as it is now for content that nobody has written.
    fn pristine(mut self) -> Result<Self, Error> {
        self.pristine = Some(self.observed()?.observed_state);
        Ok(self)
    }
    /// Whether leaving the project loses work.
    pub(crate) fn has_unsaved_changes(&self) -> Result<bool, Error> {
        let observed = self.observed()?;
        Ok(match observed.dirty {
            DirtyState::Clean => false,
            DirtyState::Dirty => true,
            DirtyState::Unsaved => self.pristine.as_ref() != Some(&observed.observed_state),
        })
    }
    pub fn close_intent(&self) -> Result<CloseDocument, Error> {
        self.check_take()?;
        let observation = self.observed()?;
        Ok(CloseDocument {
            workspace: self.workspace.clone(),
            id: self.id.clone(),
            expected: observation.observed_revision,
            history: observation.observed_state,
            disposition: if observation.dirty == DirtyState::Clean {
                CloseDisposition::Clean
            } else {
                CloseDisposition::Discard
            },
        })
    }
    pub fn snapshot(&self) -> ProjectSnapshot {
        self.snapshot.clone()
    }
    pub fn observed(&self) -> Result<SaveObservation, Error> {
        Ok(self.workspace.files.borrow().observe(&self.id)?)
    }
    pub fn save(
        &self,
        expected: ExpectedRevision,
        intent: SaveIntent,
    ) -> Result<
        SavePublication<perty_files::native_project::NativeFileError>,
        Box<perty_files::native_project::NativeServiceError>,
    > {
        self.workspace
            .files
            .borrow_mut()
            .save(&self.id, expected, intent)
            .map_err(Box::new)
    }
    pub fn active_path(&self) -> Result<Option<std::path::PathBuf>, Error> {
        Ok(self
            .workspace
            .files
            .borrow()
            .active_path(&self.id)?
            .map(|p| p.as_path().into()))
    }
    pub fn preview_connection(
        &self,
        expected: ExpectedRevision,
        connection: GraphConnection,
    ) -> Result<ConnectionPreview, Error> {
        Ok(self
            .workspace
            .files
            .borrow()
            .application(&self.id)?
            .preview_connection(expected, connection)
            .map_err(|error| format!("Connection preview: {error:?}"))?)
    }
    pub fn report_status(&self, message: String) {
        if let Some(status) = &self.status {
            if let Err(error) = status.set(message.clone()) {
                eprintln!("Studio document: {message}. Status update failed: {error}");
            }
        } else {
            eprintln!("Studio document: {message}");
        }
    }
    /// Commits an edit. Returns a warning when the edit was applied but its
    /// undo history could not be reclaimed.
    pub(crate) fn edit(&mut self, edit: AtomicEdit) -> Result<Option<String>, Error> {
        let target = snapshot_budget()?;
        let before = self.snapshot.revision();
        let result =
            self.workspace
                .files
                .borrow_mut()
                .edit_complete(&self.id, before.expected(), edit)?;
        self.update(result)?;
        // Only successful changes retire history. Leave headroom for the next
        // transaction's before and after snapshots and affected references.
        if self.snapshot.revision() != before
            && let Err(error) = reclaim(self, target)
        {
            return Ok(Some(format!(
                "Edit applied. Could not reclaim undo history: {error}"
            )));
        }
        Ok(None)
    }
    /// Adopts the current revision. Returns whether the views could follow it.
    fn refresh(&mut self) -> Result<bool, Error> {
        let before = self.snapshot.revision();
        self.snapshot = self.workspace.files.borrow().snapshot(&self.id)?;
        let mut followed = true;
        if before != self.snapshot.revision()
            && let Some(refresh) = &self.projection
            && let Err(error) = refresh(&self.snapshot)
        {
            followed = false;
            // The edit is already committed. Keep its outcome independent of UI feedback.
            self.report_status(format!("Could not refresh project selections. {error}"));
        }
        Ok(followed)
    }
    fn update(&mut self, result: OperationResult) -> Result<(), Error> {
        let followed = self.refresh()?;
        #[cfg(test)]
        let result = self.last_operation.insert(result);
        if !result.diagnostics().is_empty() {
            return Err(format!("Project edit: {:?}", result.diagnostics()).into());
        }
        if followed && result.effect() == OperationEffect::Complete {
            self.report_saved_state();
        }
        Ok(())
    }
    fn report_saved_state(&self) {
        if self.status.is_some() {
            let message = match self.has_unsaved_changes() {
                Ok(true) => "Unsaved changes".to_owned(),
                Ok(false) if self.pristine.is_some() => "No unsaved changes".to_owned(),
                Ok(false) => "At saved revision".to_owned(),
                Err(error) => format!("Edit applied. Could not read save status: {error}"),
            };
            self.report_status(message);
        }
    }
}
pub(crate) fn open_core(
    candidate: perty_project::document::ProjectCandidate,
    assets: CanonicalAssets,
) -> Result<Document, Error> {
    Workspace::new()?.detached(LoadedProject::new(candidate, assets)?)
}
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod recovery_tests;

#[cfg(test)]
mod tests;

//! Retained local allocation capability; never serialized or owned by a compiler.

use crate::{
    identity::LogicalNodeIdentity,
    script_parameters::ScriptParameterStateError,
    scripts::{ScriptDefinition, ScriptParameterHistory, ScriptSourceText},
    values::ParameterKey,
};
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug)]
#[must_use]
pub struct ScriptAuthoringAuthority {
    node: LogicalNodeIdentity,
    history: ScriptParameterHistory,
    generation: Arc<()>,
}
impl ScriptAuthoringAuthority {
    /// Open from the saved full history under a fresh Application instance.
    /// The caller validates this node/state ownership in the Project census.
    pub fn open(node: LogicalNodeIdentity, definition: &ScriptDefinition) -> Self {
        Self {
            node,
            history: definition.parameters().clone(),
            generation: Arc::new(()),
        }
    }
    fn check(&self, node: LogicalNodeIdentity) -> Result<(), ScriptAuthoringError> {
        if node != self.node {
            return Err(ScriptAuthoringError::WrongOwner);
        }
        Ok(())
    }
    /// Prepare one explicit source commit, independent of compiler cadence/results.
    /// The caller must resolve `current` as this node's content in the validated
    /// snapshot and check the document instance/revision before publication.
    pub fn stage_source(
        &self,
        node: LogicalNodeIdentity,
        current: &ScriptDefinition,
        source: ScriptSourceText,
        reserve_names: impl IntoIterator<Item = ParameterKey>,
    ) -> Result<PreparedScriptEdit, ScriptAuthoringError> {
        self.check(node)?;
        let current = current.restore_parameters(&self.history)?;
        let candidate = current.stage_source(source, reserve_names)?;
        Ok(PreparedScriptEdit {
            generation: Arc::clone(&self.generation),
            candidate,
        })
    }
    /// Undo/redo restores content while retaining every committed reservation.
    /// The caller must resolve the historical content's node ownership and place
    /// the candidate back on that same node before full document validation.
    pub fn stage_restore(
        &self,
        node: LogicalNodeIdentity,
        historical: &ScriptDefinition,
    ) -> Result<PreparedScriptEdit, ScriptAuthoringError> {
        self.check(node)?;
        Ok(PreparedScriptEdit {
            generation: Arc::clone(&self.generation),
            candidate: historical.restore_parameters(&self.history)?,
        })
    }
    pub fn history(&self) -> &ScriptParameterHistory {
        &self.history
    }
}

#[derive(Debug)]
#[must_use]
pub struct PreparedScriptEdit {
    generation: Arc<()>,
    candidate: ScriptDefinition,
}
impl PreparedScriptEdit {
    /// Plain candidate for full root validation; grants no publication authority.
    pub fn candidate(&self) -> &ScriptDefinition {
        &self.candidate
    }
    /// Commit only after full candidate validation. Application must coordinate
    /// document instance/revision and content publication with this allocation commit.
    pub fn commit(
        self,
        destination: &mut ScriptAuthoringAuthority,
    ) -> Result<(), ScriptAuthoringError> {
        if !Arc::ptr_eq(&self.generation, &destination.generation) {
            return Err(ScriptAuthoringError::Stale);
        }
        destination.history = self.candidate.parameters().clone();
        destination.generation = Arc::new(());
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum ScriptAuthoringError {
    #[error("Script allocation capability belongs to another logical node")]
    WrongOwner,
    #[error("Script source candidate was prepared against a stale allocation generation")]
    Stale,
    #[error("cannot stage Script content: {0}")]
    Data(#[from] ScriptParameterStateError),
}

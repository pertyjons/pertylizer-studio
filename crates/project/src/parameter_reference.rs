//! Parameter identity separated from the explicit owner supplied by its target.
#[path = "snapshot_storage/parameter_reference.rs"]
mod snapshot_backing;

mod project;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    scripts::{ScriptDefinition, ScriptParameterId},
    values::ParameterKey,
};

/// Native descriptor keys and owner-local retained Script IDs are disjoint.
/// A Script ID must always be interpreted with the explicitly identified Script.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[must_use]
pub enum ParameterSelector {
    Native(ParameterKey),
    Script(ScriptParameterId),
}
impl From<ParameterKey> for ParameterSelector {
    fn from(value: ParameterKey) -> Self {
        Self::Native(value)
    }
}
impl From<ScriptParameterId> for ParameterSelector {
    fn from(value: ScriptParameterId) -> Self {
        Self::Script(value)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ParameterReferenceError {
    #[error("a dynamic Script parameter requires its retained local ID")]
    NativeOnScript,
    #[error("a Script parameter ID requires an explicitly identified DSP Script")]
    ScriptOnNative,
    #[error("Script parameter ID {0:?} is absent from this owner's retained history")]
    Unreserved(ScriptParameterId),
}
impl ParameterSelector {
    /// The caller must first identify and role-check a concrete owner. None here
    /// means a known non-Script owner, never an unbound relative target.
    pub(crate) fn validate_concrete(
        &self,
        script: Option<&ScriptDefinition>,
    ) -> Result<(), ParameterReferenceError> {
        match (self, script) {
            (Self::Native(_), None) => Ok(()),
            (Self::Native(_), Some(_)) => Err(ParameterReferenceError::NativeOnScript),
            (Self::Script(_), None) => Err(ParameterReferenceError::ScriptOnNative),
            (Self::Script(id), Some(script)) => {
                if script
                    .parameters()
                    .entries()
                    .iter()
                    .any(|row| row.id == *id)
                {
                    Ok(())
                } else {
                    Err(ParameterReferenceError::Unreserved(*id))
                }
            }
        }
    }
}
#[cfg(test)]
mod tests;

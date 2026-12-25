//! Retained local parameter identity history, independent of active source order.

use crate::ir::ParameterId;
use std::{
    borrow::Borrow,
    collections::{BTreeMap, BTreeSet},
};
use thiserror::Error;

/// A case-sensitive YAMS parameter identifier; no interning or normalization.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct ScriptParameterName(String);
impl ScriptParameterName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for ScriptParameterName {
    type Error = ScriptHistoryError;
    fn try_from(name: String) -> Result<Self, Self::Error> {
        if !name
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(ScriptHistoryError::InvalidName);
        }
        Ok(Self(name))
    }
}
impl Borrow<str> for ScriptParameterName {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

/// Complete immutable issuance history, including keys absent from current source.
/// The explicit cursor is never inferred from active compiled parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct ScriptParameterHistory {
    pub(super) next: Option<ParameterId>,
    pub(super) names: BTreeMap<ScriptParameterName, ParameterId>,
}
impl ScriptParameterHistory {
    /// `None` promises all 65,536 IDs are retained; Some(0) promises no rows.
    pub fn new(
        next: Option<ParameterId>,
        entries: Vec<(ScriptParameterName, ParameterId)>,
    ) -> Result<Self, ScriptHistoryError> {
        let count = next.map_or(usize::from(u16::MAX) + 1, |id| usize::from(id.as_raw()));
        if entries.len() != count {
            return Err(ScriptHistoryError::Incomplete);
        }
        let mut names = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for (name, id) in entries {
            if usize::from(id.as_raw()) >= count {
                return Err(ScriptHistoryError::BeyondCursor { id });
            }
            if !ids.insert(id) {
                return Err(ScriptHistoryError::DuplicateId { id });
            }
            if names.insert(name, id).is_some() {
                return Err(ScriptHistoryError::DuplicateName);
            }
        }
        Ok(Self { next, names })
    }
    pub const fn next(&self) -> Option<ParameterId> {
        self.next
    }
    /// Canonical lexical order, independent of issuance and storage order.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = (&ScriptParameterName, ParameterId)> {
        self.names.iter().map(|(name, id)| (name, *id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ScriptHistoryError {
    #[error("a Script parameter name must be an ASCII identifier")]
    InvalidName,
    #[error("the retained Script parameter rows do not cover the explicit allocation cursor")]
    Incomplete,
    #[error("Script parameter history repeats one name")]
    DuplicateName,
    #[error("Script parameter history repeats {id}")]
    DuplicateId { id: ParameterId },
    #[error("Script parameter {id} is at or beyond the retained allocation cursor")]
    BeyondCursor { id: ParameterId },
}

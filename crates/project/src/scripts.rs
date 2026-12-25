//! Authored Control/Audio Script content and retained local parameter identities.
//! No parser, bytecode, host geometry or mutable VM state participates in validity.

#[path = "snapshot_storage/scripts.rs"]
mod snapshot_backing;

use crate::{
    identity::ScriptStateId,
    schema::required_option,
    script_bindings::ScriptBindingTable,
    script_parameters::{ScriptParameterState, ScriptParameterStateError, ScriptStoredValue},
    values::ParameterKey,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Local ADR-0008 reservation number, never a global entity or runtime slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[must_use]
pub struct ScriptParameterId(u16);
impl ScriptParameterId {
    pub const fn new(value: u16) -> Self {
        Self(value)
    }
    pub const fn as_u16(self) -> u16 {
        self.0
    }
}
impl TryFrom<String> for ScriptParameterId {
    type Error = ScriptDataError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.is_empty()
            || value.len() > 5
            || !value.bytes().all(|b| b.is_ascii_digit())
            || (value.len() > 1 && value.starts_with('0'))
        {
            return Err(ScriptDataError::ParameterEncoding);
        }
        value
            .parse::<u16>()
            .map(Self)
            .map_err(|_| ScriptDataError::ParameterEncoding)
    }
}
impl From<ScriptParameterId> for String {
    fn from(id: ScriptParameterId) -> Self {
        id.0.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptParameterReservation {
    pub name: ParameterKey,
    pub id: ScriptParameterId,
}

/// Complete history: rows absent from current source remain reserved forever.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "HistoryInput")]
#[must_use]
pub struct ScriptParameterHistory {
    next: Option<ScriptParameterId>,
    entries: Vec<ScriptParameterReservation>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryInput {
    #[serde(deserialize_with = "required_option")]
    next: Option<ScriptParameterId>,
    entries: Vec<ScriptParameterReservation>,
}
impl TryFrom<HistoryInput> for ScriptParameterHistory {
    type Error = ScriptDataError;
    fn try_from(input: HistoryInput) -> Result<Self, Self::Error> {
        Self::new(input.next, input.entries)
    }
}
impl ScriptParameterHistory {
    pub fn new(
        next: Option<ScriptParameterId>,
        mut entries: Vec<ScriptParameterReservation>,
    ) -> Result<Self, ScriptDataError> {
        let issued = next.map_or(usize::from(u16::MAX) + 1, |id| usize::from(id.0));
        if entries.len() != issued {
            return Err(ScriptDataError::IncompleteHistory);
        }
        let mut names = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for entry in &entries {
            if usize::from(entry.id.0) >= issued {
                return Err(ScriptDataError::BeyondCursor);
            }
            if !names.insert(entry.name.clone()) {
                return Err(ScriptDataError::DuplicateName);
            }
            if !ids.insert(entry.id) {
                return Err(ScriptDataError::DuplicateId);
            }
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { next, entries })
    }
    pub fn empty() -> Self {
        Self {
            next: Some(ScriptParameterId::new(0)),
            entries: Vec::new(),
        }
    }
    pub const fn next(&self) -> Option<ScriptParameterId> {
        self.next
    }
    pub fn entries(&self) -> &[ScriptParameterReservation] {
        &self.entries
    }
    pub fn get(&self, name: &ParameterKey) -> Option<ScriptParameterId> {
        self.entries
            .binary_search_by(|entry| entry.name.cmp(name))
            .ok()
            .and_then(|index| self.entries.get(index))
            .map(|entry| entry.id)
    }
    /// Pure staging; callers publish only as part of an explicit authoring commit.
    pub fn reserve(
        &self,
        names: impl IntoIterator<Item = ParameterKey>,
    ) -> Result<Self, ScriptDataError> {
        let mut rows: BTreeMap<_, _> = self
            .entries
            .iter()
            .map(|entry| (entry.name.clone(), entry.id))
            .collect();
        let mut next = self.next;
        for name in names {
            if let std::collections::btree_map::Entry::Vacant(entry) = rows.entry(name) {
                let id = next.ok_or(ScriptDataError::Exhausted)?;
                entry.insert(id);
                next = id.0.checked_add(1).map(ScriptParameterId::new);
            }
        }
        Ok(Self {
            next,
            entries: rows
                .into_iter()
                .map(|(name, id)| ScriptParameterReservation { name, id })
                .collect(),
        })
    }
    /// Undo retains the longer exact allocation prefix; conflicts never remap.
    pub fn retain_floor(&self, floor: &Self) -> Result<Self, ScriptDataError> {
        let (short, long) = if self.entries.len() <= floor.entries.len() {
            (self, floor)
        } else {
            (floor, self)
        };
        if short
            .entries
            .iter()
            .any(|entry| long.get(&entry.name) != Some(entry.id))
        {
            return Err(ScriptDataError::HistoryConflict);
        }
        Ok(long.clone())
    }
}

/// UTF-8 authoring text, including text that cannot currently compile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ScriptSourceText(String);
impl ScriptSourceText {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl From<String> for ScriptSourceText {
    fn from(value: String) -> Self {
        Self(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptDomain {
    Control,
    AudioMono,
    AudioStereo,
}

/// Binding-aware definition; unversioned and values-only prototypes are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
#[must_use]
struct ScriptDefinitionVersion;
#[derive(Debug, Clone, Copy, Error)]
#[error("unsupported Script definition version; expected 2")]
struct ScriptDefinitionVersionError;
impl TryFrom<u32> for ScriptDefinitionVersion {
    type Error = ScriptDefinitionVersionError;
    fn try_from(version: u32) -> Result<Self, Self::Error> {
        if version == 2 {
            Ok(Self)
        } else {
            Err(ScriptDefinitionVersionError)
        }
    }
}
impl From<ScriptDefinitionVersion> for u32 {
    fn from(_: ScriptDefinitionVersion) -> Self {
        2
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[must_use]
pub struct ScriptDefinition {
    version: ScriptDefinitionVersion,
    domain: ScriptDomain,
    source: ScriptSourceText,
    state: ScriptStateId,
    parameter_state: ScriptParameterState,
    bindings: ScriptBindingTable,
}
impl ScriptDefinition {
    pub fn new(
        domain: ScriptDomain,
        source: ScriptSourceText,
        state: ScriptStateId,
        parameter_state: ScriptParameterState,
        bindings: ScriptBindingTable,
    ) -> Self {
        Self {
            version: ScriptDefinitionVersion,
            domain,
            source,
            state,
            parameter_state,
            bindings,
        }
    }
    pub const fn domain(&self) -> ScriptDomain {
        self.domain
    }
    pub fn source(&self) -> &ScriptSourceText {
        &self.source
    }
    pub const fn state(&self) -> ScriptStateId {
        self.state
    }
    pub fn parameters(&self) -> &ScriptParameterHistory {
        self.parameter_state.history()
    }
    pub fn parameter_state(&self) -> &ScriptParameterState {
        &self.parameter_state
    }
    pub fn bindings(&self) -> &ScriptBindingTable {
        &self.bindings
    }
    /// Stage authored bindings; graph/ownership checks run on the full candidate.
    #[must_use = "place the updated Script definition in a candidate"]
    pub fn with_bindings(&self, bindings: ScriptBindingTable) -> Self {
        Self {
            bindings,
            ..self.clone()
        }
    }
    /// Pure authored-value replacement; source compilation is a separate admission.
    pub fn with_values(
        &self,
        values: Vec<ScriptStoredValue>,
    ) -> Result<Self, ScriptParameterStateError> {
        Ok(Self {
            parameter_state: self.parameter_state.with_values(values)?,
            ..self.clone()
        })
    }
    /// Classify every Script field for independent duplication, preserving local
    /// history and local knob IDs while remapping all global target identities.
    pub(crate) fn with_copied_state<E>(
        &self,
        copied_state: ScriptStateId,
        remap: impl FnMut(crate::identity::NodeId) -> Result<crate::identity::NodeId, E>,
    ) -> Result<Self, E> {
        let Self {
            version,
            domain,
            source,
            state: _,
            parameter_state,
            bindings,
        } = self;
        Ok(Self {
            version: *version,
            domain: *domain,
            source: source.clone(),
            state: copied_state,
            parameter_state: parameter_state.clone(),
            bindings: bindings.remap_targets(remap)?,
        })
    }
    /// Staged source-commit content; reservation names are explicit authoring input.
    pub fn stage_source(
        &self,
        source: ScriptSourceText,
        reserve_names: impl IntoIterator<Item = ParameterKey>,
    ) -> Result<Self, ScriptParameterStateError> {
        Ok(Self {
            source,
            parameter_state: self.parameter_state.reserve(reserve_names)?,
            ..self.clone()
        })
    }
    pub(crate) fn restore_parameters(
        &self,
        floor: &ScriptParameterHistory,
    ) -> Result<Self, ScriptParameterStateError> {
        Ok(Self {
            parameter_state: self.parameter_state.retain_floor(floor)?,
            ..self.clone()
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ScriptDataError {
    #[error("a local Script parameter ID must be a canonical decimal u16 string")]
    ParameterEncoding,
    #[error("Script history does not cover its explicit allocation cursor")]
    IncompleteHistory,
    #[error("Script history repeats a parameter name")]
    DuplicateName,
    #[error("Script history aliases two parameter names")]
    DuplicateId,
    #[error("a Script history ID is at or beyond its cursor")]
    BeyondCursor,
    #[error("Script parameter identity space is exhausted")]
    Exhausted,
    #[error("Script allocation histories disagree on an already issued identity")]
    HistoryConflict,
}

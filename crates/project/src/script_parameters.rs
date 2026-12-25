//! Checked retained Script history and authored values for Script definitions.
//! Source compilation and active-range admission are deliberately separate.

#[path = "snapshot_storage/script_parameters.rs"]
mod snapshot_backing;

use crate::{
    scripts::{ScriptDataError, ScriptParameterHistory, ScriptParameterId},
    values::{ParameterKey, ValueError, scalar},
};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::collections::BTreeSet;
use thiserror::Error;

/// A unitless authored Script knob value. Source ranges are compilation input.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct ScriptKnobValue(f32);
impl ScriptKnobValue {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl TryFrom<f32> for ScriptKnobValue {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() {
            return Err(ValueError::Scalar);
        }
        Ok(Self(value))
    }
}
impl PartialEq for ScriptKnobValue {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}
impl Eq for ScriptKnobValue {}
impl<'de> Deserialize<'de> for ScriptKnobValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(scalar(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptStoredValue {
    pub id: ScriptParameterId,
    pub value: ScriptKnobValue,
}

/// Checked history and sparse values. Retired declarations may retain values.
/// Absence selects a source default at preparation, never an implicit stored zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ParameterStateInput")]
#[must_use]
pub struct ScriptParameterState {
    history: ScriptParameterHistory,
    values: Vec<ScriptStoredValue>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterStateInput {
    history: ScriptParameterHistory,
    values: Vec<ScriptStoredValue>,
}
impl TryFrom<ParameterStateInput> for ScriptParameterState {
    type Error = ScriptParameterStateError;
    fn try_from(input: ParameterStateInput) -> Result<Self, Self::Error> {
        Self::new(input.history, input.values)
    }
}
impl ScriptParameterState {
    pub fn new(
        history: ScriptParameterHistory,
        mut values: Vec<ScriptStoredValue>,
    ) -> Result<Self, ScriptParameterStateError> {
        let reserved: BTreeSet<_> = history.entries().iter().map(|row| row.id).collect();
        values.sort_by_key(|row| row.id);
        let mut previous = None;
        for row in &values {
            if previous == Some(row.id) {
                return Err(ScriptParameterStateError::DuplicateValue { id: row.id });
            }
            if !reserved.contains(&row.id) {
                return Err(ScriptParameterStateError::UnreservedValue { id: row.id });
            }
            previous = Some(row.id);
        }
        Ok(Self { history, values })
    }
    pub fn empty() -> Self {
        Self {
            history: ScriptParameterHistory::empty(),
            values: Vec::new(),
        }
    }
    pub fn history(&self) -> &ScriptParameterHistory {
        &self.history
    }
    pub fn values(&self) -> &[ScriptStoredValue] {
        &self.values
    }
    pub fn value(&self, id: ScriptParameterId) -> Option<ScriptKnobValue> {
        self.values
            .binary_search_by_key(&id, |row| row.id)
            .ok()
            .and_then(|index| self.values.get(index))
            .map(|row| row.value)
    }
    /// Replace all authored values; omitted IDs return to source defaults.
    pub fn with_values(
        &self,
        values: Vec<ScriptStoredValue>,
    ) -> Result<Self, ScriptParameterStateError> {
        Self::new(self.history.clone(), values)
    }
    /// Reserve names without parsing source, changing values or reusing IDs.
    pub fn reserve(
        &self,
        names: impl IntoIterator<Item = ParameterKey>,
    ) -> Result<Self, ScriptParameterStateError> {
        Ok(Self {
            history: self.history.reserve(names)?,
            values: self.values.clone(),
        })
    }
    /// Restore allocation continuity while retaining only this content's values.
    /// A later floor carries no authority to overwrite historical authored values.
    pub fn retain_floor(
        &self,
        floor: &ScriptParameterHistory,
    ) -> Result<Self, ScriptParameterStateError> {
        Ok(Self {
            history: self.history.retain_floor(floor)?,
            values: self.values.clone(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ScriptParameterStateError {
    #[error("Script parameter history is invalid: {0}")]
    History(#[from] ScriptDataError),
    #[error("Script authored values repeat local parameter {id:?}")]
    DuplicateValue { id: ScriptParameterId },
    #[error("Script authored value names unreserved local parameter {id:?}")]
    UnreservedValue { id: ScriptParameterId },
}

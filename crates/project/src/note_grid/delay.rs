//! Full saved requests and separately bounded native materialization values.
use serde::{Deserialize, Serialize};

use super::{DelayRepeats, DelayTicks};

/// Version 2 retains requests instead of restricting the persisted integers to
/// the derived active domains. The previous unversioned component rejects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
#[must_use]
pub struct NoteDelayVersion;
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("unsupported Note Delay version; expected 2")]
pub struct NoteDelayVersionError;
impl TryFrom<u32> for NoteDelayVersion {
    type Error = NoteDelayVersionError;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if value == 2 {
            Ok(Self)
        } else {
            Err(NoteDelayVersionError)
        }
    }
}
impl From<NoteDelayVersion> for u32 {
    fn from(_: NoteDelayVersion) -> Self {
        2
    }
}

/// Full authored V1 Duration request, independent of an active echo spacing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct DelayTickRequest(u32);
impl DelayTickRequest {
    pub const fn new(requested: u32) -> Self {
        Self(requested)
    }
    pub const fn requested(self) -> u32 {
        self.0
    }
    /// Zero or a spacing above 7680 produces dry material only. In particular,
    /// an oversized request never becomes a new echo at a clamped spacing.
    pub fn effective_spacing(self) -> Option<DelayTicks> {
        if (1..=7680).contains(&self.0) {
            Some(DelayTicks(u64::from(self.0)))
        } else {
            None
        }
    }
}

/// Full authored repeat request. Its derived echo count saturates at 16;
/// deriving that count never rewrites the independently stored request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct DelayRepeatRequest(u8);
impl DelayRepeatRequest {
    pub const fn new(requested: u8) -> Self {
        Self(requested)
    }
    pub const fn requested(self) -> u8 {
        self.0
    }
    pub fn effective(self) -> DelayRepeats {
        DelayRepeats(u32::from(self.0.min(16)))
    }
}

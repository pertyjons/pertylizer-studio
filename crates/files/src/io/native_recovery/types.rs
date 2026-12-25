use perty_project::format::{PublicationError, PublicationId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

macro_rules! identity {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        #[must_use]
        pub(crate) struct $name(PublicationId);
    };
}
identity!(CacheGeneration);
identity!(RecoveryLineId);
identity!(ArchiveLocation);

impl CacheGeneration {
    pub(super) fn generate() -> Result<Self, PublicationError> {
        PublicationId::generate().map(Self)
    }
}
impl ArchiveLocation {
    pub(super) fn generate() -> Result<Self, PublicationError> {
        PublicationId::generate().map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub(crate) struct HeadOrder(u64);
impl HeadOrder {
    pub(super) const INITIAL: Self = Self(0);
    pub(super) fn next(self) -> Result<Self, super::RecoveryError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(super::RecoveryError::OrderExhausted)
    }
}

/// An exact archive-byte digest, distinct from semantic project identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub(crate) struct ArchiveDigest(PublicationId);
impl From<[u8; 32]> for ArchiveDigest {
    fn from(value: [u8; 32]) -> Self {
        Self(PublicationId::from(value))
    }
}

/// Association metadata never grants destination authority by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Association {
    Untitled {},
    Saved {
        original: PathBuf,
        base: PublicationId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum HeadState {
    Live {
        capture: PublicationId,
        location: ArchiveLocation,
        digest: ArchiveDigest,
        association: Association,
    },
    Retired {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Head {
    pub format: String,
    pub version: u32,
    pub cache: CacheGeneration,
    pub line: RecoveryLineId,
    pub order: HeadOrder,
    pub body: HeadState,
}
impl Head {
    pub(super) fn validate(
        &self,
        cache: CacheGeneration,
        line: RecoveryLineId,
    ) -> Result<(), super::RecoveryError> {
        if self.format != "pertylizer-recovery-head" || self.version != 1 {
            return Err(super::RecoveryError::UnsupportedHead);
        }
        if self.cache != cache || self.line != line {
            return Err(super::RecoveryError::StaleCapability);
        }
        if matches!(self.body, HeadState::Live { .. }) && self.order == HeadOrder::INITIAL {
            return Err(super::RecoveryError::InvalidHeadOrder);
        }
        if let HeadState::Live {
            association: Association::Saved { original, .. },
            ..
        } = &self.body
            && (!original.is_absolute() || original.file_name().is_none())
        {
            return Err(super::RecoveryError::InvalidAssociation);
        }
        Ok(())
    }
}

/// The complete observed head is compared under the cache lock before mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub(crate) struct ObservedHead(pub(super) Head);

impl RecoveryLineId {
    pub(super) fn filename(self) -> String {
        self.0.to_string()
    }
    pub(super) fn parse(value: &str) -> Result<Self, PublicationError> {
        PublicationId::try_from(value).map(Self)
    }
}
impl ArchiveLocation {
    pub(super) fn filename(self) -> String {
        self.0.to_string()
    }
    pub(super) fn parse(value: &str) -> Result<Self, PublicationError> {
        PublicationId::try_from(value).map(Self)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CacheMetadata {
    pub format: String,
    pub version: u32,
    pub generation: CacheGeneration,
}
impl CacheMetadata {
    pub(super) fn new(generation: CacheGeneration) -> Self {
        Self {
            format: "pertylizer-recovery-cache".into(),
            version: 1,
            generation,
        }
    }
    pub(super) fn validate(self) -> Result<CacheGeneration, super::RecoveryError> {
        if self.format != "pertylizer-recovery-cache" || self.version != 1 {
            return Err(super::RecoveryError::UnsupportedHead);
        }
        Ok(self.generation)
    }
}

/// Issued only for a head replacement whose directory synchronization failed.
#[derive(Debug)]
#[must_use]
pub struct UncertainHead {
    pub(super) previous: Option<ObservedHead>,
    pub(super) attempted: ObservedHead,
}

#[derive(Debug)]
pub(crate) enum Eligibility {
    Untitled,
    MatchingManual {
        original: PathBuf,
        publication: PublicationId,
    },
    Detached(Detachment),
}
#[derive(Debug, thiserror::Error)]
pub enum Detachment {
    #[error("the associated path is reserved for native recovery storage")]
    ReservedPath,
    #[error("the associated original has multiple or unlinked filesystem names")]
    AliasedOriginal,
    #[error("the associated file has a different publication identity")]
    DifferentPublication,
    #[error("the associated file is not a native project")]
    NotNative,
    #[error("cannot validate the associated original: {0}")]
    Unreadable(#[source] super::RecoveryError),
}

impl ObservedHead {
    pub(crate) fn is_live(&self) -> bool {
        matches!(self.0.body, HeadState::Live { .. })
    }
}
impl std::fmt::Display for RecoveryLineId {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(output)
    }
}

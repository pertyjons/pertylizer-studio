//! Operation, history and byte limits with operation identity.
use super::*;

macro_rules! count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[must_use]
        pub struct $name(usize);
        impl $name {
            pub const fn new(value: usize) -> Self {
                Self(value)
            }
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}
count!(AssetCollectionEntryCount);
count!(OperationCount);
count!(HistoryUnitCount);
count!(DocumentByteCount);
count!(OperationPosition);
count!(FactoryNodePosition);

macro_rules! byte_count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[must_use]
        pub struct $name(u64);
        impl $name {
            pub const fn new(value: u64) -> Self {
                Self(value)
            }
            pub const fn as_u64(self) -> u64 {
                self.0
            }
        }
    };
}
byte_count!(RetainedAssetByteCount);
byte_count!(PreparationByteCount);
byte_count!(HistoryByteCount);

/// Logical payload limits, not allocator/RSS or OS-OOM guarantees. Retained
/// assets include all still-admitted payloads, including history-only assets.
/// Explicit orphan collection credits payloads only after exclusive release. Preparation counts encoded before/candidate documents and
/// incoming asset payload bytes; forks additionally count their source capture and
/// intermediate copy document. History retains at most `history_units` transactions,
/// with a separate conservative retained-backing grant and current-capture grant.
#[derive(Debug, Clone, Copy)]
pub struct ApplicationLimits {
    pub operations: OperationCount,
    pub document_bytes: DocumentByteCount,
    pub history_units: HistoryUnitCount,
    /// Conservative retained charge for history backing, excluding current capture.
    pub history_bytes: HistoryByteCount,
    /// Separate charge for the current capture, including floor-reconciled undo.
    pub restoration_bytes: HistoryByteCount,
    pub retained_asset_bytes: RetainedAssetByteCount,
    pub preparation_bytes: PreparationByteCount,
    pub copy_entities: super::super::copy::CopyEntityCount,
    pub copy_choices: super::super::copy::CopyChoiceCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct OperationOrdinal(pub(super) u64);
impl OperationOrdinal {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Minted only by the facade on admission; never a caller-supplied retry key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct OperationId {
    pub(super) instance: OpenInstanceId,
    pub(super) ordinal: OperationOrdinal,
}
impl OperationId {
    pub const fn instance(self) -> OpenInstanceId {
        self.instance
    }
    pub const fn ordinal(self) -> OperationOrdinal {
        self.ordinal
    }
}

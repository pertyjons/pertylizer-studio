//! Typed document-local identities and retained allocation history (PID contract).
//!
//! This module contains plain snapshot data and boundary decoding. Minting and
//! retained history belong to the separate Application authoring capability.

#[path = "snapshot_storage/identity.rs"]
mod snapshot_backing;

use std::{fmt, num::NonZeroU64, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

/// A malformed external identity, never silently normalized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IdentityEncodingError {
    #[error("an entity ordinal must be a positive canonical decimal u64 string")]
    Ordinal,
    #[error("an allocation high-water mark must be a canonical decimal u64 string")]
    HighWater,
    #[error("a project namespace must contain exactly 32 lowercase hexadecimal digits")]
    Namespace,
}

fn decimal(value: &str, zero_allowed: bool) -> Option<u64> {
    if value.is_empty()
        || value.len() > 20
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return None;
    }
    let parsed = value.parse::<u64>().ok()?;
    (zero_allowed || parsed != 0).then_some(parsed)
}

/// Positive local entity number; the root namespace supplies its document scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct EntityOrdinal(NonZeroU64);

impl EntityOrdinal {
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}

impl TryFrom<u64> for EntityOrdinal {
    type Error = IdentityEncodingError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(IdentityEncodingError::Ordinal)
    }
}

impl FromStr for EntityOrdinal {
    type Err = IdentityEncodingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(decimal(value, false).ok_or(IdentityEncodingError::Ordinal)?)
    }
}

impl fmt::Display for EntityOrdinal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Serialize for EntityOrdinal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for EntityOrdinal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// Persistent kinds, never interchangeable with each other or runtime slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    ScriptState,
    Patch,
    Instrument,
    Node,
    Edge,
    Track,
    Placement,
    Pattern,
    Clip,
    AutomationLane,
    Channel,
    Bus,
    Sample,
    SampleMap,
    SampleZone,
    Graph,
    Mapping,
    KeyboardMapping,
    EditorLayout,
    Group,
    Tuning,
    Section,
    Note,
    NodeBindingSlot,
}

impl EntityKind {
    /// The kind in words, for messages.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ScriptState => "Script state",
            Self::Patch => "Patch",
            Self::Instrument => "Instrument",
            Self::Node => "Node",
            Self::Edge => "Cable",
            Self::Track => "Track",
            Self::Placement => "Placement",
            Self::Pattern => "Pattern",
            Self::Clip => "Clip",
            Self::AutomationLane => "Automation lane",
            Self::Channel => "Channel",
            Self::Bus => "Bus",
            Self::Sample => "Sample",
            Self::SampleMap => "Sample map",
            Self::SampleZone => "Sample zone",
            Self::Graph => "Graph",
            Self::Mapping => "Mapping",
            Self::KeyboardMapping => "Keyboard mapping",
            Self::EditorLayout => "Editor layout",
            Self::Group => "Group",
            Self::Tuning => "Tuning",
            Self::Section => "Section",
            Self::Note => "Note",
            Self::NodeBindingSlot => "Node binding slot",
        }
    }
}

mod sealed {
    pub trait Sealed {}
}

/// Closed set of persistent entity types supported by the common allocator.
///
/// ```compile_fail
/// use perty_project::identity::{NodeId, TrackId};
/// let track = TrackId::try_from(1).unwrap();
/// let node: NodeId = track;
/// ```
pub trait PersistentId:
    sealed::Sealed + Copy + TryFrom<u64, Error = IdentityEncodingError>
{
    const KIND: EntityKind;
    fn ordinal(self) -> EntityOrdinal;
}

macro_rules! identity {
    ($($name:ident => $kind:ident),+ $(,)?) => {$ (
        #[doc = concat!("Stable document-local identity of a ", stringify!($kind), ".")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        #[must_use]
        pub struct $name(EntityOrdinal);
        crate::snapshot_storage::scalar!($name);

        impl $name {
            pub const fn as_u64(self) -> u64 {
                self.0.as_u64()
            }
        }

        impl TryFrom<u64> for $name {
            type Error = IdentityEncodingError;
            fn try_from(value: u64) -> Result<Self, Self::Error> {
                EntityOrdinal::try_from(value).map(Self)
            }
        }

        impl FromStr for $name {
            type Err = IdentityEncodingError;
            fn from_str(value: &str) -> Result<Self, Self::Err> {
                value.parse().map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl sealed::Sealed for $name {}

        impl PersistentId for $name {
            const KIND: EntityKind = EntityKind::$kind;
            fn ordinal(self) -> EntityOrdinal {
                self.0
            }
        }
    )+};
}

identity! {
    ScriptStateId => ScriptState,
    PatchId => Patch,
    InstrumentId => Instrument,
    NodeId => Node,
    EdgeId => Edge,
    TrackId => Track,
    PlacementId => Placement,
    PatternId => Pattern,
    ClipId => Clip,
    AutomationLaneId => AutomationLane,
    ChannelId => Channel,
    BusId => Bus,
    SampleId => Sample,
    SampleMapId => SampleMap,
    SampleZoneId => SampleZone,
    GraphId => Graph,
    MappingId => Mapping,
    KeyboardMappingId => KeyboardMapping,
    EditorLayoutId => EditorLayout,
    GroupId => Group,
    TuningId => Tuning,
    SectionId => Section,
    NoteId => Note,
    NodeBindingSlotId => NodeBindingSlot,
}

/// Namespace identity of a document, separate from an application open instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct ProjectNamespace([u8; 16]);

impl ProjectNamespace {
    /// Explicit namespace bytes for decoding and deterministic fixtures.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Display for ProjectNamespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for ProjectNamespace {
    type Err = IdentityEncodingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bytes = value.as_bytes();
        if bytes.len() != 32 {
            return Err(IdentityEncodingError::Namespace);
        }
        let nibble = |byte| match byte {
            b'0'..=b'9' => Ok(byte - b'0'),
            b'a'..=b'f' => Ok(byte - b'a' + 10),
            _ => Err(IdentityEncodingError::Namespace),
        };
        let mut result = [0; 16];
        for (pair, destination) in bytes.as_chunks::<2>().0.iter().zip(&mut result) {
            *destination = nibble(pair[0])? * 16 + nibble(pair[1])?;
        }
        Ok(Self(result))
    }
}

impl Serialize for ProjectNamespace {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ProjectNamespace {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// Largest committed ordinal, including deleted entities and trimmed history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct AllocationHighWater(u64);

impl AllocationHighWater {
    pub const EMPTY: Self = Self(0);

    pub(crate) const fn from_committed_ordinal(ordinal: EntityOrdinal) -> Self {
        Self(ordinal.as_u64())
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl FromStr for AllocationHighWater {
    type Err = IdentityEncodingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        decimal(value, true)
            .map(Self)
            .ok_or(IdentityEncodingError::HighWater)
    }
}

impl fmt::Display for AllocationHighWater {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Serialize for AllocationHighWater {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for AllocationHighWater {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AllocationError {
    #[error("the document's committed identity space is exhausted")]
    Exhausted,
    #[error("allocation candidate was staged from a different or older allocation state")]
    StaleBatch,
    #[error("cannot restore allocation history from a different project namespace")]
    NamespaceMismatch,
    #[error("entity ordinal exceeds the document's retained allocation high-water mark")]
    BeyondHighWater,
    #[error("an allocation failure aborted this candidate batch")]
    AbortedBatch,
}

/// Plain persisted allocation state; a document validates entity uniqueness separately.
/// A snapshot grants no allocation authority.
///
/// ```compile_fail
/// use perty_project::identity::{AllocationState, ProjectNamespace};
/// let snapshot = AllocationState::new(ProjectNamespace::from_bytes([0; 16]));
/// let batch = snapshot.begin();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[must_use]
pub struct AllocationState {
    namespace: ProjectNamespace,
    high_water: AllocationHighWater,
}

impl AllocationState {
    pub const fn new(namespace: ProjectNamespace) -> Self {
        Self {
            namespace,
            high_water: AllocationHighWater::EMPTY,
        }
    }

    pub const fn namespace(&self) -> ProjectNamespace {
        self.namespace
    }

    pub const fn high_water(&self) -> AllocationHighWater {
        self.high_water
    }

    pub fn validate_id<I: PersistentId>(&self, id: I) -> Result<(), AllocationError> {
        if id.ordinal().as_u64() > self.high_water.as_u64() {
            return Err(AllocationError::BeyondHighWater);
        }
        Ok(())
    }

    pub(crate) fn with_high_water(&self, high_water: AllocationHighWater) -> Self {
        Self {
            namespace: self.namespace,
            high_water,
        }
    }
}

/// Full logical node identity for the future Sound Core bridge; never a compact slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct LogicalNodeIdentity {
    namespace: ProjectNamespace,
    node: NodeId,
}

impl LogicalNodeIdentity {
    pub const fn new(namespace: ProjectNamespace, node: NodeId) -> Self {
        Self { namespace, node }
    }

    pub const fn namespace(self) -> ProjectNamespace {
        self.namespace
    }

    pub const fn node(self) -> NodeId {
        self.node
    }
}

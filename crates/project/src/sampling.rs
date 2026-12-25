//! Authored sample metadata and ordered zone maps; no prepared audio objects.

mod portability;
pub(crate) use portability::{redact_source_provenance, source_redaction_count};
#[path = "snapshot_storage/sampling.rs"]
mod snapshot_backing;
pub use portability::{
    PortableProjectError, PreparedPortableProject, ProvenanceRedaction, SourceProvenancePolicy,
    prepare_portable_project,
};

use std::collections::{BTreeMap, BTreeSet};

use perty_core::{Cents, Gain, MidiNote, NormalizedValue};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::{
    assets::{AssetEncoding, AssetError, AssetId, CanonicalAssets, SourceFrameCount},
    identity::{AllocationState, EntityOrdinal, PersistentId, SampleId, SampleMapId, SampleZoneId},
    identity_table::{EntityDeclaration, IdentityTable, IdentityTableError},
};

mod maps;
pub use maps::*;
mod quantities;
pub use quantities::*;
mod ranges;
pub use ranges::*;
mod sources;
pub use sources::*;

#[derive(Debug, Error)]
pub enum SamplingError {
    #[error("sample regions must have an exclusive end after their start")]
    EmptyRegion,
    #[error("loop region leaves its playback/crop region")]
    LoopOutsideRegion,
    #[error("sample region exceeds its canonical source frame count")]
    RegionOutsideSource,
    #[error("a normalized authored value must be finite and within 0..=1")]
    InvalidUnitValue,
    #[error("authored gain must be finite")]
    NonFiniteGain,
    #[error("authored fine tuning must be finite")]
    NonFiniteFineTune,
    #[error("inclusive selection ranges must not be inverted")]
    InvertedRange,
    #[error("entity ordinal {0} is declared more than once in sampling data")]
    DuplicateIdentity(EntityOrdinal),
    #[error("sample reference {0} has no sample entity")]
    MissingSample(SampleId),
    #[error("sampling identity validation failed: {0}")]
    Identity(#[from] IdentityTableError),
    #[error("sampling asset validation failed: {0}")]
    Asset(#[from] AssetError),
}

fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

/// Canonical sampling section candidate. Pools are unordered and stored by ID;
/// each map's authored zone order is retained. Complete document validation must
/// include every section's identities and this section's canonical asset checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SamplingFields")]
#[must_use]
pub struct SamplingData {
    samples: Vec<SampleAsset>,
    maps: Vec<SampleMap>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SamplingFields {
    samples: Vec<SampleAsset>,
    maps: Vec<SampleMap>,
}

impl TryFrom<SamplingFields> for SamplingData {
    type Error = SamplingError;
    fn try_from(value: SamplingFields) -> Result<Self, Self::Error> {
        Self::new(value.samples, value.maps)
    }
}

impl SamplingData {
    /// Exhaustive section classification for the off-thread copy traversal.
    pub(crate) fn copy_sections(&self) -> (&[SampleAsset], &[SampleMap]) {
        let Self { samples, maps } = self;
        (samples, maps)
    }
    pub fn new(
        mut samples: Vec<SampleAsset>,
        mut maps: Vec<SampleMap>,
    ) -> Result<Self, SamplingError> {
        samples.sort_by_key(SampleAsset::id);
        maps.sort_by_key(SampleMap::id);
        let data = Self { samples, maps };
        let mut seen = BTreeSet::new();
        for identity in
            data.samples
                .iter()
                .map(|sample| sample.id.ordinal())
                .chain(data.maps.iter().flat_map(|map| {
                    std::iter::once(map.id.ordinal())
                        .chain(map.zones.iter().map(|zone| zone.id.ordinal()))
                }))
        {
            if !seen.insert(identity) {
                return Err(SamplingError::DuplicateIdentity(identity));
            }
        }
        Ok(data)
    }
    pub fn samples(&self) -> &[SampleAsset] {
        &self.samples
    }
    pub fn maps(&self) -> &[SampleMap] {
        &self.maps
    }
    pub fn identity_declarations(&self) -> impl Iterator<Item = EntityDeclaration> + '_ {
        self.samples
            .iter()
            .map(|sample| EntityDeclaration::root(sample.id))
            .chain(self.maps.iter().flat_map(SampleMap::identity_declarations))
    }
    pub fn asset_references(&self) -> impl Iterator<Item = (AssetId, AssetEncoding)> + '_ {
        self.samples.iter().flat_map(SampleAsset::asset_references)
    }
    /// Check section identity bounds and verified source bytes before publication.
    /// Root validation must additionally include identities from every other section.
    pub fn validate(
        &self,
        allocation: &AllocationState,
        assets: &CanonicalAssets,
    ) -> Result<(), SamplingError> {
        let identities = IdentityTable::validate(allocation, self.identity_declarations())?;
        let mut frames = BTreeMap::new();
        for sample in &self.samples {
            frames.insert(sample.id, sample.validate_assets(assets)?);
        }
        for zone in self.maps.iter().flat_map(|map| &map.zones) {
            identities.require(zone.sample)?;
            let count = frames
                .get(&zone.sample)
                .ok_or(SamplingError::MissingSample(zone.sample))?;
            zone.settings.region.validate_source(*count)?;
        }
        Ok(())
    }
}

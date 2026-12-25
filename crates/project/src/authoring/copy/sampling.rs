//! Sampling content and exactly selected immutable payloads for a captured destination.

use super::{CopyContext, CopyModelBindings, CopyModelError, graph::owned};
use crate::{
    assets::CanonicalAssets,
    identity::EntityKind,
    identity_table::EntityIdentity,
    sampling::{SampleAsset, SampleMap, SamplingData},
};
use std::collections::BTreeSet;

/// Combined captured destination section and reconciled asset leases. The whole
/// document, owner-lifetime asset evidence and destination custody still require
/// final prepare/commit validation; this object has no publication authority.
#[derive(Debug)]
#[must_use]
pub struct CopiedSampling {
    sampling: SamplingData,
    assets: CanonicalAssets,
}
impl CopiedSampling {
    pub const fn sampling(&self) -> &SamplingData {
        &self.sampling
    }
    pub const fn assets(&self) -> &CanonicalAssets {
        &self.assets
    }
    #[must_use = "attach sampling and assets to the same destination candidate"]
    pub fn into_parts(self) -> (SamplingData, CanonicalAssets) {
        (self.sampling, self.assets)
    }
}

impl CopyContext {
    pub fn copy_sampling(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedSampling, CopyModelError> {
        bindings.check_plan(self)?;
        let source = self.source.sampling();
        let (samples, maps) = source.copy_sections();
        let samples = samples
            .iter()
            .filter(|sample| self.closure.contains(sample.id()))
            .map(|sample| Ok(sample.copied_with_identity(owned(self, sample.id())?)))
            .collect::<Result<Vec<_>, CopyModelError>>()?;
        let maps = maps
            .iter()
            .filter(|map| self.closure.contains(map.id()))
            .map(|map| {
                let zones = map
                    .zones()
                    .iter()
                    .map(|zone| {
                        Ok(zone.copied_with_references(
                            owned(self, zone.id())?,
                            bindings.references().required(zone.sample())?,
                        ))
                    })
                    .collect::<Result<Vec<_>, CopyModelError>>()?;
                Ok(map.copied_with_zones(owned(self, map.id())?, zones)?)
            })
            .collect::<Result<Vec<_>, CopyModelError>>()?;
        let generated = SamplingData::new(samples, maps)?;
        verify_coverage(self, &generated)?;
        let selected_assets = self
            .source
            .assets()
            .referenced_snapshot(generated.asset_references())?;
        let assets = self
            .destination
            .assets()
            .retain_admitted(&selected_assets)?;
        let destination = &self.destination.document().data().sampling;
        let (destination_samples, destination_maps) = destination.copy_sections();
        let sampling = SamplingData::new(
            destination_samples
                .iter()
                .cloned()
                .chain(generated.samples().iter().cloned())
                .collect(),
            destination_maps
                .iter()
                .cloned()
                .chain(generated.maps().iter().cloned())
                .collect(),
        )?;
        sampling.validate(&self.allocation, &assets)?;
        Ok(CopiedSampling { sampling, assets })
    }
}

fn is_sampling(identity: EntityIdentity) -> bool {
    matches!(
        identity.kind(),
        EntityKind::Sample | EntityKind::SampleMap | EntityKind::SampleZone
    )
}

fn verify_coverage(plan: &CopyContext, generated: &SamplingData) -> Result<(), CopyModelError> {
    let mut remaining: BTreeSet<_> = plan
        .mappings()
        .filter(|(source, _)| is_sampling(*source))
        .map(|(_, destination)| destination)
        .collect();
    let actual = generated
        .samples()
        .iter()
        .map(|sample: &SampleAsset| EntityIdentity::of(sample.id()))
        .chain(generated.maps().iter().flat_map(|map: &SampleMap| {
            std::iter::once(EntityIdentity::of(map.id()))
                .chain(map.zones().iter().map(|zone| EntityIdentity::of(zone.id())))
        }));
    for identity in actual {
        if !remaining.remove(&identity) {
            return Err(CopyModelError::SamplingSelection(identity));
        }
    }
    if let Some(missing) = remaining.first() {
        return Err(CopyModelError::SamplingSelection(*missing));
    }
    Ok(())
}

impl super::CopyIdentityPlan {
    pub fn copy_sampling(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedSampling, CopyModelError> {
        self.context.copy_sampling(bindings)
    }
}

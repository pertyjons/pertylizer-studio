//! Plan-owned sampler maps and fixed voice cursors for singleton and explicit FirstMatch policies.

use super::{KeyRange, LoopRegion, PlaybackRegion, SampleMap, SampleZone, VelocityRange};
use crate::{
    plan::{PlanId, SampleSlot},
    quantities::{Gain, Hertz, MidiNote, PreparedBytes},
};

/// An immutable map address qualified by its owning compiled plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SamplerMapSlot {
    plan: PlanId,
    index: usize,
}
impl SamplerMapSlot {
    pub(crate) const fn new(plan: PlanId, index: usize) -> Self {
        Self { plan, index }
    }
    /// The plan that owns the map.
    pub const fn plan(self) -> PlanId {
        self.plan
    }
    /// The local map-table position, meaningful only within the owning plan.
    pub const fn index(self) -> usize {
        self.index
    }
}

/// One resolved zone; its PCM address and root frequency belong to the preparing plan.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct PreparedSamplerZone {
    sample: SampleSlot,
    keys: KeyRange,
    velocities: VelocityRange,
    root: MidiNote,
    root_frequency: Hertz,
    fine_factor: f64,
    region: PlaybackRegion,
    loop_region: Option<LoopRegion>,
    gain: Gain,
}
impl PreparedSamplerZone {
    pub(crate) fn prepare_with_offset(
        sample: SampleSlot,
        zone: &SampleZone,
        root_frequency: Hertz,
        node_fine: crate::quantities::Cents,
    ) -> Self {
        let mut prepared = Self::prepare(sample, zone, root_frequency);
        prepared.fine_factor = 2.0_f64
            .powf((f64::from(zone.fine_tune().as_f32()) + f64::from(node_fine.as_f32())) / 1_200.0);
        prepared
    }
    pub(crate) fn prepare(sample: SampleSlot, zone: &SampleZone, root_frequency: Hertz) -> Self {
        Self {
            sample,
            keys: zone.keys(),
            velocities: zone.velocities(),
            root: zone.root(),
            root_frequency,
            fine_factor: 2.0_f64.powf(f64::from(zone.fine_tune().as_f32()) / 1_200.0),
            region: zone.region(),
            loop_region: zone.loop_region(),
            gain: zone.gain(),
        }
    }
}

/// Ordered immutable zones. The same storage shape holds one or several zones.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedSamplerMap {
    zones: Box<[PreparedSamplerZone]>,
    selector: Option<std::sync::Arc<super::selection::FirstMatchSelector>>,
}
impl PreparedSamplerMap {
    #[cfg(test)]
    pub(crate) fn singleton(zone: PreparedSamplerZone) -> Self {
        Self {
            zones: Box::new([zone]),
            selector: None,
        }
    }
    pub(crate) fn try_singleton(
        zones: Box<[PreparedSamplerZone]>,
    ) -> Result<Self, super::selection::SelectionError> {
        if zones.len() != 1 {
            return Err(super::selection::SelectionError::InvalidStorage);
        }
        Ok(Self {
            zones,
            selector: None,
        })
    }
    #[cfg(test)]
    pub(crate) fn from_zones(zones: Box<[PreparedSamplerZone]>) -> Self {
        Self {
            zones,
            selector: None,
        }
    }
    pub(crate) fn first_match(
        zones: Box<[PreparedSamplerZone]>,
        map: &SampleMap,
    ) -> Result<Self, super::selection::SelectionError> {
        Self::first_match_with(zones, map, &mut super::selection::NativeReservations)
    }
    pub(crate) fn first_match_with(
        zones: Box<[PreparedSamplerZone]>,
        map: &SampleMap,
        reservations: &mut impl super::selection::Reservations,
    ) -> Result<Self, super::selection::SelectionError> {
        let required = super::selection::SelectionRequirements::for_map(map)?;
        let limits = super::selection::SelectionLimits::new(
            required.zones(),
            required.work(),
            required.scratch(),
            required.prepared(),
        )?;
        Ok(Self {
            zones,
            selector: Some(std::sync::Arc::new(
                super::selection::FirstMatchSelector::prepare_with(map, limits, reservations)?,
            )),
        })
    }
    /// Ordered resolved zones, without a mutable preparation handle.
    pub fn zones(&self) -> &[PreparedSamplerZone] {
        &self.zones
    }
    pub(crate) fn zone_bytes(&self) -> Option<u64> {
        u64::try_from(self.zones.len())
            .ok()?
            .checked_mul(u64::try_from(size_of::<PreparedSamplerZone>()).ok()?)
    }
    /// Logical retained map header plus its boxed zone payload; allocator metadata excluded.
    pub fn retained_bytes(&self) -> PreparedBytes {
        PreparedBytes::measured(
            self.zone_bytes()
                .and_then(|bytes| {
                    bytes.checked_add(
                        self.selector
                            .as_ref()
                            .map_or(0, |selector| selector.prepared_bytes().get()),
                    )
                })
                .and_then(|bytes| bytes.checked_add(size_of::<Self>() as u64))
                .unwrap_or(u64::MAX),
        )
    }
    /// Extra attribution beyond GraphIr's existing one SampleSlot per sampler node.
    pub(crate) fn additional_bytes(map: Option<&SampleMap>) -> PreparedBytes {
        let Some(map) = map else {
            return PreparedBytes::NONE;
        };
        let selector = if map.selection_policy() == super::SampleSelectionPolicy::FirstMatch {
            super::selection::SelectionRequirements::for_map(map)
                .map_or(u64::MAX, |required| required.prepared().get())
        } else {
            0
        };
        let bytes = u64::try_from(map.zones().len())
            .ok()
            .and_then(|n| n.checked_mul(size_of::<PreparedSamplerZone>() as u64))
            .and_then(|bytes| bytes.checked_add(size_of::<Self>() as u64))
            .and_then(|bytes| bytes.checked_add(selector));
        PreparedBytes::measured(bytes.map_or(u64::MAX, |bytes| {
            bytes.saturating_sub(size_of::<SampleSlot>() as u64)
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
struct ZoneOrdinal(usize);

/// Fixed per-voice map/zone address. Initial state chooses zero; checked note context selects any admitted zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SamplerCursor {
    map: SamplerMapSlot,
    zone: ZoneOrdinal,
}
impl SamplerCursor {
    /// Index in the preparing map's ordered zone list.
    pub const fn zone_index(self) -> usize {
        self.zone.0
    }
}

/// Borrowed map bank. Empty resources cannot resolve a cursor.
#[derive(Debug, Clone, Copy, Default)]
#[must_use]
pub struct SamplerMapResources<'a> {
    owner: Option<PlanId>,
    maps: &'a [PreparedSamplerMap],
}
impl<'a> SamplerMapResources<'a> {
    /// Test-only nonzero selection: accept only a zone borrowed from this very map.
    #[cfg(test)]
    pub(crate) fn cursor_for_zone(
        self,
        map: SamplerMapSlot,
        zone: &PreparedSamplerZone,
    ) -> Option<SamplerCursor> {
        if self.owner != Some(map.plan) {
            return None;
        }
        let selected = self.maps.get(map.index)?;
        let index = selected
            .zones
            .iter()
            .position(|held| std::ptr::eq(held, zone))?;
        let cursor = SamplerCursor {
            map,
            zone: ZoneOrdinal(index),
        };
        self.resolve_zone(map, cursor)?;
        Some(cursor)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pitch_tests;

mod hot;

/// A typed, owner-bound engine action. Only the checked plan collector constructs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SamplerContext {
    map: SamplerMapSlot,
    kind: SamplerContextKind,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SamplerContextKind {
    Selected(SamplerCursor),
    Miss,
    Cut,
}

impl PreparedSamplerMap {
    /// Resolved zones and complete shared selector view, excluding this inline map.
    pub fn storage_backing_bytes(
        &self,
    ) -> Result<PreparedBytes, crate::compile::storage::PreparationStorageError> {
        use crate::compile::storage::{PreparationStage, StorageContext};
        let store = StorageContext::new(PreparationStage::PlanView);
        let mut bytes = store.bytes::<PreparedSamplerZone>(self.zones.len())?;
        bytes = store.add(bytes, self.selector_view_backing_bytes()?)?;
        Ok(bytes)
    }
    pub(crate) fn selector_view_backing_bytes(
        &self,
    ) -> Result<PreparedBytes, crate::compile::storage::PreparationStorageError> {
        self.selector
            .as_ref()
            .map_or(Ok(PreparedBytes::NONE), |selector| {
                selector.retained_view_backing_bytes().map_err(|_| {
                    crate::compile::storage::PreparationStorageError::Layout {
                        stage: crate::compile::storage::PreparationStage::PlanView,
                    }
                })
            })
    }
}

//! Bounded sampler map resolution and plain zone reads; scanned with the render loop.
use super::{
    PreparedSamplerMap, PreparedSamplerZone, SamplerContext, SamplerContextKind, SamplerCursor,
    SamplerMapResources, SamplerMapSlot, ZoneOrdinal,
};
use crate::{
    plan::{PlanId, SampleSlot},
    quantities::{Gain, Hertz, MidiNote},
    sample::{KeyRange, LoopRegion, PlaybackRegion, VelocityRange},
};

impl PreparedSamplerZone {
    /// The authored root, retained separately from the derived frequency.
    pub const fn root_key(&self) -> MidiNote {
        self.root
    }
    pub(crate) const fn sample(&self) -> SampleSlot {
        self.sample
    }
    pub(crate) const fn keys(&self) -> KeyRange {
        self.keys
    }
    pub(crate) const fn velocities(&self) -> VelocityRange {
        self.velocities
    }
    pub(crate) const fn root_frequency(&self) -> Hertz {
        self.root_frequency
    }
    pub(crate) const fn fine_factor(&self) -> f64 {
        self.fine_factor
    }
    pub(crate) const fn region(&self) -> PlaybackRegion {
        self.region
    }
    pub(crate) const fn loop_region(&self) -> Option<LoopRegion> {
        self.loop_region
    }
    pub(crate) const fn gain(&self) -> Gain {
        self.gain
    }
}
impl SamplerCursor {
    pub(crate) const fn initial(map: SamplerMapSlot) -> Self {
        Self {
            map,
            zone: ZoneOrdinal(0),
        }
    }
}

impl<'a> SamplerMapResources<'a> {
    pub(crate) const fn new(owner: PlanId, maps: &'a [PreparedSamplerMap]) -> Self {
        Self {
            owner: Some(owner),
            maps,
        }
    }
    /// Resolve only a cursor for this map and plan, including the zone's PCM owner.
    pub fn resolve_zone(
        self,
        map: SamplerMapSlot,
        cursor: SamplerCursor,
    ) -> Option<&'a PreparedSamplerZone> {
        if cursor.map != map || self.owner != Some(map.plan) {
            return None;
        }
        let zone = self.maps.get(map.index)?.zones.get(cursor.zone.0)?;
        (zone.sample.plan() == map.plan).then_some(zone)
    }
    pub(crate) fn zone_zero(self, map: SamplerMapSlot) -> Option<&'a PreparedSamplerZone> {
        self.resolve_zone(map, SamplerCursor::initial(map))
    }
}

impl SamplerContext {
    pub(crate) const fn kind(self) -> SamplerContextKind {
        self.kind
    }
    pub(crate) const fn map(self) -> SamplerMapSlot {
        self.map
    }
    pub(crate) const fn cut(map: SamplerMapSlot) -> Self {
        Self {
            map,
            kind: SamplerContextKind::Cut,
        }
    }
}
impl PreparedSamplerMap {
    pub(crate) fn uses_selection(&self) -> bool {
        self.selector.is_some()
    }
}
impl SamplerMapResources<'_> {
    pub(crate) fn select_context(
        self,
        map: SamplerMapSlot,
        key: MidiNote,
        velocity: crate::quantities::Velocity,
    ) -> Option<SamplerContext> {
        if self.owner != Some(map.plan) {
            return None;
        }
        let prepared = self.maps.get(map.index)?;
        let selector = prepared.selector.as_ref()?;
        let kind = match selector.select(key, velocity).ok()? {
            None => SamplerContextKind::Miss,
            Some(choice) => {
                let ordinal = selector.selected_index(choice).ok()?.as_index()?;
                let cursor = SamplerCursor {
                    map,
                    zone: ZoneOrdinal(ordinal),
                };
                self.resolve_zone(map, cursor)?;
                SamplerContextKind::Selected(cursor)
            }
        };
        Some(SamplerContext { map, kind })
    }
    pub(crate) fn uses_selection(self, map: SamplerMapSlot) -> bool {
        self.owner == Some(map.plan)
            && self
                .maps
                .get(map.index)
                .is_some_and(PreparedSamplerMap::uses_selection)
    }
}

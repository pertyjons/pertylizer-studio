//! Sample zones and maps.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ZoneSettingsFields")]
#[must_use]
pub struct SampleZoneSettings {
    keys: KeyRange,
    velocities: VelocityRange,
    #[serde(with = "crate::units_serde::midi_note")]
    root_key: MidiNote,
    fine_tune: ZoneFineTune,
    pub(super) region: SampleRegion,
    loop_region: Option<SampleLoop>,
    gain: ZoneGain,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ZoneSettingsFields {
    pub(super) keys: KeyRange,
    pub(super) velocities: VelocityRange,
    #[serde(with = "crate::units_serde::midi_note")]
    pub(super) root_key: MidiNote,
    pub(super) fine_tune: ZoneFineTune,
    pub(super) region: SampleRegion,
    #[serde(deserialize_with = "required_option")]
    pub(super) loop_region: Option<SampleLoop>,
    pub(super) gain: ZoneGain,
}

impl TryFrom<ZoneSettingsFields> for SampleZoneSettings {
    type Error = SamplingError;
    fn try_from(value: ZoneSettingsFields) -> Result<Self, Self::Error> {
        Self::new(
            value.keys,
            value.velocities,
            value.root_key,
            value.fine_tune,
            value.region,
            value.loop_region,
            value.gain,
        )
    }
}

impl SampleZoneSettings {
    pub fn new(
        keys: KeyRange,
        velocities: VelocityRange,
        root_key: MidiNote,
        fine_tune: ZoneFineTune,
        region: SampleRegion,
        loop_region: Option<SampleLoop>,
        gain: ZoneGain,
    ) -> Result<Self, SamplingError> {
        if let Some(loop_region) = loop_region
            && !region.contains(loop_region.region())
        {
            return Err(SamplingError::LoopOutsideRegion);
        }
        Ok(Self {
            keys,
            velocities,
            root_key,
            fine_tune,
            region,
            loop_region,
            gain,
        })
    }
    pub const fn keys(self) -> KeyRange {
        self.keys
    }
    pub const fn velocities(self) -> VelocityRange {
        self.velocities
    }
    pub const fn root_key(self) -> MidiNote {
        self.root_key
    }
    pub const fn fine_tune(self) -> ZoneFineTune {
        self.fine_tune
    }
    pub const fn region(self) -> SampleRegion {
        self.region
    }
    pub const fn loop_region(self) -> Option<SampleLoop> {
        self.loop_region
    }
    pub const fn gain(self) -> ZoneGain {
        self.gain
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[must_use]
pub struct SampleZone {
    pub(super) id: SampleZoneId,
    pub(super) sample: SampleId,
    pub(super) settings: SampleZoneSettings,
}

impl SampleZone {
    pub(crate) fn copied_with_references(
        self,
        copied_id: SampleZoneId,
        copied_sample: SampleId,
    ) -> Self {
        let Self {
            id: _,
            sample: _,
            settings,
        } = self;
        let SampleZoneSettings {
            keys: _,
            velocities: _,
            root_key: _,
            fine_tune: _,
            region: _,
            loop_region: _,
            gain: _,
        } = settings;
        Self {
            id: copied_id,
            sample: copied_sample,
            settings,
        }
    }
    pub const fn new(id: SampleZoneId, sample: SampleId, settings: SampleZoneSettings) -> Self {
        Self {
            id,
            sample,
            settings,
        }
    }
    pub const fn id(self) -> SampleZoneId {
        self.id
    }
    pub const fn sample(self) -> SampleId {
        self.sample
    }
    pub const fn settings(self) -> SampleZoneSettings {
        self.settings
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneSelection {
    FirstMatch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MapFields")]
#[must_use]
pub struct SampleMap {
    pub(super) id: SampleMapId,
    pub(super) name: String,
    pub(super) selection: ZoneSelection,
    pub(super) zones: Vec<SampleZone>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MapFields {
    pub(super) id: SampleMapId,
    pub(super) name: String,
    pub(super) selection: ZoneSelection,
    pub(super) zones: Vec<SampleZone>,
}

impl TryFrom<MapFields> for SampleMap {
    type Error = SamplingError;
    fn try_from(value: MapFields) -> Result<Self, Self::Error> {
        Self::new(value.id, value.name, value.selection, value.zones)
    }
}

impl SampleMap {
    pub(crate) fn copied_with_zones(
        &self,
        copied_id: SampleMapId,
        copied_zones: Vec<SampleZone>,
    ) -> Result<Self, SamplingError> {
        let Self {
            id: _,
            name,
            selection,
            zones: _,
        } = self;
        Self::new(copied_id, name.clone(), *selection, copied_zones)
    }
    pub fn new(
        id: SampleMapId,
        name: String,
        selection: ZoneSelection,
        zones: Vec<SampleZone>,
    ) -> Result<Self, SamplingError> {
        if zones.len() <= 1 {
            if let Some(zone) = zones.first()
                && zone.id.ordinal() == id.ordinal()
            {
                return Err(SamplingError::DuplicateIdentity(zone.id.ordinal()));
            }
        } else {
            let mut seen = BTreeSet::from([id.ordinal()]);
            for zone in &zones {
                if !seen.insert(zone.id.ordinal()) {
                    return Err(SamplingError::DuplicateIdentity(zone.id.ordinal()));
                }
            }
        }
        Ok(Self {
            id,
            name,
            selection,
            zones,
        })
    }
    pub const fn id(&self) -> SampleMapId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub const fn selection(&self) -> ZoneSelection {
        self.selection
    }
    pub fn zones(&self) -> &[SampleZone] {
        &self.zones
    }
    /// Authoring/conformance selection; this is not an admitted audio kernel.
    pub fn select_zone(&self, key: MidiNote, velocity: SampleVelocity) -> Option<&SampleZone> {
        match self.selection {
            ZoneSelection::FirstMatch => self.zones.iter().find(|zone| {
                zone.settings.keys.holds(key) && zone.settings.velocities.holds(velocity)
            }),
        }
    }
    pub fn identity_declarations(&self) -> impl Iterator<Item = EntityDeclaration> + '_ {
        std::iter::once(EntityDeclaration::root(self.id)).chain(
            self.zones
                .iter()
                .map(|zone| EntityDeclaration::owned(zone.id, self.id)),
        )
    }
}

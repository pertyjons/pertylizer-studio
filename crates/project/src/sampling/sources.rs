//! Sample assets with their defaults and provenance.
use super::*;

/// Library defaults are retained authoring intent. A zone records its own
/// explicit settings; editing defaults does not silently rewrite existing zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DefaultsFields")]
#[must_use]
pub struct SampleDefaults {
    #[serde(with = "crate::units_serde::opt_midi_note")]
    root_key: Option<MidiNote>,
    crop: Option<SampleRegion>,
    loop_region: Option<SampleLoop>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DefaultsFields {
    #[serde(with = "crate::units_serde::opt_midi_note")]
    pub(super) root_key: Option<MidiNote>,
    #[serde(deserialize_with = "required_option")]
    pub(super) crop: Option<SampleRegion>,
    #[serde(deserialize_with = "required_option")]
    pub(super) loop_region: Option<SampleLoop>,
}

impl TryFrom<DefaultsFields> for SampleDefaults {
    type Error = SamplingError;
    fn try_from(value: DefaultsFields) -> Result<Self, Self::Error> {
        Self::new(value.root_key, value.crop, value.loop_region)
    }
}

impl SampleDefaults {
    pub fn new(
        root_key: Option<MidiNote>,
        crop: Option<SampleRegion>,
        loop_region: Option<SampleLoop>,
    ) -> Result<Self, SamplingError> {
        if let (Some(crop), Some(loop_region)) = (crop, loop_region)
            && !crop.contains(loop_region.region())
        {
            return Err(SamplingError::LoopOutsideRegion);
        }
        Ok(Self {
            root_key,
            crop,
            loop_region,
        })
    }
    pub const fn root_key(self) -> Option<MidiNote> {
        self.root_key
    }
    pub const fn crop(self) -> Option<SampleRegion> {
        self.crop
    }
    pub const fn loop_region(self) -> Option<SampleLoop> {
        self.loop_region
    }
    fn validate_source(self, frames: SourceFrameCount) -> Result<(), SamplingError> {
        if let Some(crop) = self.crop {
            crop.validate_source(frames)?;
        }
        if let Some(loop_region) = self.loop_region {
            loop_region.region().validate_source(frames)?;
        }
        Ok(())
    }
}

/// Imported path text is an inert hint, never authority to relink or open a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SampleOrigin {
    Recorded {},
    Imported {
        #[serde(deserialize_with = "required_option")]
        path_hint: Option<String>,
    },
    Generated {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SampleSource {
    pub(super) origin: SampleOrigin,
    #[serde(deserialize_with = "required_option")]
    pub(super) original_bytes: Option<AssetId>,
}

impl SampleSource {
    pub const fn new(origin: SampleOrigin, original_bytes: Option<AssetId>) -> Self {
        Self {
            origin,
            original_bytes,
        }
    }
    pub const fn origin(&self) -> &SampleOrigin {
        &self.origin
    }
    pub const fn original_bytes(&self) -> Option<AssetId> {
        self.original_bytes
    }
}

/// Sample entity metadata and source references. Asset closure/shape validation
/// happens against CanonicalAssets before publication, not by trusting metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[must_use]
pub struct SampleAsset {
    pub(super) id: SampleId,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) pcm: AssetId,
    pub(super) defaults: SampleDefaults,
    pub(super) source: SampleSource,
}

impl SampleAsset {
    pub(crate) fn copied_with_identity(&self, copied_id: SampleId) -> Self {
        let Self {
            id: _,
            name,
            description,
            pcm,
            defaults,
            source,
        } = self;
        let SampleDefaults {
            root_key: _,
            crop: _,
            loop_region: _,
        } = defaults;
        let SampleSource {
            origin,
            original_bytes: _,
        } = source;
        match origin {
            SampleOrigin::Recorded {} | SampleOrigin::Generated {} => {}
            SampleOrigin::Imported { path_hint: _ } => {}
        }
        Self {
            id: copied_id,
            name: name.clone(),
            description: description.clone(),
            pcm: *pcm,
            defaults: *defaults,
            source: source.clone(),
        }
    }
    pub fn new(
        id: SampleId,
        name: String,
        description: String,
        pcm: AssetId,
        defaults: SampleDefaults,
        source: SampleSource,
    ) -> Self {
        Self {
            id,
            name,
            description,
            pcm,
            defaults,
            source,
        }
    }
    pub const fn id(&self) -> SampleId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn description(&self) -> &str {
        &self.description
    }
    pub const fn pcm(&self) -> AssetId {
        self.pcm
    }
    pub const fn defaults(&self) -> SampleDefaults {
        self.defaults
    }
    pub const fn source(&self) -> &SampleSource {
        &self.source
    }
    pub fn asset_references(&self) -> impl Iterator<Item = (AssetId, AssetEncoding)> {
        std::iter::once((self.pcm, AssetEncoding::PcmF32LeV1)).chain(
            self.source
                .original_bytes
                .map(|id| (id, AssetEncoding::SourceBytesV1)),
        )
    }
    pub(super) fn validate_assets(
        &self,
        assets: &CanonicalAssets,
    ) -> Result<SourceFrameCount, SamplingError> {
        let pcm = assets.get(self.pcm, AssetEncoding::PcmF32LeV1)?;
        // CanonicalAsset construction guarantees this shape for PCM encoding.
        let frames = pcm.pcm_shape().ok_or(AssetError::InvalidHeader)?.frames();
        self.defaults.validate_source(frames)?;
        if let Some(id) = self.source.original_bytes {
            assets.get(id, AssetEncoding::SourceBytesV1)?;
        }
        Ok(frames)
    }
}

//! Checked temporary-material quote and streaming native-record counting.
use super::*;
use material::{MaterialIds, NativeMaterial};
use std::{alloc::Layout, sync::atomic::AtomicUsize};

#[derive(Debug, Error)]
pub enum RecordedAudioMaterialError {
    #[error("recorded audio material byte arithmetic overflow")]
    Arithmetic,
    #[error("recorded audio material needs {required:?}, limit {limit:?}")]
    Capacity {
        required: PreparationByteCount,
        limit: PreparationByteCount,
    },
    #[error("cannot allocate recorded audio material: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
    #[error("recorded audio material allocation granted an unexpected capacity")]
    GrantedCapacity,
    #[error("cannot count recorded audio records: {0}")]
    Encoding(#[from] serde_json::Error),
    #[error("{0}")]
    Definition(&'static str),
}
type Result<T> = std::result::Result<T, RecordedAudioMaterialError>;

pub(super) fn empty<T>(count: usize) -> Result<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(count)?;
    if size_of::<T>() != 0 && values.capacity() != count {
        return Err(RecordedAudioMaterialError::GrantedCapacity);
    }
    Ok(values)
}
pub(super) fn one<T>(value: T) -> Result<Vec<T>> {
    let mut values = empty(1)?;
    values.push(value);
    Ok(values)
}
pub(super) fn copy_text(value: &str) -> Result<String> {
    let mut copy = String::new();
    copy.try_reserve_exact(value.len())?;
    if copy.capacity() != value.len() {
        return Err(RecordedAudioMaterialError::GrantedCapacity);
    }
    copy.push_str(value);
    Ok(copy)
}
fn optional(value: &Option<String>) -> Result<Option<String>> {
    value.as_deref().map(copy_text).transpose()
}
// Explicit construction keeps this copy heap-free even as the domain evolves:
// adding a field requires deciding how its storage is quoted here.
fn copy_performance(p: &PerformanceSettings) -> PerformanceSettings {
    PerformanceSettings {
        midi_channel: p.midi_channel,
        key_range: p.key_range,
        transpose: p.transpose,
        max_voices: p.max_voices,
        allocation_mode: p.allocation_mode,
        stealing_strategy: p.stealing_strategy,
        oversampling: p.oversampling,
        unison_detune: p.unison_detune,
        unison_spread: p.unison_spread,
        velocity_amp_sensitivity: p.velocity_amp_sensitivity,
        velocity_filter_sensitivity: p.velocity_filter_sensitivity,
        tuning: p.tuning,
        preview_octave: p.preview_octave,
        glide_override: p.glide_override,
        sidechain: p.sidechain,
    }
}
fn copy_patch(patch: &PatchMetadata) -> Result<PatchMetadata> {
    let PatchMetadata {
        name,
        version,
        description,
        notes,
        author,
        color,
        tags,
    } = patch;
    let mut copied_tags = empty(tags.len())?;
    for tag in tags {
        copied_tags.push(copy_text(tag)?);
    }
    let author = author
        .as_ref()
        .map(|author| {
            let crate::document::Author {
                name,
                email,
                website,
                license,
            } = author;
            Ok::<_, RecordedAudioMaterialError>(crate::document::Author {
                name: copy_text(name)?,
                email: copy_text(email)?,
                website: copy_text(website)?,
                license: copy_text(license)?,
            })
        })
        .transpose()?;
    Ok(PatchMetadata {
        name: copy_text(name)?,
        version: copy_text(version)?,
        description: optional(description)?,
        notes: optional(notes)?,
        author,
        color: *color,
        tags: copied_tags,
    })
}
fn copy_draft(draft: &RecordedAudioDraft) -> Result<RecordedAudioDraft> {
    let RecordedAudioDraft {
        sample,
        map,
        sampler,
        trigger,
        track,
        mode,
    } = draft;
    let RecordedSampleDraft {
        name,
        description,
        defaults,
    } = sample;
    let sample = RecordedSampleDraft {
        name: copy_text(name)?,
        description: copy_text(description)?,
        defaults: *defaults,
    };
    let OneZoneMapDraft {
        name,
        selection,
        settings,
    } = map;
    let map = OneZoneMapDraft {
        name: copy_text(name)?,
        selection: *selection,
        settings: *settings,
    };
    let RecordedSamplerDraft {
        name,
        description,
        category,
        color,
        performance,
        trim,
        patch,
        patch_trim,
        node_description,
        parameters,
        channel,
    } = sampler;
    let sampler = RecordedSamplerDraft {
        name: copy_text(name)?,
        description: copy_text(description)?,
        category: *category,
        color: *color,
        performance: copy_performance(performance),
        trim: *trim,
        patch: copy_patch(patch)?,
        patch_trim: *patch_trim,
        node_description: copy_text(node_description)?,
        parameters: SamplerParameters {
            pitch_tracking: parameters.pitch_tracking,
            level: parameters.level,
            play_mode: parameters.play_mode,
            direction: parameters.direction,
            velocity_sensitivity: parameters.velocity_sensitivity,
            fine_tune: parameters.fine_tune,
            start_offset: parameters.start_offset,
        },
        channel: ChannelMix {
            volume: channel.volume,
            pan: channel.pan,
            mute: channel.mute,
        },
    };
    let RecordedAudioTrigger {
        name,
        description,
        start,
        length,
        velocity,
    } = trigger;
    let trigger = RecordedAudioTrigger {
        name: copy_text(name)?,
        description: copy_text(description)?,
        start: *start,
        length: *length,
        velocity: *velocity,
    };
    Ok(RecordedAudioDraft {
        sample,
        map,
        sampler,
        trigger,
        track: *track,
        mode: *mode,
    })
}

#[derive(Clone, Copy, Default)]
enum MetadataMeasure {
    #[default]
    RetainedCapacity,
    ExactCopy,
}
impl MetadataMeasure {
    fn count(self, len: usize, capacity: usize) -> usize {
        match self {
            Self::RetainedCapacity => capacity,
            Self::ExactCopy => len,
        }
    }
}
#[derive(Default)]
struct Bytes {
    value: usize,
    measure: MetadataMeasure,
}
impl Bytes {
    fn add(&mut self, bytes: usize) -> Result<()> {
        self.value = self
            .value
            .checked_add(bytes)
            .ok_or(RecordedAudioMaterialError::Arithmetic)?;
        Ok(())
    }
    fn string(&mut self, text: &String) -> Result<()> {
        self.add(self.measure.count(text.len(), text.capacity()))
    }
    fn optional(&mut self, text: &Option<String>) -> Result<()> {
        if let Some(text) = text {
            self.string(text)?;
        }
        Ok(())
    }
}
impl RecordedAudioDraft {
    /// Exact backing for a fallible metadata copy, excluding inline header/PCM.
    pub(in crate::authoring) fn metadata_copy_bytes(&self) -> Result<PreparationByteCount> {
        self.measured_metadata(MetadataMeasure::ExactCopy)
    }
    pub(in crate::authoring) fn copy_within(&self, limit: PreparationByteCount) -> Result<Self> {
        let metadata = self.metadata_copy_bytes()?.as_u64();
        let bytes = u64::try_from(size_of::<Self>())
            .ok()
            .and_then(|n| n.checked_add(metadata))
            .ok_or(RecordedAudioMaterialError::Arithmetic)?;
        let required = PreparationByteCount::new(bytes);
        if bytes > limit.as_u64() {
            return Err(RecordedAudioMaterialError::Capacity { required, limit });
        }
        copy_draft(self)
    }
    /// Retained metadata capacities, excluding this value's inline header/PCM.
    /// Used for arm/draft/successor reservations without copying an input.
    pub fn metadata_bytes(&self) -> Result<PreparationByteCount> {
        self.measured_metadata(MetadataMeasure::RetainedCapacity)
    }
    fn measured_metadata(&self, measure: MetadataMeasure) -> Result<PreparationByteCount> {
        let Self {
            sample,
            map,
            sampler,
            trigger,
            track: _,
            mode: _,
        } = self;
        let mut bytes = Bytes {
            measure,
            ..Bytes::default()
        };
        let RecordedSampleDraft {
            name,
            description,
            defaults: _,
        } = sample;
        bytes.string(name)?;
        bytes.string(description)?;
        let OneZoneMapDraft {
            name,
            selection: _,
            settings: _,
        } = map;
        bytes.string(name)?;
        let RecordedSamplerDraft {
            name,
            description,
            category: _,
            color: _,
            performance: _,
            trim: _,
            patch,
            patch_trim: _,
            node_description,
            parameters: _,
            channel: _,
        } = sampler;
        bytes.string(name)?;
        bytes.string(description)?;
        bytes.string(node_description)?;
        let PatchMetadata {
            name,
            version,
            description,
            notes,
            author,
            color: _,
            tags,
        } = patch;
        bytes.string(name)?;
        bytes.string(version)?;
        bytes.optional(description)?;
        bytes.optional(notes)?;
        if let Some(crate::document::Author {
            name,
            email,
            website,
            license,
        }) = author
        {
            bytes.string(name)?;
            bytes.string(email)?;
            bytes.string(website)?;
            bytes.string(license)?;
        }
        bytes.add(
            measure
                .count(tags.len(), tags.capacity())
                .checked_mul(size_of::<String>())
                .ok_or(RecordedAudioMaterialError::Arithmetic)?,
        )?;
        for tag in tags {
            bytes.string(tag)?;
        }
        let RecordedAudioTrigger {
            name,
            description,
            start: _,
            length: _,
            velocity: _,
        } = trigger;
        bytes.string(name)?;
        bytes.string(description)?;
        Ok(PreparationByteCount::new(
            u64::try_from(bytes.value).map_err(|_| RecordedAudioMaterialError::Arithmetic)?,
        ))
    }
}
impl InsertRecordedSampler {
    /// Heap payload allocated during the counting pass itself: exactly one
    /// metadata copy and the native one-element buffers/output-port string.
    /// Excludes input metadata, PCM and inline/stack headers.
    pub fn counting_allocation_bytes(&self) -> Result<PreparationByteCount> {
        let metadata = self
            .draft
            .measured_metadata(MetadataMeasure::ExactCopy)?
            .as_u64();
        let buffers = u64::try_from(native_backing_bytes()?)
            .map_err(|_| RecordedAudioMaterialError::Arithmetic)?;
        Ok(PreparationByteCount::new(
            metadata
                .checked_add(buffers)
                .ok_or(RecordedAudioMaterialError::Arithmetic)?,
        ))
    }
    /// Ordinary insertion moves the input metadata without a counting copy.
    /// Includes that one retained metadata owner, PCM, native backing and headers;
    /// excludes the full base/candidate and receipt, which need separate grants.
    pub fn insertion_preparation_bytes(&self) -> Result<PreparationByteCount> {
        let fixed = input_fixed_bytes(&self.pcm)?;
        Ok(PreparationByteCount::new(
            fixed
                .checked_add(self.draft.metadata_bytes()?.as_u64())
                .ok_or(RecordedAudioMaterialError::Arithmetic)?,
        ))
    }
    /// Complete operation/counting peak when metadata is copied exactly from a
    /// separately charged recording draft. This performs no allocation.
    pub(in crate::authoring) fn preparation_bytes_for_copy(
        pcm: &CanonicalAssetLease,
        draft: &RecordedAudioDraft,
    ) -> Result<PreparationByteCount> {
        let copies = draft
            .metadata_copy_bytes()?
            .as_u64()
            .checked_mul(2)
            .ok_or(RecordedAudioMaterialError::Arithmetic)?;
        Ok(PreparationByteCount::new(
            input_fixed_bytes(pcm)?
                .checked_add(copies)
                .ok_or(RecordedAudioMaterialError::Arithmetic)?,
        ))
    }
    pub(in crate::authoring) fn copy_from_lease(
        pcm: &CanonicalAssetLease,
        draft: &RecordedAudioDraft,
        limit: PreparationByteCount,
    ) -> Result<Self> {
        Self::validate(draft).map_err(|_| {
            RecordedAudioMaterialError::Definition("invalid recorded sampler intent")
        })?;
        if pcm.asset().pcm_shape().is_none() {
            return Err(RecordedAudioMaterialError::Definition(
                "recorded source is not canonical PCM",
            ));
        }
        let required = Self::preparation_bytes_for_copy(pcm, draft)?;
        if required.as_u64() > limit.as_u64() {
            return Err(RecordedAudioMaterialError::Capacity { required, limit });
        }
        let result = Self {
            pcm: pcm.clone(),
            draft: copy_draft(draft)?,
        };
        if result.material_preparation_bytes()?.as_u64() > required.as_u64() {
            return Err(RecordedAudioMaterialError::GrantedCapacity);
        }
        Ok(result)
    }
    pub(in crate::authoring) fn canonical_lease_bytes(
        pcm: &CanonicalAssetLease,
    ) -> Result<PreparationByteCount> {
        let header = Layout::new::<[AtomicUsize; 2]>()
            .extend(Layout::new::<CanonicalAsset>())
            .map_err(|_| RecordedAudioMaterialError::Arithmetic)?
            .0
            .pad_to_align()
            .size();
        let size = header
            .checked_add(pcm.asset().bytes().len())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(RecordedAudioMaterialError::Arithmetic)?;
        Ok(PreparationByteCount::new(size))
    }
    /// Conservative input-plus-counting-material peak, before making any copy.
    /// Adds exactly one metadata copy to the ordinary input/material quote.
    pub fn material_preparation_bytes(&self) -> Result<PreparationByteCount> {
        Ok(PreparationByteCount::new(
            self.insertion_preparation_bytes()?
                .as_u64()
                .checked_add(
                    self.draft
                        .measured_metadata(MetadataMeasure::ExactCopy)?
                        .as_u64(),
                )
                .ok_or(RecordedAudioMaterialError::Arithmetic)?,
        ))
    }
    /// Count the exact native new-record serializers using twelve distinct
    /// maximum-width IDs. No live allocator, candidate clone or PCM copy occurs.
    /// The caller reserves this temporary-material budget before invoking it.
    pub fn candidate_growth_bound(&self, limit: PreparationByteCount) -> Result<DocumentByteCount> {
        let required = self.material_preparation_bytes()?;
        if required.as_u64() > limit.as_u64() {
            return Err(RecordedAudioMaterialError::Capacity { required, limit });
        }
        let draft = copy_draft(&self.draft)?;
        let material =
            NativeMaterial::build(self.pcm.asset().id(), draft, MaterialIds::counting()?)?;
        // Five collection separators, null-to-quoted-u64 track binding (22),
        // and at most twenty decimal bytes for allocation high-water growth.
        let mut count = Count(5 + 22 + 20);
        serde_json::to_writer(&mut count, &material.sample)?;
        serde_json::to_writer(&mut count, &material.map)?;
        serde_json::to_writer(&mut count, &material.instrument)?;
        serde_json::to_writer(&mut count, &material.pattern)?;
        serde_json::to_writer(&mut count, &material.placement)?;
        Ok(DocumentByteCount::new(count.0))
    }
}
fn input_fixed_bytes(pcm: &CanonicalAssetLease) -> Result<u64> {
    let arc = Layout::new::<[AtomicUsize; 2]>()
        .extend(Layout::new::<CanonicalAsset>())
        .map_err(|_| RecordedAudioMaterialError::Arithmetic)?
        .0
        .pad_to_align()
        .size();
    let mut bytes = Bytes::default();
    for header in [
        size_of::<InsertRecordedSampler>(),
        size_of::<ProjectOperation>(),
        size_of::<AtomicEdit>(),
        size_of::<RecordedAudioDraft>(),
        size_of::<NativeMaterial>(),
        arc,
        native_backing_bytes()?,
    ] {
        bytes.add(header)?;
    }
    bytes.add(pcm.asset().bytes().len())?;
    let fixed = u64::try_from(bytes.value).map_err(|_| RecordedAudioMaterialError::Arithmetic)?;
    Ok(fixed)
}
fn native_backing_bytes() -> Result<usize> {
    use crate::{graph::GraphNode, notes::Note, sampling::SampleZone};
    let mut bytes = Bytes::default();
    for amount in [
        size_of::<GraphNode>(),
        size_of::<Note>(),
        size_of::<NoteId>(),
        size_of::<SampleZone>(),
        material::OUTPUT_PORT.len(),
    ] {
        bytes.add(amount)?;
    }
    Ok(bytes.value)
}
struct Count(usize);
impl std::io::Write for Count {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len())
            .ok_or_else(|| std::io::Error::other("recorded material encoded size overflow"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

//! Ordinary canonical insertion, independent of recorder/session authority.
use super::*;
use crate::{
    assets::{CanonicalAsset, CanonicalAssetLease},
    document::{ChannelMix, InstrumentCategory, PatchMetadata, PerformanceSettings},
    notes::{ClipTick, NoteVelocity},
    patterns::ClipLength,
    sampling::{SampleOrigin, SampleSource, SampleVelocity},
    values::{PortKey, ProjectColor},
};

/// Complete settings for a fresh owned one-node sampler and empty channel graph.
/// No existing instrument is modified or implicitly rebound.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedSamplerDraft {
    pub name: String,
    pub description: String,
    pub category: InstrumentCategory,
    pub color: Option<ProjectColor>,
    pub performance: PerformanceSettings,
    pub trim: LinearGain,
    pub patch: PatchMetadata,
    pub patch_trim: LinearGain,
    pub node_description: String,
    pub parameters: SamplerParameters,
    pub channel: ChannelMix,
}

/// An explicitly authored finite trigger; its duration is independent of PCM
/// source length. OneShot/Sustain/Loop behavior remains the sampler's setting.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedAudioTrigger {
    pub name: String,
    pub description: String,
    pub start: SongTick,
    pub length: ClipLength,
    pub velocity: NoteVelocity,
}

/// Must be the sole operation of its atomic edit. Creates canonical PCM sample,
/// one-zone map, owned sampler instrument, neutral root-key trigger and clip on
/// the named existing unbound instrument track. Every authored setting is kept.
/// The recording owner must establish mapping, source quality and retry custody;
/// this ordinary primitive grants none of those authorities. Replace is refused.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedAudioDraft {
    pub sample: RecordedSampleDraft,
    pub map: OneZoneMapDraft,
    pub sampler: RecordedSamplerDraft,
    pub trigger: RecordedAudioTrigger,
    pub track: TrackId,
    pub mode: NoteCommitMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedSampleDraft {
    pub name: String,
    pub description: String,
    pub defaults: crate::sampling::SampleDefaults,
}

mod budget;
mod material;
pub use budget::RecordedAudioMaterialError;

/// Verified PCM lease and insertion intent. The lease grants no source/epoch
/// authority and owns no second asset store. Mapped recording must establish
/// authority and resource admission before using this ordinary primitive.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct InsertRecordedSampler {
    pcm: CanonicalAssetLease,
    draft: RecordedAudioDraft,
}
#[derive(Debug, Error)]
pub enum RecordedSamplerInsertionError {
    #[error("recorded audio replace is not implemented")]
    Replace,
    #[error(
        "root-key trigger is outside the zone or instrument selection, or instrument transpose is nonzero"
    )]
    TriggerSelection,
    #[error(transparent)]
    Sample(#[from] SampleImportError),
}
impl InsertRecordedSampler {
    pub fn new(
        pcm: CanonicalAsset,
        draft: RecordedAudioDraft,
    ) -> Result<Self, RecordedSamplerInsertionError> {
        Self::validate(&draft)?;
        if pcm.pcm_shape().is_none() {
            return Err(SampleImportError::NotPcm.into());
        }
        Ok(Self {
            pcm: pcm.into_lease(),
            draft,
        })
    }
    pub fn from_lease(
        pcm: CanonicalAssetLease,
        draft: RecordedAudioDraft,
    ) -> Result<Self, RecordedSamplerInsertionError> {
        Self::validate(&draft)?;
        if pcm.asset().pcm_shape().is_none() {
            return Err(SampleImportError::NotPcm.into());
        }
        Ok(Self { pcm, draft })
    }
    pub(in crate::authoring) fn set_recorded_origin(&mut self, origin: SongTick) {
        self.draft.trigger.start = origin;
    }
    pub fn pcm(&self) -> &CanonicalAssetLease {
        &self.pcm
    }
    pub(in crate::authoring) fn validate(
        draft: &RecordedAudioDraft,
    ) -> Result<(), RecordedSamplerInsertionError> {
        if draft.mode != NoteCommitMode::Overdub {
            return Err(RecordedSamplerInsertionError::Replace);
        }
        let root = draft.map.settings.root_key();
        if !draft.map.settings.keys().holds(root)
            || !draft
                .map
                .settings
                .velocities()
                .holds(SampleVelocity::new(draft.trigger.velocity.as_unit()))
            || !draft.sampler.performance.key_range.holds(root)
            || draft.sampler.performance.transpose.as_semitones().as_f32() != 0.0
        {
            return Err(RecordedSamplerInsertionError::TriggerSelection);
        }
        Ok(())
    }
}

pub(super) fn apply(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    request: InsertRecordedSampler,
    state: &mut OperationState,
) -> Result<(), EditError> {
    let track = base
        .data()
        .tracks
        .iter()
        .find(|t| t.id() == request.draft.track)
        .ok_or(EditError::Missing(EntityIdentity::of(request.draft.track)))?;
    if !matches!(track, Track::Instrument(t) if t.instrument.is_none()) {
        return Err(EditError::Invalid(
            "recorded audio requires an explicitly unbound instrument track",
        ));
    }
    let track_id = request.draft.track;
    let ids = material::MaterialIds::allocate(batch)?;
    let material = material::NativeMaterial::build(request.pcm.asset().id(), request.draft, ids)?;
    state.samples.incoming_bytes = state
        .samples
        .incoming_bytes
        .checked_add(
            u64::try_from(request.pcm.asset().bytes().len())
                .map_err(|_| EditError::Invalid("recorded PCM length overflow"))?,
        )
        .ok_or(EditError::Invalid("incoming asset byte length overflow"))?;
    let _asset = state
        .samples
        .assets
        .insert_lease(request.pcm)
        .map_err(|_| EditError::Invalid("asset staging failed"))?;
    material.append(candidate)?;
    let track = candidate
        .tracks
        .iter_mut()
        .find_map(|t| match t {
            Track::Instrument(t) if t.id == track_id => Some(t),
            _ => None,
        })
        .ok_or(EditError::Missing(EntityIdentity::of(track_id)))?;
    track.instrument = Some(ids.instrument);
    state.created.extend(ids.created());
    state.touched.extend(ids.edited());
    state.touched.insert(EditedEntity::Track(track_id));
    Ok(())
}

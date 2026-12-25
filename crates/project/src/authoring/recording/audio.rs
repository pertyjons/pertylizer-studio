//! Canonical mapped-audio intent. Evidence creation remains a trusted host duty.
use super::{context::RecordingContext, types::*};
use crate::{
    assets::{CanonicalAssetLease, PcmShape},
    authoring::{
        compilation::ConfirmationView,
        operations::{
            AffectedReference, AtomicEdit, InsertRecordedSampler, OperationDiagnostic,
            OperationResult, PreparationByteCount, ProjectOperation, RecordedAudioDraft,
        },
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    document::Track,
    identity::TrackId,
    identity_table::EntityIdentity,
};
use std::marker::PhantomData;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RecordedNominalFrame(u64);
impl RecordedNominalFrame {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Original whole-window endpoints. Musical ticks may collapse; PCM may not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RecordedPcmMapping {
    first: RecordedNominalFrame,
    last: RecordedNominalFrame,
    onset: SongTick,
    end: SongTick,
    onset_error: NativeFrameError,
    end_error: NativeFrameError,
}
impl RecordedPcmMapping {
    pub fn new(
        first: RecordedNominalFrame,
        last: RecordedNominalFrame,
        onset: SongTick,
        end: SongTick,
        onset_error: NativeFrameError,
        end_error: NativeFrameError,
    ) -> Result<Self, RecordingError> {
        if first >= last || onset > end {
            return Err(RecordingError::Intent(
                "audio mapping endpoints are reversed or PCM is empty",
            ));
        }
        Ok(Self {
            first,
            last,
            onset,
            end,
            onset_error,
            end_error,
        })
    }
    pub const fn first(&self) -> RecordedNominalFrame {
        self.first
    }
    pub const fn last(&self) -> RecordedNominalFrame {
        self.last
    }
    pub const fn onset(&self) -> SongTick {
        self.onset
    }
    pub const fn end(&self) -> SongTick {
        self.end
    }
    pub const fn onset_error(&self) -> NativeFrameError {
        self.onset_error
    }
    pub const fn end_error(&self) -> NativeFrameError {
        self.end_error
    }
}

/// Trusted host evidence, not a certification obtained by implementing a trait.
/// A qualified native host fixes one private evidence type whose constructor
/// checks actual adoption, owner/session/sequence and original projection map.
/// Reserve the complete declared charge before constructing it. Include all
/// independent source pins, PCM, inline fields and owned backing capacities.
pub trait RecordedPcmEvidence {
    fn source_snapshot(&self) -> &ProjectSnapshot;
    fn confirmation(&self) -> &ConfirmationView;
    fn pcm(&self) -> &CanonicalAssetLease;
    fn source_selection(&self) -> SourceInterval;
    fn mapping(&self) -> &RecordedPcmMapping;
    fn format(&self) -> PcmShape;
    fn retained_bytes(&self) -> Result<RecordingBytes, RecordingError>;
}

/// Owns precisely the host's fixed evidence; offers no mutable or extraction API.
#[must_use]
pub struct OwnedAudioProjection<E> {
    evidence: E,
}
impl<E: RecordedPcmEvidence> OwnedAudioProjection<E> {
    pub fn from_evidence(evidence: E) -> Self {
        Self { evidence }
    }
    pub fn source_snapshot(&self) -> &ProjectSnapshot {
        self.evidence.source_snapshot()
    }
    pub fn confirmation(&self) -> &ConfirmationView {
        self.evidence.confirmation()
    }
    pub fn pcm(&self) -> &CanonicalAssetLease {
        self.evidence.pcm()
    }
    pub fn source_selection(&self) -> SourceInterval {
        self.evidence.source_selection()
    }
    pub fn mapping(&self) -> &RecordedPcmMapping {
        self.evidence.mapping()
    }
    pub fn format(&self) -> PcmShape {
        self.evidence.format()
    }
    pub fn retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        let declared = self.evidence.retained_bytes()?;
        if declared.as_u64()
            < Self::minimum_retained_bytes(self.source_snapshot(), self.pcm())?.as_u64()
        {
            return Err(RecordingError::Capacity("audio evidence minimum retention"));
        }
        Ok(declared)
    }
    /// Minimum common material charge. The private host must add all other
    /// owned fields/backing; this cannot inspect arbitrary E's heap storage.
    pub fn minimum_retained_bytes(
        source: &ProjectSnapshot,
        pcm: &CanonicalAssetLease,
    ) -> Result<RecordingBytes, RecordingError> {
        let inline = u64::try_from(size_of::<E>()).map_err(|_| arithmetic())?;
        let lease = InsertRecordedSampler::canonical_lease_bytes(pcm)?.as_u64();
        let confirmation = ConfirmationView::backing_bytes()
            .map_err(|_| arithmetic())?
            .as_u64();
        super::types::retained_pin_bytes(source)
            .and_then(|n| n.checked_add(inline))
            .and_then(|n| n.checked_add(lease))
            .and_then(|n| n.checked_add(confirmation))
            .map(RecordingBytes::new)
            .ok_or_else(arithmetic)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct AudioDestination {
    pub track: TrackId,
    pub origin: SongTick,
}

#[must_use]
pub struct AudioArmContext<E> {
    base: ProjectSnapshot,
    source: SourceInterval,
    quantization: RecordingQuantization,
    material: RecordedAudioDraft,
    evidence: PhantomData<fn() -> E>,
}
/// Fixed recording transaction input, converted to the ordinary sole sampler
/// insertion. No PCM or reusable source token can be supplied through this input.
#[must_use]
pub struct ImportRecordedAudio {
    base: ProjectSnapshot,
    source: SourceInterval,
    quantization: RecordingQuantization,
    material: RecordedAudioDraft,
    acknowledge_original_tempo: bool,
    recovery: Option<RecoverySelection>,
}
impl PartialEq for ImportRecordedAudio {
    fn eq(&self, other: &Self) -> bool {
        self.base.shares_lifetime(&other.base)
            && self.base.revision() == other.base.revision()
            && self.source == other.source
            && self.quantization == other.quantization
            && self.material == other.material
            && self.acknowledge_original_tempo == other.acknowledge_original_tempo
            && self.recovery == other.recovery
    }
}
impl ImportRecordedAudio {
    pub fn material(&self) -> &RecordedAudioDraft {
        &self.material
    }
    pub fn base(&self) -> &ProjectSnapshot {
        &self.base
    }
}
impl<E: RecordedPcmEvidence> AudioArmContext<E> {
    pub fn new(
        base: ProjectSnapshot,
        source: SourceInterval,
        quantization: RecordingQuantization,
        material: RecordedAudioDraft,
    ) -> Result<Self, RecordingError> {
        let context = Self {
            base,
            source,
            quantization,
            material,
            evidence: PhantomData,
        };
        context.validate_arm()?;
        Ok(context)
    }
    pub fn source(&self) -> SourceInterval {
        self.source
    }
    pub fn material(&self) -> &RecordedAudioDraft {
        &self.material
    }
    pub fn first_draft(
        &self,
        creation_limit: RecordingBytes,
    ) -> Result<ImportRecordedAudio, RecordingError> {
        self.attempt(
            self.base.clone(),
            AudioDestination {
                track: self.material.track,
                origin: self.material.trigger.start,
            },
            false,
            None,
            creation_limit,
        )
    }
    /// Checked cold metadata construction. The caller's grant permits this
    /// input copy only; owner admission independently checks retained capacity.
    pub fn attempt(
        &self,
        base: ProjectSnapshot,
        destination: AudioDestination,
        acknowledge_original_tempo: bool,
        recovery: Option<RecoverySelection>,
        creation_limit: RecordingBytes,
    ) -> Result<ImportRecordedAudio, RecordingError> {
        let metadata = self.material.metadata_copy_bytes()?.as_u64();
        let bytes = super::types::retained_pin_bytes(&base)
            .and_then(|n| n.checked_add(u64::try_from(size_of::<ImportRecordedAudio>()).ok()?))
            .and_then(|n| n.checked_add(metadata))
            .ok_or_else(arithmetic)?;
        if bytes > creation_limit.as_u64() {
            return Err(RecordingError::Capacity("audio attempt construction"));
        }
        let mut material = self
            .material
            .copy_within(PreparationByteCount::new(creation_limit.as_u64()))?;
        material.track = destination.track;
        material.trigger.start = destination.origin;
        let draft = ImportRecordedAudio {
            base,
            source: self.source,
            quantization: self.quantization,
            material,
            acknowledge_original_tempo,
            recovery,
        };
        self.validate_draft(&draft, false)?;
        Ok(draft)
    }
}
impl<E: RecordedPcmEvidence> super::context::sealed::Context for AudioArmContext<E> {}
impl<E: RecordedPcmEvidence> RecordingContext for AudioArmContext<E> {
    type Draft = ImportRecordedAudio;
    type Projection = OwnedAudioProjection<E>;
    fn base(&self) -> &ProjectSnapshot {
        &self.base
    }
    fn draft_base(draft: &ImportRecordedAudio) -> &ProjectSnapshot {
        &draft.base
    }
    fn arm_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        let Self {
            base,
            source: _,
            quantization: _,
            material,
            evidence: _,
        } = self;
        retention(base, material.metadata_bytes()?.as_u64())
    }
    fn first_draft_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        retention(&self.base, self.material.metadata_copy_bytes()?.as_u64())
    }
    fn draft_retained_bytes(draft: &ImportRecordedAudio) -> Result<RecordingBytes, RecordingError> {
        let ImportRecordedAudio {
            base,
            source: _,
            quantization: _,
            material,
            acknowledge_original_tempo: _,
            recovery: _,
        } = draft;
        retention(base, material.metadata_bytes()?.as_u64())
    }
    fn projection_retained_bytes(
        projection: &OwnedAudioProjection<E>,
    ) -> Result<RecordingBytes, RecordingError> {
        projection.retained_bytes()
    }
    fn acknowledges_original_tempo(draft: &ImportRecordedAudio) -> bool {
        draft.acknowledge_original_tempo
    }
    fn validate_arm(&self) -> Result<(), RecordingError> {
        validate(&self.base, self.quantization, &self.material)
    }
    fn validate_draft(
        &self,
        draft: &ImportRecordedAudio,
        first: bool,
    ) -> Result<(), RecordingError> {
        if draft.source != self.source
            || draft.quantization != self.quantization
            || !same_settings(&self.material, &draft.material)
        {
            return Err(RecordingError::Intent(
                "audio retry cannot change armed source or material settings",
            ));
        }
        if first
            && (!draft.base.shares_lifetime(&self.base)
                || draft.base.revision() != self.base.revision()
                || draft.material.track != self.material.track
                || draft.material.trigger.start != self.material.trigger.start
                || draft.acknowledge_original_tempo
                || draft.recovery.is_some())
        {
            return Err(RecordingError::Intent(
                "first audio attempt must match its armed intent",
            ));
        }
        validate(&draft.base, draft.quantization, &draft.material)
    }
    fn validate_recovery(draft: &ImportRecordedAudio) -> Result<(), RecordingError> {
        if draft.recovery.is_some() {
            return Err(RecordingError::Intent("audio recovery is not implemented"));
        }
        Ok(())
    }
    fn prepare_edit(
        &self,
        draft: &ImportRecordedAudio,
        projection: &OwnedAudioProjection<E>,
        limits: RecordingLimits,
    ) -> Result<AtomicEdit, RecordingError> {
        self.validate_draft(draft, false)?;
        Self::validate_recovery(draft)?;
        let source = projection.source_snapshot();
        let map = projection.mapping();
        if !source.shares_lifetime(&self.base)
            || source.document().data().transport != self.base.document().data().transport
            || projection.confirmation().revision() != source.revision()
            || projection.source_selection() != self.source
            || projection.pcm().asset().pcm_shape() != Some(projection.format())
            || projection.format().frames().as_u64() != map.last.as_u64() - map.first.as_u64()
            || map.onset < self.source.start()
            || map.end > self.source.end()
        {
            return Err(RecordingError::Intent(
                "audio evidence does not match the original source window",
            ));
        }
        let snapped = super::notes::quantize(map.onset.as_u64(), self.quantization)?;
        if snapped < self.source.start().as_u64() || snapped > self.source.end().as_u64() {
            return Err(RecordingError::Intent(
                "quantized audio onset is outside the source interval",
            ));
        }
        let origin = draft
            .material
            .trigger
            .start
            .as_u64()
            .checked_add(snapped - self.source.start().as_u64())
            .ok_or_else(arithmetic)?;
        let _end = origin
            .checked_add(draft.material.trigger.length.as_u64())
            .ok_or_else(arithmetic)?;
        let remaining = projection_capacity(projection, limits)?;
        let mut request = InsertRecordedSampler::copy_from_lease(
            projection.pcm(),
            &draft.material,
            PreparationByteCount::new(remaining),
        )?;
        request.set_recorded_origin(SongTick::new(origin));
        Ok(AtomicEdit::single(ProjectOperation::InsertRecordedSampler(
            Box::new(request),
        )))
    }
    fn check_preparation(
        snapshot: &ProjectSnapshot,
        edit: &AtomicEdit,
        projection: &OwnedAudioProjection<E>,
        limits: RecordingLimits,
    ) -> Result<(), RecordingError> {
        let [ProjectOperation::InsertRecordedSampler(request)] = edit.operations() else {
            return Err(RecordingError::Intent(
                "audio recording requires one sampler insertion",
            ));
        };
        let remaining = projection_capacity(projection, limits)?;
        let growth = u64::try_from(
            request
                .candidate_growth_bound(PreparationByteCount::new(remaining))?
                .get(),
        )
        .map_err(|_| arithmetic())?;
        let (preparation, receipt) = candidate_bound(snapshot, request.pcm(), growth)?;
        if preparation > limits.preparation_bytes.as_u64()
            || receipt > limits.receipt_bytes.as_u64()
        {
            return Err(RecordingError::Capacity(
                "audio candidate or receipt entitlement",
            ));
        }
        Ok(())
    }
}
fn arithmetic() -> RecordingError {
    RecordingError::Capacity("audio retention or mapping arithmetic")
}
fn retention(base: &ProjectSnapshot, metadata: u64) -> Result<RecordingBytes, RecordingError> {
    super::types::retained_pin_bytes(base)
        .and_then(|n| n.checked_add(metadata))
        .map(RecordingBytes::new)
        .ok_or_else(arithmetic)
}
fn same_settings(a: &RecordedAudioDraft, b: &RecordedAudioDraft) -> bool {
    let RecordedAudioDraft {
        sample,
        map,
        sampler,
        trigger,
        track: _,
        mode,
    } = a;
    let super::super::operations::RecordedAudioTrigger {
        name,
        description,
        start: _,
        length,
        velocity,
    } = trigger;
    *sample == b.sample
        && *map == b.map
        && *sampler == b.sampler
        && *mode == b.mode
        && *name == b.trigger.name
        && *description == b.trigger.description
        && *length == b.trigger.length
        && *velocity == b.trigger.velocity
}
fn validate(
    base: &ProjectSnapshot,
    quantization: RecordingQuantization,
    material: &RecordedAudioDraft,
) -> Result<(), RecordingError> {
    InsertRecordedSampler::validate(material)
        .map_err(|_| RecordingError::Intent("invalid audio material or unsupported replace"))?;
    if matches!(quantization, RecordingQuantization::Grid(span) if span.as_u64()==0) {
        return Err(RecordingError::Intent("quantization grid must be positive"));
    }
    if !base.document().data().tracks.iter().any(
        |t| matches!(t, Track::Instrument(t) if t.id == material.track && t.instrument.is_none()),
    ) {
        return Err(RecordingError::Intent(
            "audio destination requires an existing unbound instrument track",
        ));
    }
    let _end = material
        .trigger
        .start
        .as_u64()
        .checked_add(material.trigger.length.as_u64())
        .ok_or_else(arithmetic)?;
    Ok(())
}
fn projection_capacity<E: RecordedPcmEvidence>(
    projection: &OwnedAudioProjection<E>,
    limits: RecordingLimits,
) -> Result<u64, RecordingError> {
    limits
        .projection_bytes
        .as_u64()
        .checked_sub(projection.retained_bytes()?.as_u64())
        .ok_or(RecordingError::Capacity(
            "audio evidence projection entitlement",
        ))
}
fn candidate_bound(
    snapshot: &ProjectSnapshot,
    pcm: &CanonicalAssetLease,
    growth: u64,
) -> Result<(u64, u64), RecordingError> {
    let entities = 12usize
        .checked_mul(size_of::<EntityIdentity>())
        .and_then(|n| n.checked_add(13usize.checked_mul(size_of::<AffectedReference>())?))
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(arithmetic)?;
    let fixed =
        u64::try_from(size_of::<OperationResult>() + 2 * size_of::<OperationDiagnostic>() + 1024)
            .map_err(|_| arithmetic())?
            .max(2048);
    let receipt = entities.checked_add(fixed).ok_or_else(arithmetic)?;
    let lease = InsertRecordedSampler::canonical_lease_bytes(pcm)?.as_u64();
    let preparation = super::types::pin_bytes(snapshot)
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_add(growth.checked_mul(2)?))
        .and_then(|n| n.checked_add(lease.checked_mul(4)?))
        .and_then(|n| n.checked_add(receipt.checked_mul(3)?))
        .ok_or_else(arithmetic)?;
    Ok((preparation, receipt))
}

#[cfg(test)]
mod tests;

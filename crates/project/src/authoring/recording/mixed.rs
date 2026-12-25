//! Closed note/audio intent under one canonical recording owner and budget.
use super::*;
use crate::authoring::{operations::AtomicEdit, revision::ProjectSnapshot};

#[must_use]
pub enum RecordingIntent<E> {
    Notes(ArmContext),
    Audio(Box<AudioArmContext<E>>),
}
/// Kind is part of fixed attempt input; an existing row cannot be retargeted.
#[must_use]
#[derive(PartialEq)]
pub enum RecordingDraft {
    Notes(CommitDraft),
    Audio(Box<ImportRecordedAudio>),
}
#[must_use]
pub enum RecordingProjection<E> {
    Notes(OwnedNoteProjection),
    Audio(Box<OwnedAudioProjection<E>>),
}
impl<E: RecordedPcmEvidence> RecordingIntent<E> {
    /// Caller-owned input construction. Admission separately charges the boxed
    /// payload before backend arm preparation; moving this input copies no data.
    pub fn audio(context: AudioArmContext<E>) -> Self {
        Self::Audio(Box::new(context))
    }
    pub fn first_draft(
        &self,
        creation_limit: RecordingBytes,
    ) -> Result<RecordingDraft, RecordingError> {
        if self.first_draft_retained_bytes()?.as_u64() > creation_limit.as_u64() {
            return Err(RecordingError::Capacity("mixed first-draft construction"));
        }
        match self {
            Self::Notes(context) => Ok(RecordingDraft::Notes(context.first_draft())),
            Self::Audio(context) => Ok(RecordingDraft::Audio(Box::new(
                context.first_draft(creation_limit)?,
            ))),
        }
    }
}
impl<E: RecordedPcmEvidence> RecordingProjection<E> {
    /// Use this reduced grant before constructing the fixed audio evidence.
    /// The E quote includes E's own header; the Box pointer lives in the already
    /// charged row. Only any additional wrapper payload needs another charge.
    pub fn audio_limits(mut limits: RecordingLimits) -> Result<RecordingLimits, RecordingError> {
        limits.projection_bytes = RecordingBytes::new(
            limits
                .projection_bytes
                .as_u64()
                .checked_sub(audio_projection_overhead::<E>()?)
                .ok_or(RecordingError::Capacity("mixed audio projection header"))?,
        );
        Ok(limits)
    }
    /// Box with the original row limits. The reduced audio_limits grant is
    /// for evidence construction, rather than a second input to this method.
    pub fn audio(
        projection: OwnedAudioProjection<E>,
        limits: RecordingLimits,
    ) -> Result<Self, RecordingError> {
        let grant = Self::audio_limits(limits)?;
        if projection.retained_bytes()?.as_u64() > grant.projection_bytes.as_u64() {
            return Err(RecordingError::Capacity("boxed audio evidence entitlement"));
        }
        Ok(Self::Audio(Box::new(projection)))
    }
}
impl<E: RecordedPcmEvidence> super::context::sealed::Context for RecordingIntent<E> {}
impl<E: RecordedPcmEvidence> RecordingContext for RecordingIntent<E> {
    type Draft = RecordingDraft;
    type Projection = RecordingProjection<E>;
    fn base(&self) -> &ProjectSnapshot {
        match self {
            Self::Notes(context) => context.base(),
            Self::Audio(context) => context.base(),
        }
    }
    fn draft_base(draft: &RecordingDraft) -> &ProjectSnapshot {
        match draft {
            RecordingDraft::Notes(draft) => ArmContext::draft_base(draft),
            RecordingDraft::Audio(draft) => AudioArmContext::<E>::draft_base(draft),
        }
    }
    fn arm_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        match self {
            Self::Notes(context) => context.arm_retained_bytes(),
            Self::Audio(context) => {
                with_payload::<AudioArmContext<E>>(context.arm_retained_bytes()?)
            }
        }
    }
    fn first_draft_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        match self {
            Self::Notes(context) => context.first_draft_retained_bytes(),
            Self::Audio(context) => {
                with_payload::<ImportRecordedAudio>(context.first_draft_retained_bytes()?)
            }
        }
    }
    fn draft_retained_bytes(draft: &RecordingDraft) -> Result<RecordingBytes, RecordingError> {
        match draft {
            RecordingDraft::Notes(draft) => ArmContext::draft_retained_bytes(draft),
            RecordingDraft::Audio(draft) => with_payload::<ImportRecordedAudio>(
                AudioArmContext::<E>::draft_retained_bytes(draft)?,
            ),
        }
    }
    fn projection_retained_bytes(
        projection: &RecordingProjection<E>,
    ) -> Result<RecordingBytes, RecordingError> {
        match projection {
            RecordingProjection::Notes(projection) => {
                ArmContext::projection_retained_bytes(projection)
            }
            RecordingProjection::Audio(projection) => with_payload::<OwnedAudioProjection<E>>(
                AudioArmContext::<E>::projection_retained_bytes(projection)?,
            ),
        }
    }
    fn acknowledges_original_tempo(draft: &RecordingDraft) -> bool {
        match draft {
            RecordingDraft::Notes(draft) => ArmContext::acknowledges_original_tempo(draft),
            RecordingDraft::Audio(draft) => {
                AudioArmContext::<E>::acknowledges_original_tempo(draft)
            }
        }
    }
    fn validate_arm(&self) -> Result<(), RecordingError> {
        match self {
            Self::Notes(context) => context.validate_arm(),
            Self::Audio(context) => context.validate_arm(),
        }
    }
    fn validate_draft(&self, draft: &RecordingDraft, first: bool) -> Result<(), RecordingError> {
        match (self, draft) {
            (Self::Notes(context), RecordingDraft::Notes(draft)) => {
                context.validate_draft(draft, first)
            }
            (Self::Audio(context), RecordingDraft::Audio(draft)) => {
                context.validate_draft(draft, first)
            }
            _ => Err(kind_mismatch()),
        }
    }
    fn validate_recovery(draft: &RecordingDraft) -> Result<(), RecordingError> {
        match draft {
            RecordingDraft::Notes(draft) => ArmContext::validate_recovery(draft),
            RecordingDraft::Audio(draft) => AudioArmContext::<E>::validate_recovery(draft),
        }
    }
    fn prepare_edit(
        &self,
        draft: &RecordingDraft,
        projection: &RecordingProjection<E>,
        limits: RecordingLimits,
    ) -> Result<AtomicEdit, RecordingError> {
        match (self, draft, projection) {
            (
                Self::Notes(context),
                RecordingDraft::Notes(draft),
                RecordingProjection::Notes(projection),
            ) => context.prepare_edit(draft, projection, limits),
            (
                Self::Audio(context),
                RecordingDraft::Audio(draft),
                RecordingProjection::Audio(projection),
            ) => context.prepare_edit(
                draft,
                projection,
                RecordingProjection::<E>::audio_limits(limits)?,
            ),
            _ => Err(kind_mismatch()),
        }
    }
    fn check_preparation(
        snapshot: &ProjectSnapshot,
        edit: &AtomicEdit,
        projection: &RecordingProjection<E>,
        limits: RecordingLimits,
    ) -> Result<(), RecordingError> {
        match projection {
            RecordingProjection::Notes(projection) => {
                ArmContext::check_preparation(snapshot, edit, projection, limits)
            }
            RecordingProjection::Audio(projection) => AudioArmContext::<E>::check_preparation(
                snapshot,
                edit,
                projection,
                RecordingProjection::<E>::audio_limits(limits)?,
            ),
        }
    }
}
fn kind_mismatch() -> RecordingError {
    RecordingError::Intent("recording draft/projection kind does not match its armed intent")
}
fn with_payload<T>(bytes: RecordingBytes) -> Result<RecordingBytes, RecordingError> {
    u64::try_from(size_of::<T>())
        .ok()
        .and_then(|header| bytes.as_u64().checked_add(header))
        .map(RecordingBytes::new)
        .ok_or(RecordingError::Capacity(
            "mixed recording boxed payload arithmetic",
        ))
}
fn audio_projection_overhead<E>() -> Result<u64, RecordingError> {
    size_of::<OwnedAudioProjection<E>>()
        .checked_sub(size_of::<E>())
        .and_then(|bytes| u64::try_from(bytes).ok())
        .ok_or(RecordingError::Capacity(
            "mixed audio wrapper header arithmetic",
        ))
}

#[cfg(test)]
mod tests;

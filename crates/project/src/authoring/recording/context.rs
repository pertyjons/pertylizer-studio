//! Closed canonical intent laws; backends cannot replace the custody protocol.
use super::types::{RecordingBytes, RecordingError, RecordingLimits};
use crate::authoring::{operations::AtomicEdit, revision::ProjectSnapshot};
pub(super) mod sealed {
    pub trait Context {}
}
/// Canonical intent and pre-publication preparation only. Implementations are
/// sealed inside the domain crate. No method runs after the final source loan.
/// Retention quotes count each independently pinned snapshot and every owned
/// metadata capacity. Inline context/draft headers already live in the charged
/// row. Backends cannot implement alternate context laws outside this crate.
/// Retention quotes and intent validation borrow existing state without
/// allocating or copying metadata. Payload conversion uses its separate grant.
pub trait RecordingContext: sealed::Context {
    type Draft: PartialEq;
    type Projection;
    fn base(&self) -> &ProjectSnapshot;
    fn draft_base(draft: &Self::Draft) -> &ProjectSnapshot;
    fn arm_retained_bytes(&self) -> Result<RecordingBytes, RecordingError>;
    fn first_draft_retained_bytes(&self) -> Result<RecordingBytes, RecordingError>;
    fn draft_retained_bytes(draft: &Self::Draft) -> Result<RecordingBytes, RecordingError>;
    fn projection_retained_bytes(
        projection: &Self::Projection,
    ) -> Result<RecordingBytes, RecordingError>;
    fn acknowledges_original_tempo(draft: &Self::Draft) -> bool;
    fn validate_arm(&self) -> Result<(), RecordingError>;
    fn validate_draft(&self, draft: &Self::Draft, first: bool) -> Result<(), RecordingError>;
    fn validate_recovery(draft: &Self::Draft) -> Result<(), RecordingError>;
    fn prepare_edit(
        &self,
        draft: &Self::Draft,
        projection: &Self::Projection,
        limits: RecordingLimits,
    ) -> Result<AtomicEdit, RecordingError>;
    fn check_preparation(
        snapshot: &ProjectSnapshot,
        edit: &AtomicEdit,
        projection: &Self::Projection,
        limits: RecordingLimits,
    ) -> Result<(), RecordingError>;
}

//! Capture rows, slots and their refresh.
use super::*;

pub(super) struct Row<B: CaptureBackend> {
    pub(super) origin: crate::authoring::operations::OperationOrigin,
    pub(super) arm: B::Context,
    pub(super) take: B::Take,
    pub(super) charge: u64,
    pub(super) observation: BackendObservation<B::Quality>,
    pub(super) observation_failure: Option<OperationDiagnostic>,
    pub(super) version: QualityVersion,
    pub(super) quality_ack: Option<QualityVersion>,
    pub(super) attempt: AttemptCapability,
    pub(super) draft: Option<<B::Context as RecordingContext>::Draft>,
    pub(super) prepared: Option<PreparedOperation>,
    pub(super) prepared_quality: Option<QualityVersion>,
    pub(super) result: Option<OperationResult>,
    pub(super) result_ack: bool,
    pub(super) transition: Option<ResultBinding>,
    pub(super) projection: Option<<B::Context as RecordingContext>::Projection>,
    pub(super) tempo_differs: bool,
    pub(super) admission_refused: bool,
    pub(super) scheduling_failure: Option<CoordinatorError>,
}
pub(super) struct Slot<B: CaptureBackend> {
    pub(super) generation: u64,
    pub(super) row: Option<Row<B>>,
    pub(super) disposed: Option<DisposalIdentity>,
}

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    pub(super) fn slot_index(&self, capture: &CaptureCapability) -> Result<usize, RecordingError> {
        if !Arc::ptr_eq(&self.owner, &capture.owner) {
            return Err(RecordingError::Expired);
        }
        self.slots
            .iter()
            .position(|slot| slot.generation == capture.generation)
            .ok_or(RecordingError::Expired)
    }
    pub(super) fn index(&self, capture: &CaptureCapability) -> Result<usize, RecordingError> {
        let index = self.slot_index(capture)?;
        self.row(index)?;
        Ok(index)
    }
    pub(super) fn row(&self, index: usize) -> Result<&Row<B>, RecordingError> {
        self.slots
            .get(index)
            .and_then(|slot| slot.row.as_ref())
            .ok_or(RecordingError::Expired)
    }
    pub(super) fn row_mut(&mut self, index: usize) -> Result<&mut Row<B>, RecordingError> {
        self.slots
            .get_mut(index)
            .and_then(|slot| slot.row.as_mut())
            .ok_or(RecordingError::Expired)
    }
    pub(super) fn refresh(&mut self, index: usize) -> Result<(), RecordingError> {
        let take = self.row(index)?.take;
        match self.backend.observe(take) {
            Ok(observation) => {
                let row = self.row_mut(index)?;
                row.observation_failure = None;
                refresh(row, observation);
                Ok(())
            }
            Err(error) => {
                self.row_mut(index)?.observation_failure =
                    Some(commit::recording_diagnostic(&error.into()));
                Err(RecordingError::ObservationUnavailable)
            }
        }
    }
    pub(super) fn refresh_for_reply(&mut self, index: usize) -> Result<(), RecordingError> {
        match self.refresh(index) {
            Ok(()) | Err(RecordingError::ObservationUnavailable) => Ok(()),
            Err(error) => Err(error),
        }
    }
}
fn refresh<B: CaptureBackend>(row: &mut Row<B>, observation: BackendObservation<B::Quality>) {
    if row.observation.state != observation.state
        || row.observation.quality != observation.quality
        || row.observation.saturated != observation.saturated
    {
        row.quality_ack = None;
        if let Some(next) = row.version.ordinal.checked_add(1) {
            row.version.ordinal = next;
        } else {
            row.version.saturated = true;
        }
    }
    row.observation = observation;
}
pub(super) fn quality<B: CaptureBackend>(row: &Row<B>) -> CurrentQuality<B::Quality> {
    CurrentQuality {
        version: row.version,
        observation: row.observation,
    }
}
pub(super) fn status<B: CaptureBackend>(row: &Row<B>) -> RetainedStatus {
    if row.result.is_some() {
        RetainedStatus::Finished
    } else if row.prepared.is_some() {
        RetainedStatus::Prepared
    } else {
        RetainedStatus::Unattempted
    }
}
pub(super) fn validate_attempt<B: CaptureBackend>(
    row: &Row<B>,
    draft: &<B::Context as RecordingContext>::Draft,
    first: bool,
) -> Result<(), RecordingError> {
    let base = B::Context::draft_base(draft);
    if !row.arm.base().shares_lifetime(base) {
        return Err(RecordingError::Intent(
            "attempt base belongs to another actual open lifetime",
        ));
    }
    row.arm.validate_draft(draft, first)?;
    if base.document().data().transport != row.arm.base().document().data().transport
        && !B::Context::acknowledges_original_tempo(draft)
    {
        return Err(RecordingError::Intent(
            "CaptureTempoDiffersFromBase requires explicit original-map acknowledgement",
        ));
    }
    B::Context::validate_recovery(draft)
}

pub(super) fn draft_pins<B: CaptureBackend>(
    row: &Row<B>,
    draft: &<B::Context as RecordingContext>::Draft,
    limit: RecordingBytes,
) -> Result<(), RecordingError> {
    let mut pins = row
        .arm
        .arm_retained_bytes()?
        .as_u64()
        .checked_add(B::Context::draft_retained_bytes(draft)?.as_u64())
        .ok_or(RecordingError::Capacity(
            "arm and draft retention arithmetic",
        ))?;
    if let Some(old) = &row.draft {
        pins = pins
            .checked_add(B::Context::draft_retained_bytes(old)?.as_u64())
            .ok_or(RecordingError::Capacity("successor retention arithmetic"))?;
    }
    if pins > limit.as_u64() {
        return Err(RecordingError::Capacity(
            "retained arm/old/new attempt snapshots and metadata",
        ));
    }
    Ok(())
}

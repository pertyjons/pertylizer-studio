//! Application-wide resource limits.
use super::*;
use perty_project::authoring::recording::{
    CaptureRowCount, RecordedNoteCount, RecordingBytes, RecordingLimits,
};

pub(super) fn snapshot_budget() -> Result<HistoryByteCount, Error> {
    let format = perty_project::format::FormatReadLimits::DEFAULT;
    Ok(HistoryByteCount::new(
        format.total_decoded_bytes.get() + 8 * u64::try_from(format.json.bytes.get())?,
    ))
}

pub(crate) fn application_limits() -> Result<ApplicationLimits, Error> {
    let format = perty_project::format::FormatReadLimits::DEFAULT;
    let envelope_bytes = u64::try_from(format.json.bytes.get())?;
    let snapshot_budget = snapshot_budget()?.as_u64();
    Ok(ApplicationLimits {
        operations: OperationCount::new(OPERATIONS),
        document_bytes: DocumentByteCount::new(format.json.bytes.get()),
        history_units: HistoryUnitCount::new(RETAINED_HISTORY + 1),
        history_bytes: HistoryByteCount::new(6 * snapshot_budget),
        restoration_bytes: HistoryByteCount::new(snapshot_budget),
        retained_asset_bytes: RetainedAssetByteCount::new(format.total_decoded_bytes.get()),
        preparation_bytes: PreparationByteCount::new(4 * envelope_bytes),
        copy_entities: CopyEntityCount::new(0),
        copy_choices: CopyChoiceCount::new(0),
    })
}

/// Bounds one recorded take, its preview and its commit. A key held from the first
/// pass reserves a note in every later pass, so the note count covers full chords.
/// Pins and preparation copy whole snapshots, like the application limits above.
pub(crate) fn recording_limits() -> Result<RecordingLimits, Error> {
    let snapshot = snapshot_budget()?.as_u64();
    let projection = 4 << 20;
    let receipt = 4 << 20;
    let pinned = 4 * snapshot;
    let preparation = 4 * snapshot;
    // The rest pays for the take itself and the bookkeeping around it.
    let total = pinned + preparation + projection + receipt + (32 << 20);
    Ok(RecordingLimits {
        rows: CaptureRowCount::new(1),
        total_bytes: RecordingBytes::new(total),
        projection_notes: RecordedNoteCount::new(2048),
        projection_bytes: RecordingBytes::new(projection),
        receipt_bytes: RecordingBytes::new(receipt),
        pinned_bytes: RecordingBytes::new(pinned),
        preparation_bytes: RecordingBytes::new(preparation),
    })
}

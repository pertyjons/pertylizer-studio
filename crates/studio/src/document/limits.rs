//! Application-wide resource limits.
use super::*;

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

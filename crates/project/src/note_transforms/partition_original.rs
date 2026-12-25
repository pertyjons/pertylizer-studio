//! Frozen partition loop from 71504df5; caller/signature/return and error-wrapper adaptation only.
use super::*;
pub(super) fn prepare(
    sources: &PreparedNoteSources,
    ledger: &mut Ledger<'_>,
) -> Result<BTreeMap<NoteId, Vec<NoteSourceRecord>>, NoteTransformError> {
    let mut by_note: BTreeMap<NoteId, Vec<NoteSourceRecord>> = BTreeMap::new();
    for note in sources.ornamented() {
        ledger.charge(None)?;
        let NoteOrigin::Authored(id) = note.occurrence().origin() else {
            return Err(NoteTransformError::Placement);
        };
        by_note.entry(id).or_default().push(note.clone());
    }
    Ok(by_note)
}

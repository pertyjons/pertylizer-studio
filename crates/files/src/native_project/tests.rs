use super::*;
use crate::native_test_support::sample_fixture;
use perty_project::{
    archive,
    authoring::{operations::*, revision::OpenInstanceCount},
    format::{ByteLength, FormatReadLimits},
};
use std::{fs, io::Cursor, path::Path};

#[cfg(unix)]
mod guarded;
mod opening;
mod packages;
mod paths;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod process_exit;
#[cfg(unix)]
mod publication;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod recovery;
mod saving;

fn limits() -> NativeFileLimits {
    NativeFileLimits {
        archive: ArchiveLimits::DEFAULT,
        application: ApplicationLimits {
            operations: OperationCount::new(8),
            document_bytes: DocumentByteCount::new(1_000_000),
            history_units: HistoryUnitCount::new(8),
            history_bytes: HistoryByteCount::new(128 * 1024 * 1024),
            restoration_bytes: HistoryByteCount::new(128 * 1024 * 1024),
            retained_asset_bytes: RetainedAssetByteCount::new(32 * 1024 * 1024),
            preparation_bytes: PreparationByteCount::new(128 * 1024 * 1024),
        },
        saves: SaveLimits {
            sessions: SaveSessionCount::new(4),
            queued_per_session: SaveQueueCount::new(1),
            recovery_slots: RecoverySlotCount::new(0),
            recovery_inspections: RecoverySlotCount::new(0),
        },
        instances: OpenInstanceCount::new(32),
    }
}
fn recovery_root(dir: &tempfile::TempDir) -> NativeRecoveryRoot {
    NativeRecoveryRoot::new(dir.path().join("native-recovery")).unwrap()
}
fn path(path: &Path) -> SavePath {
    SavePath::try_from(path.to_path_buf()).unwrap()
}
fn seed(path: &Path) {
    let (candidate, assets) = sample_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let mut output = Cursor::new(Vec::new());
    archive::encode(
        &mut output,
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        ArchiveLimits::DEFAULT,
    )
    .unwrap();
    fs::write(path, output.into_inner()).unwrap();
}
#[cfg(any(unix, windows))]
fn replace_pitch(
    pattern: &perty_project::patterns::Pattern,
    pitch: perty_core::MidiNote,
) -> perty_project::authoring::operations::ProjectOperation {
    let id = pattern.note_order[0];
    let note = pattern.notes.iter().find(|note| note.id == id).unwrap();
    let mut draft = perty_project::authoring::operations::NoteDraft::from(note);
    draft.pitch = pitch;
    perty_project::authoring::operations::ProjectOperation::Musical(
        perty_project::authoring::operations::MusicalEdit::ReplaceNote {
            pattern: perty_project::authoring::operations::PatternTarget::Existing(pattern.id),
            note: id,
            draft,
        },
    )
}

#[cfg(any(unix, windows))]
fn edit_pitch(service: &mut NativeProjectFiles, id: &NativeDocumentId) -> ExpectedRevision {
    let snapshot = service.snapshot(id).unwrap();
    let pattern = &snapshot.document().data().patterns[0];
    let expected = snapshot.revision().expected();
    let result = service
        .edit(
            id,
            expected,
            AtomicEdit::single(replace_pitch(
                pattern,
                perty_core::MidiNote::new(61).unwrap(),
            )),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    expected
}

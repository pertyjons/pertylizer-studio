use super::*;
use crate::native_test_support::sample_fixture;
use perty_project::{
    archive,
    authoring::{
        copy::{CopyChoiceCount, CopyEntityCount},
        operations::*,
        revision::OpenInstanceCount,
    },
    format::{ByteLength, FormatReadLimits},
    snapshot_storage::SnapshotStorageBytes,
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
            copy_entities: CopyEntityCount::new(4096),
            copy_choices: CopyChoiceCount::new(4096),
        },
        saves: SaveLimits {
            sessions: SaveSessionCount::new(4),
            queued_per_session: SaveQueueCount::new(1),
            recovery_slots: RecoverySlotCount::new(0),
            recovery_inspections: RecoverySlotCount::new(0),
            storage: SnapshotStorageBytes::new(128 * 1024 * 1024),
            capture_storage: SnapshotStorageBytes::new(128 * 1024 * 1024),
            receipt_storage: SnapshotStorageBytes::new(1_000_000),
        },
        opens: FileOpenLimits {
            instances: OpenInstanceCount::new(32),
            pending: PendingProjectOpenCount::new(0),
            captured_namespaces: CapturedNamespaceCount::new(4),
        },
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
fn edit_pitch(service: &mut NativeProjectFiles, id: &NativeDocumentId) -> ExpectedRevision {
    let snapshot = service.snapshot(id).unwrap();
    let pattern = &snapshot.document().data().patterns[0];
    let expected = snapshot.revision().expected();
    let result = service
        .edit(
            id,
            expected,
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.note_order[0],
                pitch: perty_core::MidiNote::new(61).unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    expected
}

#[cfg(any(unix, windows))]
mod loop_recording;

use super::*;
use crate::{
    assets::CanonicalAssets,
    authoring::{
        operations::{
            ApplicationCore, AtomicEdit, HistoryDirection, HistoryUnitCount, OperationEffect,
            ProjectOperation,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    document::ProjectCandidate,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf};

mod allocation;
mod cleanup;
mod lifecycle;
mod manual;
mod recovery;
use recovery::*;

#[derive(Debug, thiserror::Error)]
enum TestError {
    #[error("injected I/O failure")]
    Injected,
    #[error("invalid or missing test payload")]
    Payload,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TestHead(u64);
#[derive(Default)]
struct MemoryBackend {
    recovery_policy: RecoveryPolicy,
    heads: BTreeMap<PathBuf, TestHead>,
    last_head: u64,
    allocated_seeds: Vec<RecoveryLineSeed>,
    recovery_calls: usize,
    files: BTreeMap<PathBuf, Vec<u8>>,
    assets: BTreeMap<PathBuf, CanonicalAssets>,
    publications: BTreeMap<PathBuf, crate::format::PublicationId>,
    recovery_originals: BTreeMap<PathBuf, Option<PathBuf>>,
    aliases: BTreeMap<PathBuf, PathBuf>,
    fail_write: bool,
    fail_durability: bool,
    fail_cleanup: bool,
    uncertain_write: bool,
    uncertain_cleanup: bool,
    pending_cleanup: bool,
    pending_write_cleanup: bool,
    fail_probe: bool,
    normalize: bool,
    offered: Option<PathBuf>,
    offered_kind: Option<RecoveryOfferKind>,
    writes: Vec<(PathBuf, ProjectRevision, HistoryStateId)>,
    retired: Vec<PathBuf>,
}
impl MemoryBackend {
    fn historical_line(&mut self, original: Option<&SavePath>) -> Result<RecoverySlot, TestError> {
        self.recovery_calls += 1;
        assert_eq!(self.recovery_policy, RecoveryPolicy::Enabled);
        let name = original.map_or_else(
            || "untitled".to_owned(),
            |p| {
                Sha256::digest(p.as_path().as_os_str().as_encoded_bytes())
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect()
            },
        );
        Ok(RecoverySlot::new(path(&format!("recovery/{name}"))))
    }
    fn key(&self, path: &std::path::Path) -> PathBuf {
        self.aliases
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.to_path_buf())
    }
    fn seed(&mut self, path: &SavePath, application: &ApplicationService<()>) {
        self.assets.insert(
            path.as_path().into(),
            application.read().snapshot().assets().clone(),
        );
        self.last_head += 1;
        self.heads
            .insert(path.as_path().into(), TestHead(self.last_head));
        self.files.insert(
            path.as_path().to_path_buf(),
            serde_json::to_vec(application.read().snapshot().document()).unwrap(),
        );
    }
    fn decode(&self, path: &std::path::Path) -> Result<LoadedProject, TestError> {
        let candidate: ProjectCandidate =
            serde_json::from_slice(self.files.get(path).ok_or(TestError::Payload)?)
                .map_err(|_| TestError::Payload)?;
        let loaded = LoadedProject::new(
            candidate,
            self.assets.get(path).cloned().unwrap_or_default(),
        )
        .map_err(|_| TestError::Payload)?;
        Ok(match self.publications.get(path) {
            Some(publication) => loaded.with_publication(*publication),
            None => loaded,
        })
    }
}
impl SaveBackend for MemoryBackend {
    fn recovery_policy(&self) -> RecoveryPolicy {
        self.recovery_policy
    }
    type Error = TestError;
    type RecoveryLine = RecoverySlot;
    type RecoveryHead = TestHead;
    fn admit_project_path(&mut self, destination: &SavePath) -> Result<(), TestError> {
        if destination
            .as_path()
            .starts_with(path("recovery").as_path())
        {
            Err(TestError::Payload)
        } else {
            Ok(())
        }
    }
    fn offered_recovery(
        &mut self,
    ) -> Result<Option<BackendRecoveryOffer<RecoverySlot, TestHead>>, TestError> {
        self.recovery_calls += 1;
        assert_eq!(self.recovery_policy, RecoveryPolicy::Enabled);
        let Some(path) = self.offered.take() else {
            return Ok(None);
        };
        if !self.files.contains_key(&path) {
            return Err(TestError::Payload);
        }
        // This virtual backend seeds prior-process files directly in tests;
        // issuing its first observation is not native durable-format evidence.
        let head = if let Some(head) = self.heads.get(&path) {
            *head
        } else {
            self.last_head += 1;
            let head = TestHead(self.last_head);
            self.heads.insert(path.clone(), head);
            head
        };
        Ok(Some(BackendRecoveryOffer {
            line: RecoverySlot::new(SavePath::try_from(path).map_err(|_| TestError::Payload)?),
            head,
            kind: self
                .offered_kind
                .take()
                .unwrap_or(RecoveryOfferKind::Ordinary),
        }))
    }
    fn load_project(&mut self, path: &SavePath) -> Result<LoadedProject, TestError> {
        self.decode(path.as_path())
    }
    fn load_recovery(
        &mut self,
        slot: &RecoverySlot,
        head: &TestHead,
        mode: RecoveryOpenMode,
    ) -> Result<RecoveryRead<TestError>, TestError> {
        self.recovery_calls += 1;
        assert_eq!(self.recovery_policy, RecoveryPolicy::Enabled);
        if self.heads.get(slot.as_path()) != Some(head) {
            return Ok(RecoveryRead::Inspection(TestError::Payload));
        }
        let connection = if mode == RecoveryOpenMode::Reconnect {
            match self
                .recovery_originals
                .get(slot.as_path())
                .and_then(Option::as_ref)
            {
                Some(original) => match self.publications.get(original) {
                    Some(publication) => RecoveryConnection::Manual {
                        path: SavePath::try_from(original.clone())
                            .map_err(|_| TestError::Payload)?,
                        publication: *publication,
                    },
                    None => return Ok(RecoveryRead::Inspection(TestError::Payload)),
                },
                None => RecoveryConnection::Untitled,
            }
        } else {
            RecoveryConnection::Untitled
        };
        Ok(RecoveryRead::Ready {
            project: Box::new(self.decode(slot.as_path())?),
            connection,
        })
    }
    fn normalize_destination(
        &mut self,
        _: &CanonicalCapture,
        requested: &SavePath,
    ) -> Result<SavePath, TestError> {
        let mut path = requested.as_path().to_path_buf();
        if self.normalize {
            path.set_extension("test-project");
        }
        SavePath::try_from(path).map_err(|_| TestError::Payload)
    }
    fn same_destination(&mut self, a: &SavePath, b: &SavePath) -> Result<bool, TestError> {
        Ok(self.key(a.as_path()) == self.key(b.as_path()))
    }
    fn write_project(
        &mut self,
        path: &SavePath,
        capture: &CanonicalCapture,
        _witness: DestinationWitness,
    ) -> Result<ProjectWriteOutcome<TestError>, TestError> {
        if self.fail_write {
            return Err(TestError::Injected);
        }
        self.assets
            .insert(path.as_path().into(), capture.snapshot().assets().clone());
        self.files.insert(
            path.as_path().to_path_buf(),
            serde_json::to_vec(capture.snapshot().document()).unwrap(),
        );
        self.writes.push((
            path.as_path().to_path_buf(),
            capture.snapshot().revision(),
            capture.history_state(),
        ));
        Ok(if self.fail_durability {
            ProjectWriteOutcome::ReplacedWithoutDurability {
                publication: None,
                source: TestError::Injected,
            }
        } else {
            ProjectWriteOutcome::Durable { publication: None }
        })
    }
    fn new_recovery_line(&mut self, seed: RecoveryLineSeed) -> Result<RecoverySlot, TestError> {
        self.recovery_calls += 1;
        assert_eq!(self.recovery_policy, RecoveryPolicy::Enabled);
        self.allocated_seeds.push(seed);
        if self.fail_probe {
            return Err(TestError::Injected);
        }
        Ok(RecoverySlot::new(path(&format!("recovery/line-{}", seed))))
    }
    fn write_recovery(
        &mut self,
        slot: &RecoverySlot,
        head: Option<&TestHead>,
        original: Option<&SavePath>,
        _base: Option<crate::format::PublicationId>,
        capture: &CanonicalCapture,
    ) -> Result<RecoveryMutation<TestHead, TestError>, TestError> {
        self.recovery_calls += 1;
        assert_eq!(self.recovery_policy, RecoveryPolicy::Enabled);
        if self.heads.get(slot.as_path()) != head {
            return Err(TestError::Payload);
        }
        if self.fail_write {
            return Err(TestError::Injected);
        }
        self.recovery_originals.insert(
            slot.as_path().to_path_buf(),
            original.map(|p| p.as_path().to_path_buf()),
        );
        self.assets
            .insert(slot.as_path().into(), capture.snapshot().assets().clone());
        self.files.insert(
            slot.as_path().to_path_buf(),
            serde_json::to_vec(capture.snapshot().document()).unwrap(),
        );
        self.writes.push((
            slot.as_path().to_path_buf(),
            capture.snapshot().revision(),
            capture.history_state(),
        ));
        self.last_head += 1;
        let next = TestHead(self.last_head);
        self.heads.insert(slot.as_path().into(), next);
        Ok(if self.uncertain_write {
            RecoveryMutation::Uncertain {
                head: next,
                error: TestError::Injected,
            }
        } else if self.pending_write_cleanup {
            RecoveryMutation::CleanupPending {
                head: next,
                error: TestError::Injected,
            }
        } else {
            RecoveryMutation::Durable(next)
        })
    }
    fn retire_recovery(
        &mut self,
        slot: &RecoverySlot,
        head: &TestHead,
    ) -> Result<RecoveryMutation<TestHead, TestError>, TestError> {
        self.recovery_calls += 1;
        assert_eq!(self.recovery_policy, RecoveryPolicy::Enabled);
        if self.heads.get(slot.as_path()) != Some(head) {
            return Err(TestError::Payload);
        }
        self.retired.push(slot.as_path().to_path_buf());
        if self.fail_cleanup {
            return Err(TestError::Injected);
        }
        self.last_head += 1;
        let retired = TestHead(self.last_head);
        self.heads.insert(slot.as_path().into(), retired);
        if self.uncertain_cleanup {
            return Ok(RecoveryMutation::Uncertain {
                head: retired,
                error: TestError::Injected,
            });
        }
        self.files.remove(slot.as_path());
        self.assets.remove(slot.as_path());
        if self.pending_cleanup {
            return Ok(RecoveryMutation::CleanupPending {
                head: retired,
                error: TestError::Injected,
            });
        }
        Ok(RecoveryMutation::Durable(retired))
    }
}
fn session_line(host: &SaveHost<MemoryBackend>, id: &SaveSessionId) -> RecoverySlot {
    let row = host
        .recovery
        .iter()
        .flatten()
        .find(|row| row.owner == Some(id.ordinal))
        .unwrap();
    RecoverySlot::new(SavePath::try_from(row.line.as_path().to_path_buf()).unwrap())
}
fn path(name: &str) -> SavePath {
    SavePath::try_from(
        std::env::current_dir()
            .unwrap()
            .join("__save_test")
            .join(name),
    )
    .unwrap()
}
fn limits() -> SaveLimits {
    SaveLimits {
        sessions: SaveSessionCount::new(4),
        queued_per_session: SaveQueueCount::new(8),
        recovery_slots: RecoverySlotCount::new(8),
        recovery_inspections: RecoverySlotCount::new(8),
        storage: SnapshotStorageBytes::new(512 * 1024 * 1024),
        capture_storage: SnapshotStorageBytes::new(256 * 1024 * 1024),
        receipt_storage: SnapshotStorageBytes::new(1_000_000),
    }
}
fn application_limits() -> crate::authoring::operations::ApplicationLimits {
    use crate::authoring::{
        copy::{CopyChoiceCount, CopyEntityCount},
        operations::*,
    };
    ApplicationLimits {
        operations: OperationCount::new(8),
        document_bytes: DocumentByteCount::new(1_000_000),
        history_units: HistoryUnitCount::new(8),
        history_bytes: HistoryByteCount::new(1 << 30),
        restoration_bytes: HistoryByteCount::new(1 << 30),
        retained_asset_bytes: RetainedAssetByteCount::new(32 * 1024 * 1024),
        preparation_bytes: PreparationByteCount::new(128 * 1024 * 1024),
        copy_entities: CopyEntityCount::new(4096),
        copy_choices: CopyChoiceCount::new(4096),
    }
}
fn application() -> ApplicationService<()> {
    ApplicationService::new(crate::authoring::operations::tests::core())
}
fn host() -> SaveHost<MemoryBackend> {
    SaveHost::new(MemoryBackend::default(), limits()).unwrap()
}
fn pitch(application: &mut ApplicationService<()>, value: u8) {
    let snapshot = application.read().snapshot().clone();
    let p = &snapshot.document().data().patterns[0];
    let result = application
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: p.id,
                note: p.note_order[0],
                pitch: perty_core::MidiNote::new(value).unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
}
fn travel(application: &mut ApplicationService<()>, direction: HistoryDirection) {
    let prepared = application
        .prepare_history(
            application.read().snapshot().revision().expected(),
            direction,
        )
        .unwrap();
    let super::super::application::ApplicationReservation::Ready(reserved) =
        application.reserve(prepared)
    else {
        panic!("history ready")
    };
    assert_eq!(
        reserved.publish().schedule().operation().effect(),
        OperationEffect::Complete
    );
}
fn request(
    host: &mut SaveHost<MemoryBackend>,
    session: &SaveSessionId,
    application: &ApplicationService<()>,
    intent: SaveIntent,
) -> SaveRequestId {
    host.request(
        session,
        application,
        application.read().snapshot().revision().expected(),
        intent,
    )
    .unwrap()
}
fn publish(
    host: &mut SaveHost<MemoryBackend>,
    session: &SaveSessionId,
) -> SavePublication<TestError> {
    host.publish_next(session).unwrap().unwrap()
}
fn initial_save(
    host: &mut SaveHost<MemoryBackend>,
    session: &SaveSessionId,
    application: &ApplicationService<()>,
    target: &str,
) {
    let _id = request(host, session, application, SaveIntent::SaveAs(path(target)));
    let result = publish(host, session);
    assert_eq!(result.kind, SavePublicationKind::Manual);
    assert_eq!(
        host.observe(session, application).unwrap().dirty,
        DirtyState::Clean
    );
}

#[cfg(test)]
mod file_root;

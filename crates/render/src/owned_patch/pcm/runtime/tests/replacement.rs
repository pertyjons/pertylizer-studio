//! Actual native retirement and successor activation around the file-state cut.
use super::*;
use perty_project::{authoring::save::*, snapshot_storage::SnapshotStorageBytes};
use std::result::Result;

#[derive(Debug, thiserror::Error)]
#[error("fixture I/O is unavailable")]
pub(crate) struct FileFailure;

pub(crate) struct FileBackend {
    fail_cleanup: bool,
    native: Option<(SavePath, Vec<u8>, perty_project::assets::CanonicalAssets)>,
    native_copy: Option<SavePath>,
}
#[allow(dead_code)]
impl FileBackend {
    pub(crate) fn with_native(
        path: SavePath,
        candidate: perty_project::document::ProjectCandidate,
        assets: perty_project::assets::CanonicalAssets,
    ) -> Self {
        Self {
            fail_cleanup: false,
            native: Some((path, serde_json::to_vec(&candidate).unwrap(), assets)),
            native_copy: None,
        }
    }
    pub(crate) fn with_copy(mut self, path: SavePath) -> Self {
        self.native_copy = Some(path);
        self
    }
}
impl SaveBackend for FileBackend {
    type Error = FileFailure;
    type RecoveryLine = RecoverySlot;
    type RecoveryHead = ();
    fn admit_project_path(&mut self, _: &SavePath) -> Result<(), FileFailure> {
        Ok(())
    }
    fn offered_recovery(
        &mut self,
    ) -> Result<Option<BackendRecoveryOffer<RecoverySlot, ()>>, FileFailure> {
        Ok(None)
    }
    fn load_project(&mut self, path: &SavePath) -> Result<LoadedProject, FileFailure> {
        let (source, bytes, assets) = self.native.as_ref().ok_or(FileFailure)?;
        if source.as_path() != path.as_path()
            && !self
                .native_copy
                .as_ref()
                .is_some_and(|copy| copy.as_path() == path.as_path())
        {
            return Err(FileFailure);
        }
        let candidate = serde_json::from_slice(bytes).map_err(|_| FileFailure)?;
        // Distinct virtual files carry distinct observed manual witnesses.
        let publication = perty_project::format::PublicationId::from(
            [if source.as_path() == path.as_path() {
                7
            } else {
                8
            }; 32],
        );
        LoadedProject::new(candidate, assets.clone())
            .map(|loaded| loaded.with_publication(publication))
            .map_err(|_| FileFailure)
    }
    fn load_recovery(
        &mut self,
        _: &RecoverySlot,
        _: &(),
        _: RecoveryOpenMode,
    ) -> Result<RecoveryRead<FileFailure>, FileFailure> {
        Err(FileFailure)
    }
    fn normalize_destination(
        &mut self,
        _: &CanonicalCapture,
        path: &SavePath,
    ) -> Result<SavePath, FileFailure> {
        SavePath::try_from(path.as_path().to_path_buf()).map_err(|_| FileFailure)
    }
    fn same_destination(&mut self, left: &SavePath, right: &SavePath) -> Result<bool, FileFailure> {
        Ok(left.as_path() == right.as_path())
    }
    fn write_project(
        &mut self,
        _: &SavePath,
        _: &CanonicalCapture,
        _witness: perty_project::authoring::save::DestinationWitness,
    ) -> Result<ProjectWriteOutcome<FileFailure>, FileFailure> {
        Err(FileFailure)
    }
    fn new_recovery_line(
        &mut self,
        seed: perty_project::authoring::save::RecoveryLineSeed,
    ) -> Result<RecoverySlot, FileFailure> {
        Ok(RecoverySlot::new(
            SavePath::try_from(
                std::env::current_dir()
                    .unwrap()
                    .join(format!("__managed_open_fixture/{seed}.ptz.zip")),
            )
            .unwrap(),
        ))
    }
    fn write_recovery(
        &mut self,
        _: &RecoverySlot,
        _: Option<&()>,
        _: Option<&SavePath>,
        _: Option<perty_project::format::PublicationId>,
        _: &CanonicalCapture,
    ) -> Result<RecoveryMutation<(), FileFailure>, FileFailure> {
        Ok(RecoveryMutation::Durable(()))
    }
    fn retire_recovery(
        &mut self,
        _: &RecoverySlot,
        _: &(),
    ) -> Result<RecoveryMutation<(), FileFailure>, FileFailure> {
        // A backend is allowed to allocate during post-commit cleanup. If this
        // callback leaks into the publication cut, its allocation test must fail.
        let scratch = std::hint::black_box(vec![0_u8; 64]);
        drop(scratch);
        if self.fail_cleanup {
            Err(FileFailure)
        } else {
            Ok(RecoveryMutation::Durable(()))
        }
    }
}
pub(crate) fn file_host(fail_cleanup: bool) -> SaveHost<FileBackend> {
    SaveHost::new(
        FileBackend {
            fail_cleanup,
            native: None,
            native_copy: None,
        },
        SaveLimits {
            sessions: SaveSessionCount::new(2),
            queued_per_session: SaveQueueCount::new(2),
            recovery_slots: RecoverySlotCount::new(2),
            recovery_inspections: RecoverySlotCount::new(2),
            storage: SnapshotStorageBytes::new(32_000_000),
            capture_storage: SnapshotStorageBytes::new(16_000_000),
            receipt_storage: SnapshotStorageBytes::new(1_000_000),
        },
    )
    .unwrap()
}
pub(crate) fn prepare_owner(
    storage: RuntimeStorage,
    rendered: bool,
) -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    let mut owner = owner(service(), storage, MixPolicy::FloatHeadroom);
    assert!(matches!(
        owner.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(owner.prepare_runtime_activation().unwrap());
    if rendered {
        let mut output = [0.0; 512];
        owner
            .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(matches!(
            owner.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
    }
    owner
}
pub(crate) fn intent(
    owner: &RecordingOwner<ManagedNativeProgram, NativeBackend>,
) -> ManagedReplacementIntent {
    ManagedReplacementIntent {
        expected: owner.read().snapshot().revision().expected(),
        history: owner.application().history_state().unwrap(),
        close: CloseDisposition::Discard,
    }
}
pub(crate) fn close_owner(mut owner: RecordingOwner<ManagedNativeProgram, NativeBackend>) {
    if !owner.read().runtime().is_ended() && !owner.runtime_backend_status().ending {
        owner.request_runtime_end().unwrap();
    }
    for _ in 0..16 {
        let reply = owner.collect_runtime().unwrap();
        assert!(!matches!(reply.end, RuntimeEndProgress::Refused(_)));
        assert!(matches!(
            reply.activation,
            RuntimeCollectionStatus::Pending
                | RuntimeCollectionStatus::Refused
                | RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
        if owner.read().runtime().is_ended() {
            break;
        }
        let mut output = [0.0; 512];
        let rendered = owner
            .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap());
        assert!(matches!(
            rendered,
            Ok(()) | Err(NativeRenderError::Inactive)
        ));
        if rendered.is_err() {
            assert!(output.iter().all(|sample| *sample == 0.0));
        }
    }
    assert!(matches!(owner.close(), RecordingClose::Closed { .. }));
}

#[test]
fn managed_replacement_ends_actual_old_family_before_allocation_free_commit_and_new_activation() {
    for fail_cleanup in [false, true] {
        let old_storage = ledger(u64::MAX);
        let new_storage = ledger(u64::MAX);
        let incumbent = prepare_owner(old_storage.clone(), true);
        let successor = prepare_owner(new_storage.clone(), false);
        let old_instance = incumbent.read().snapshot().revision().instance();
        let new_revision = successor.read().snapshot().revision();
        let new_identity = successor.read().runtime().owner_identity().clone();
        assert_ne!(incumbent.read().runtime().owner_identity(), &new_identity);
        let intent = intent(&incumbent);
        let mut files = file_host(fail_cleanup);
        let session = files.register_new(incumbent.application()).unwrap();
        if fail_cleanup {
            let _request = files
                .request(
                    &session,
                    incumbent.application(),
                    incumbent.read().snapshot().revision().expected(),
                    SaveIntent::Autosave,
                )
                .unwrap();
            let _capture = files.publish_next(&session).unwrap().unwrap();
        }
        let guard = files
            .prepare_managed_replacement(&session, incumbent, successor, intent)
            .unwrap();
        let ManagedReplacementProgress::Pending {
            prepared: mut guard,
            reason,
        } = guard.try_finish()
        else {
            panic!("unretired owner must remain pending");
        };
        assert!(matches!(reason, RecordingError::Unresolved));
        guard.request_runtime_end().unwrap();
        for _ in 0..16 {
            let reply = guard.collect_runtime().unwrap();
            assert!(!matches!(reply.end, RuntimeEndProgress::Refused(_)));
            assert!(matches!(
                reply.activation,
                RuntimeCollectionStatus::Pending
                    | RuntimeCollectionStatus::Refused
                    | RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
            ));
            if guard.read().runtime().is_ended() {
                break;
            }
            let mut output = [0.0; 512];
            guard
                .render_incumbent(
                    AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
        }
        assert!(guard.read().runtime().is_ended());
        assert!(old_storage.snapshot().programs_released());
        assert!(!new_storage.snapshot().programs_released());
        let ManagedReplacementProgress::Ready(ready) = guard.try_finish() else {
            panic!("actual managed release must permit commit");
        };
        let mut committed = None;
        let allocation = allocation_counter::measure(|| {
            committed = Some(ready.commit());
        });
        assert_eq!(allocation.count_total, 0);
        let mut result = committed.unwrap();
        assert_ne!(
            result.current.read().snapshot().revision().instance(),
            old_instance
        );
        assert_eq!(result.current.read().snapshot().revision(), new_revision);
        assert!(result.current.history().is_empty());
        assert!(result.current.read().runtime().audible().is_none());
        assert!(files.active_path(&result.session).unwrap().is_none());
        assert_eq!(
            files
                .observe(&result.session, result.current.application())
                .unwrap()
                .saved_marker_validity,
            SavedMarkerValidity::NoMarker
        );
        assert!(matches!(
            files.observe(&session, &result.retired_application),
            Err(SaveError::ExpiredSession)
        ));
        assert_eq!(
            result
                .closed
                .cleanup
                .iter()
                .filter(|row| matches!(row, RecoveryCleanup::Deferred(_)))
                .count(),
            usize::from(fail_cleanup)
        );
        assert!(
            !result
                .closed
                .cleanup
                .iter()
                .any(|row| matches!(row, RecoveryCleanup::Failed { .. }))
        );
        for row in &result.closed.cleanup {
            if let RecoveryCleanup::Deferred(id) = row {
                assert!(matches!(
                    files.retry_cleanup(id).unwrap(),
                    RecoveryCleanup::Failed { .. }
                ));
            }
        }
        let mut output = [0.0; 512];
        result
            .current
            .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
        assert!(matches!(
            result.current.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
        assert_eq!(
            result.current.read().runtime().audible(),
            Some(new_revision)
        );
        assert_eq!(
            result.current.read().runtime().owner_identity(),
            &new_identity
        );
        close_owner(result.current);
    }
}

#[test]
fn managed_replacement_abort_keeps_old_audio_and_retains_never_rendered_successor_for_real_cancel()
{
    let old_storage = ledger(u64::MAX);
    let new_storage = ledger(u64::MAX);
    let incumbent = prepare_owner(old_storage.clone(), true);
    let successor = prepare_owner(new_storage.clone(), false);
    let old_revision = incumbent.read().snapshot().revision();
    let intent = intent(&incumbent);
    let mut files = file_host(false);
    let session = files.register_new(incumbent.application()).unwrap();
    let owners = files
        .prepare_managed_replacement(&session, incumbent, successor, intent)
        .unwrap()
        .abort();
    assert_eq!(
        owners.incumbent.read().runtime().audible(),
        Some(old_revision)
    );
    assert!(!owners.incumbent.read().runtime().is_ended());
    assert!(!old_storage.snapshot().programs_released());
    assert!(!new_storage.snapshot().programs_released());
    assert_eq!(
        files
            .observe(&session, owners.incumbent.application())
            .unwrap()
            .dirty,
        DirtyState::Unsaved
    );
    close_owner(owners.successor);
    assert!(new_storage.snapshot().programs_released());
    close_owner(owners.incumbent);
}

fn failed_successor() -> RecordingOwner<ManagedNativeProgram, NativeBackend> {
    let (mut data, assets) = fixture();
    // Valid authored data, intentionally unsupported by the actual dev compiler.
    data.instruments[0].performance.max_voices = 1024_u32.try_into().unwrap();
    let mut successor = owner(
        service_from_candidate(data, assets),
        ledger(u64::MAX),
        MixPolicy::FloatHeadroom,
    );
    assert!(matches!(
        successor.compile_runtime().unwrap(),
        Some(CompilationCompletion::Failed)
    ));
    successor
}

#[test]
fn managed_replacement_keeps_valid_unrenderable_successor_editable_and_silent() {
    let incumbent = prepare_owner(ledger(u64::MAX), true);
    let successor = failed_successor();
    let new_revision = successor.read().snapshot().revision();
    assert!(successor.read().runtime().last_failure().is_some());
    let intent = intent(&incumbent);
    let mut files = file_host(false);
    let session = files.register_new(incumbent.application()).unwrap();
    let mut guard = files
        .prepare_managed_replacement(&session, incumbent, successor, intent)
        .unwrap();
    guard.request_runtime_end().unwrap();
    for _ in 0..16 {
        let reply = guard.collect_runtime().unwrap();
        assert!(!matches!(reply.end, RuntimeEndProgress::Refused(_)));
        assert!(matches!(
            reply.activation,
            RuntimeCollectionStatus::Pending
                | RuntimeCollectionStatus::Refused
                | RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        ));
        if guard.read().runtime().is_ended() {
            break;
        }
        let mut output = [0.0; 512];
        guard
            .render_incumbent(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
            .unwrap();
    }
    let ManagedReplacementProgress::Ready(ready) = guard.try_finish() else {
        panic!("old actual runtime must be closed");
    };
    let mut result = ready.commit();
    assert_eq!(result.current.read().snapshot().revision(), new_revision);
    assert!(result.current.read().runtime().last_failure().is_some());
    assert!(result.current.read().runtime().audible().is_none());
    let mut output = [9.0; 512];
    assert!(matches!(
        result
            .current
            .render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap()),
        Err(NativeRenderError::Inactive)
    ));
    assert!(output.iter().all(|sample| *sample == 0.0));
    assert_eq!(
        files
            .observe(&result.session, result.current.application())
            .unwrap()
            .dirty,
        DirtyState::Unsaved
    );
    close_owner(result.current);
}

#[test]
fn managed_replacement_refuses_ending_or_already_rendered_successors_before_old_retirement() {
    for mode in 0..3 {
        let incumbent = prepare_owner(ledger(u64::MAX), true);
        let mut successor = if mode == 2 {
            failed_successor()
        } else {
            prepare_owner(ledger(u64::MAX), false)
        };
        let new_revision = successor.read().snapshot().revision();
        if mode == 1 {
            let mut output = [0.0; 512];
            successor
                .render_runtime(
                    AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
            assert!(output.iter().any(|sample| *sample != 0.0));
        } else {
            successor.request_runtime_end().unwrap();
        }
        if mode != 2 {
            assert_eq!(successor.read().runtime().installing(), Some(new_revision));
        }
        assert!(successor.read().runtime().audible().is_none());
        assert!(!successor.read().runtime().is_ended());
        let old_audible = incumbent.read().runtime().audible();
        let intent = intent(&incumbent);
        let mut files = file_host(false);
        let session = files.register_new(incumbent.application()).unwrap();
        let refusal = files
            .prepare_managed_replacement(&session, incumbent, successor, intent)
            .err()
            .unwrap();
        assert!(matches!(
            refusal.reason,
            ManagedReplacementError::Recording(_)
        ));
        assert!(
            refusal
                .reason
                .to_string()
                .contains(if mode == 1 { "render" } else { "ending" })
        );
        assert_eq!(
            refusal.owners.incumbent.read().runtime().audible(),
            old_audible
        );
        assert!(!refusal.owners.incumbent.runtime_backend_status().ending);
        close_owner(refusal.owners.successor);
        close_owner(refusal.owners.incumbent);
    }
}

#[test]
fn managed_replacement_stale_dirty_and_unprepared_refusals_return_both_runtime_owners() {
    for mode in 0..6 {
        let mut incumbent = prepare_owner(ledger(u64::MAX), true);
        let successor = if mode == 3 {
            owner(service(), ledger(u64::MAX), MixPolicy::FloatHeadroom)
        } else {
            prepare_owner(ledger(u64::MAX), false)
        };
        let mut intent = intent(&incumbent);
        if mode == 0 {
            intent.expected = service().read().snapshot().revision().expected();
        }
        if mode == 1 {
            intent.history = service().history_state().unwrap();
        }
        if mode == 2 {
            intent.close = CloseDisposition::Clean;
        }
        let old_audible = incumbent.read().runtime().audible();
        if mode >= 4 {
            let snapshot = incumbent.read().snapshot().clone();
            let pattern = &snapshot.document().data().patterns[0];
            let changed = incumbent
                .edit(
                    snapshot.revision().expected(),
                    AtomicEdit::single(ProjectOperation::SetNotePitch {
                        pattern: pattern.id,
                        note: pattern.note_order[0],
                        pitch: perty_core::MidiNote::new(1).unwrap(),
                    }),
                )
                .unwrap();
            assert_eq!(changed.operation().effect(), OperationEffect::Complete);
            assert_eq!(
                intent.expected.instance(),
                incumbent.read().snapshot().revision().instance()
            );
            if mode == 5 {
                intent.expected = incumbent.read().snapshot().revision().expected();
            }
        }
        let old_revision = incumbent.read().snapshot().revision();
        let mut files = file_host(false);
        let session = files.register_new(incumbent.application()).unwrap();
        let refusal = files
            .prepare_managed_replacement(&session, incumbent, successor, intent)
            .err()
            .unwrap();
        assert!(matches!(
            (&refusal.reason, mode),
            (
                ManagedReplacementError::File(SaveError::ReplacementChanged),
                0 | 1 | 4 | 5
            ) | (ManagedReplacementError::File(SaveError::UnsavedChanges), 2)
                | (ManagedReplacementError::UnpreparedSuccessor, 3)
        ));
        assert_eq!(
            refusal.owners.incumbent.read().runtime().audible(),
            old_audible
        );
        assert_eq!(
            refusal.owners.incumbent.read().snapshot().revision(),
            old_revision
        );
        assert!(!refusal.owners.incumbent.runtime_backend_status().ending);
        assert_eq!(
            files
                .observe(&session, refusal.owners.incumbent.application())
                .unwrap()
                .dirty,
            DirtyState::Unsaved
        );
        close_owner(refusal.owners.successor);
        close_owner(refusal.owners.incumbent);
    }
}

#[test]
fn managed_replacement_overlap_admits_owned_successor_with_distinct_full_ceilings_before_binding() {
    let old_storage = ledger(500_000_000);
    let mut old = prepare_owner(old_storage.clone(), true);
    let old_audible = old.read().runtime().audible();
    let next_storage = ledger(600_000_000);
    let next = NativeBackend::new(
        next_storage.clone(),
        configuration(MixPolicy::FloatHeadroom),
    )
    .unwrap();
    let limits = RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(18_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(16384),
        receipt_bytes: RecordingBytes::new(32768),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let required = ProjectOverlapBytes::new(1_134_000_000);
    let before_old = old_storage.snapshot();
    let before_new = next_storage.snapshot();
    let refused = old
        .build_project_successor(
            service(),
            next,
            limits,
            ProjectOverlapBytes::new(required.as_u64() - 1),
        )
        .err()
        .unwrap();
    let ProjectRecordingRefusal::Unbuilt {
        application,
        backend,
        reason,
    } = *refused
    else {
        panic!("budget refusal must precede binding")
    };
    assert!(matches!(
        reason,
        RecordingError::Capacity("project runtime overlap byte grant")
    ));
    assert!(backend.status.binding.is_none());
    assert_eq!(old_storage.snapshot(), before_old);
    assert_eq!(next_storage.snapshot(), before_new);
    let mut prepared = old
        .build_project_successor(application, backend, limits, required)
        .unwrap();
    assert_eq!(prepared.quoted_bytes(), required);
    assert_eq!(prepared.budget(), required);
    assert!(prepared.runtime_backend_status().binding.is_some());
    assert!(!prepared.runtime_backend_status().rendered_since_bind);
    assert!(matches!(
        prepared.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(prepared.prepare_runtime_activation().unwrap());
    assert_eq!(old.read().runtime().audible(), old_audible);
    assert!(!old.runtime_backend_status().ending);
    let mut output = [0.0; 512];
    old.render_runtime(AudioBlockMut::new(&mut output, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    assert!(output.iter().any(|sample| *sample != 0.0));
    let shared =
        NativeBackend::new(old_storage.clone(), configuration(MixPolicy::FloatHeadroom)).unwrap();
    let refusal = old
        .build_project_successor(
            service(),
            shared,
            limits,
            ProjectOverlapBytes::new(u64::MAX),
        )
        .err()
        .unwrap();
    assert!(matches!(
        *refusal,
        ProjectRecordingRefusal::Unbuilt {
            reason: RecordingError::Intent("project replacement needs separate runtime ledgers"),
            ..
        }
    ));
    let huge =
        NativeBackend::new(ledger(u64::MAX), configuration(MixPolicy::FloatHeadroom)).unwrap();
    let refusal = old
        .build_project_successor(service(), huge, limits, ProjectOverlapBytes::new(u64::MAX))
        .err()
        .unwrap();
    assert!(matches!(
        *refusal,
        ProjectRecordingRefusal::Unbuilt {
            reason: RecordingError::Capacity("project runtime overlap arithmetic"),
            ..
        }
    ));
    close_owner(prepared.abort());
    close_owner(old);
    assert!(old_storage.snapshot().programs_released());
    assert!(next_storage.snapshot().programs_released());
}

#[test]
fn managed_replacement_overlap_refuses_unqualified_or_observer_backends_and_retains_bad_bind_custody()
 {
    let old = prepare_owner(ledger(500_000_000), true);
    let old_audible = old.read().runtime().audible();
    let limits = RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(18_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(16384),
        receipt_bytes: RecordingBytes::new(32768),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let mut too_small = limits;
    too_small.total_bytes = RecordingBytes::new(0);
    let backend =
        NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom)).unwrap();
    let refused = old
        .build_project_successor(
            service(),
            backend,
            too_small,
            ProjectOverlapBytes::new(u64::MAX),
        )
        .err()
        .unwrap();
    let ProjectRecordingRefusal::Unbuilt {
        backend, reason, ..
    } = *refused
    else {
        panic!("recording registry refusal must precede binding")
    };
    assert!(matches!(
        reason,
        RecordingError::Capacity("registry or minimum refusal receipt storage")
    ));
    assert!(backend.status.binding.is_none());
    for (mode, message) in [
        (
            NativeFailureControl::ProjectLedgerMissing,
            "successor backend has not qualified its project runtime ledger",
        ),
        (
            NativeFailureControl::ProjectObserver,
            "project successor needs a managed runtime",
        ),
    ] {
        let mut backend =
            NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom))
                .unwrap();
        backend.failure_control = mode;
        let refused = old
            .build_project_successor(
                service(),
                backend,
                limits,
                ProjectOverlapBytes::new(u64::MAX),
            )
            .err()
            .unwrap();
        let ProjectRecordingRefusal::Unbuilt {
            backend,
            reason: RecordingError::Intent(actual),
            ..
        } = *refused
        else {
            panic!("unqualified refusal must preserve unbound backend")
        };
        assert_eq!(actual, message);
        assert!(backend.status.binding.is_none());
    }
    let mut old_backend =
        NativeBackend::new(ledger(500_000_000), configuration(MixPolicy::FloatHeadroom)).unwrap();
    old_backend.failure_control = NativeFailureControl::ProjectLedgerMissing;
    let unqualified_old = owner_from_backend(service(), old_backend);
    let backend =
        NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom)).unwrap();
    let refused = unqualified_old
        .build_project_successor(
            service(),
            backend,
            limits,
            ProjectOverlapBytes::new(u64::MAX),
        )
        .err()
        .unwrap();
    assert!(matches!(
        *refused,
        ProjectRecordingRefusal::Unbuilt {
            reason: RecordingError::Intent(
                "incumbent backend has not qualified its project runtime ledger"
            ),
            ..
        }
    ));
    close_owner(unqualified_old);
    let mut swapped =
        NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom)).unwrap();
    swapped.failure_control = NativeFailureControl::ProjectLedgerSwapOnBind;
    let refused = old
        .build_project_successor(
            service(),
            swapped,
            limits,
            ProjectOverlapBytes::new(u64::MAX),
        )
        .err()
        .unwrap();
    let ProjectRecordingRefusal::Bound { owner, reason } = *refused else {
        panic!("bad binding must retain actual bound owner")
    };
    assert!(matches!(
        reason,
        RecordingError::Intent("successor changed its admitted runtime ledger during binding")
    ));
    assert!(owner.runtime_backend_status().binding.is_some());
    close_owner(owner);
    let mut refused_proof =
        NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom)).unwrap();
    refused_proof.failure_control = NativeFailureControl::ProjectSuccessorProofRefused;
    let refusal = old
        .build_project_successor(
            service(),
            refused_proof,
            limits,
            ProjectOverlapBytes::new(u64::MAX),
        )
        .err()
        .unwrap();
    let ProjectRecordingRefusal::Bound { owner, reason } = *refusal else {
        panic!("successor proof refusal must retain actual bound owner")
    };
    assert!(matches!(
        reason,
        RecordingError::Backend(BackendError::State(
            "native successor qualification deliberately refused"
        ))
    ));
    close_owner(owner);
    for mode in [
        NativeFailureControl::ProjectRetainedOnlyAfterBind,
        NativeFailureControl::ProjectActiveOnlyAfterBind,
    ] {
        let mut old_backend =
            NativeBackend::new(ledger(500_000_000), configuration(MixPolicy::FloatHeadroom))
                .unwrap();
        old_backend.failure_control = mode;
        let mut incumbent = owner_from_backend(service(), old_backend);
        let backend =
            NativeBackend::new(ledger(600_000_000), configuration(MixPolicy::FloatHeadroom))
                .unwrap();
        let refusal = incumbent
            .build_project_successor(
                service(),
                backend,
                limits,
                ProjectOverlapBytes::new(u64::MAX),
            )
            .err()
            .unwrap();
        let ProjectRecordingRefusal::Unbuilt {
            backend, reason, ..
        } = *refusal
        else {
            panic!("orphaned backend claim must refuse before binding")
        };
        assert!(matches!(reason, RecordingError::Unresolved));
        assert!(backend.status.binding.is_none());
        assert!(incumbent.enumerate().unwrap().is_empty());
        close_owner(incumbent);
    }
    assert_eq!(old.read().runtime().audible(), old_audible);
    assert!(!old.runtime_backend_status().ending);
    close_owner(old);
}

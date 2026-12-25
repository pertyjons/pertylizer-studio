//! Recovery retirement, discard and cleanup custody.
use super::*;

#[test]
fn replaced_without_durability_reports_new_bytes_without_advancing_markers_or_cleanup() {
    for kind in [SavePublicationKind::Manual, SavePublicationKind::ExportCopy] {
        for save_as in [false, true] {
            let mut host = host();
            let mut application = application();
            let session = host.register_new(&application).unwrap();
            initial_save(&mut host, &session, &application, "old");
            let saved = host.observe(&session, &application).unwrap();
            pitch(&mut application, 62);
            let _autosave = request(&mut host, &session, &application, SaveIntent::Autosave);
            let _published = publish(&mut host, &session);
            let recovery = host.backend.files.clone();
            let retired = host.backend.retired.clone();
            let target = match (kind, save_as) {
                (SavePublicationKind::ExportCopy, _) => path("copy"),
                (_, true) => path("new"),
                (_, false) => path("old"),
            };
            let before = host.backend.files[path("old").as_path()].clone();
            let _previous = host
                .backend
                .files
                .insert(target.as_path().to_path_buf(), before.clone());
            let intent = match (kind, save_as) {
                (SavePublicationKind::ExportCopy, _) => {
                    SaveIntent::ExportCopy(target.try_clone().unwrap())
                }
                (_, true) => SaveIntent::SaveAs(target.try_clone().unwrap()),
                (_, false) => SaveIntent::Save,
            };
            host.backend.fail_durability = true;
            let id = request(&mut host, &session, &application, intent);
            let failure = host.publish_next(&session).unwrap_err();
            assert_eq!(failure.request, Some(id));
            assert!(
                matches!(failure.cause, SaveError::ReplacedWithoutDurability { destination, source: TestError::Injected } if destination.as_path() == target.as_path())
            );
            let observation = host.observe(&session, &application).unwrap();
            assert_eq!(observation.saved_state, saved.saved_state);
            assert_eq!(observation.saved_revision, saved.saved_revision);
            assert_eq!(observation.dirty, DirtyState::Dirty);
            assert_eq!(
                host.active_path(&session).unwrap().unwrap().as_path(),
                path("old").as_path()
            );
            assert_ne!(host.backend.files[target.as_path()], before);
            let loaded = host.backend.decode(target.as_path()).unwrap();
            assert_eq!(loaded.document(), application.read().snapshot().document());
            assert_eq!(host.backend.retired, retired);
            for (file, bytes) in recovery {
                if file != target.as_path() {
                    assert_eq!(host.backend.files[&file], bytes);
                }
            }
            assert!(host.publish_next(&session).unwrap().is_none());
            travel(&mut application, HistoryDirection::Undo);
            let observation = host.observe(&session, &application).unwrap();
            if kind == SavePublicationKind::Manual && !save_as {
                assert_eq!(observation.dirty, DirtyState::Dirty);
                assert_eq!(
                    observation.saved_marker_validity,
                    SavedMarkerValidity::Invalidated
                );
            } else {
                assert_eq!(observation.dirty, DirtyState::Clean);
                assert_eq!(
                    observation.saved_marker_validity,
                    SavedMarkerValidity::Current
                );
            }
            travel(&mut application, HistoryDirection::Redo);
            host.backend.fail_durability = false;
            let _retry = request(&mut host, &session, &application, SaveIntent::Save);
            let _published = publish(&mut host, &session);
            assert_eq!(
                host.observe(&session, &application).unwrap().dirty,
                DirtyState::Clean
            );
        }
    }
}

#[test]
fn newer_autosave_supersedes_failed_cleanup_without_late_deletion() {
    let mut host = host();
    let mut application = application();
    let id = host.register_new(&application).unwrap();
    initial_save(&mut host, &id, &application, "doc");
    pitch(&mut application, 62);
    let _auto = request(&mut host, &id, &application, SaveIntent::Autosave);
    let _publication = publish(&mut host, &id);
    host.backend.fail_cleanup = true;
    let _save = request(&mut host, &id, &application, SaveIntent::Save);
    let publication = publish(&mut host, &id);
    let RecoveryCleanup::Failed { id: cleanup, .. } =
        publication.cleanup.into_iter().next().unwrap()
    else {
        panic!("cleanup failed")
    };
    assert_eq!(
        host.observe(&id, &application).unwrap().dirty,
        DirtyState::Clean
    );
    pitch(&mut application, 63);
    let _auto = request(&mut host, &id, &application, SaveIntent::Autosave);
    let _publication = publish(&mut host, &id);
    let slot = session_line(&host, &id);
    let latest = host.backend.files[slot.as_path()].clone();
    let calls = host.backend.retired.len();
    host.backend.fail_cleanup = false;
    assert!(matches!(
        host.retry_cleanup(&cleanup),
        Err(SaveError::ExpiredRecovery)
    ));
    assert_eq!(host.backend.retired.len(), calls);
    assert_eq!(host.backend.files[slot.as_path()], latest);
}

#[test]
fn failed_untitled_retirement_survives_close_and_new_document_replacement() {
    let mut host = host();
    let a = application();
    let first = host.register_new(&a).unwrap();
    let _auto = request(&mut host, &first, &a, SaveIntent::Autosave);
    let _publication = publish(&mut host, &first);
    host.backend.fail_cleanup = true;
    let _save = request(&mut host, &first, &a, SaveIntent::SaveAs(path("named")));
    let publication = publish(&mut host, &first);
    let cleanup = publication
        .cleanup
        .into_iter()
        .find_map(|c| match c {
            RecoveryCleanup::Failed { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let closed = host.close(&first, &a, CloseDisposition::Clean).unwrap();
    assert!(
        closed
            .cleanup
            .iter()
            .any(|c| matches!(c, RecoveryCleanup::Failed { .. }))
    );
    assert_eq!(host.pending_cleanup().count(), 1);
    let b = application();
    let second = host.register_new(&b).unwrap();
    let _auto = request(&mut host, &second, &b, SaveIntent::Autosave);
    let _publication = publish(&mut host, &second);
    host.backend.fail_cleanup = false;
    assert!(matches!(
        host.retry_cleanup(&cleanup).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
    let replacement = host
        .replace_new::<_, ()>(&second, &b, CloseDisposition::Discard, || {
            Ok(crate::authoring::operations::tests::core())
        })
        .unwrap();
    assert_eq!(
        host.observe(&replacement.session, &replacement.application)
            .unwrap()
            .dirty,
        DirtyState::Unsaved
    );
    assert!(
        replacement
            .closed
            .cleanup
            .iter()
            .any(|c| matches!(c, RecoveryCleanup::Removed(_)))
    );
    assert!(matches!(
        host.observe(&second, &b),
        Err(SaveError::ExpiredSession)
    ));
}

#[test]
fn unanswered_offer_blocks_overwrite_and_retirement_then_recovery_starts_dirty() {
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(32));
    let mut host = host();
    let data = application();
    let slot = host.backend.historical_line(None).unwrap();
    host.backend.files.insert(
        slot.as_path().to_path_buf(),
        serde_json::to_vec(data.read().snapshot().document()).unwrap(),
    );
    host.backend.offered = Some(slot.as_path().to_path_buf());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    let a = application();
    let id = host.register_new(&a).unwrap();
    let _auto = request(&mut host, &id, &a, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&id).unwrap_err().cause,
        SaveError::RecoveryOfferPending
    ));
    let _save = request(&mut host, &id, &a, SaveIntent::SaveAs(path("named")));
    let publication = publish(&mut host, &id);
    assert!(publication.cleanup.is_empty());
    assert!(host.backend.files.contains_key(slot.as_path()));
    let SaveRecoveryOpen {
        session: recovered,
        application: b,
        cleanup,
    } = host
        .open_recovered::<()>(&offer, &mut instances, application_limits())
        .unwrap();
    assert!(cleanup.is_none());
    assert!(matches!(
        host.retry_cleanup(&offer),
        Err(SaveError::ExpiredRecovery)
    ));
    assert_eq!(
        host.observe(&recovered, &b).unwrap().dirty,
        DirtyState::Unsaved
    );
    assert!(
        !host
            .observe(&recovered, &b)
            .unwrap()
            .recovery_blocked_by_offer
    );
    let _save = request(
        &mut host,
        &recovered,
        &b,
        SaveIntent::SaveAs(path("recovered")),
    );
    host.backend.fail_cleanup = true;
    let result = publish(&mut host, &recovered);
    let new = result
        .cleanup
        .iter()
        .find_map(|c| match c {
            RecoveryCleanup::Failed { id, .. } => Some(id.clone()),
            _ => None,
        })
        .unwrap();
    assert_ne!(new, offer);
    host.backend.fail_cleanup = false;
    let calls = host.backend.retired.len();
    assert!(matches!(
        host.retry_cleanup(&offer),
        Err(SaveError::ExpiredRecovery)
    ));
    assert_eq!(host.backend.retired.len(), calls);
    assert!(matches!(
        host.retry_cleanup(&new).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
}

#[test]
fn normalization_and_discard_cleanup_report_actual_effects_without_changing_old_paths_on_failure() {
    let mut host = host();
    host.backend.normalize = true;
    let a = application();
    let id = host.register_new(&a).unwrap();
    let _request = request(&mut host, &id, &a, SaveIntent::SaveAs(path("name")));
    let saved = publish(&mut host, &id);
    assert_eq!(
        saved.destination.unwrap().as_path(),
        path("name.test-project").as_path()
    );
    assert_eq!(
        host.active_path(&id).unwrap().unwrap().as_path(),
        path("name.test-project").as_path()
    );
    let _auto = request(&mut host, &id, &a, SaveIntent::Autosave);
    let _published = publish(&mut host, &id);
    let slot = session_line(&host, &id);
    assert!(host.backend.files.contains_key(slot.as_path()));
    let closed = host.close(&id, &a, CloseDisposition::Discard).unwrap();
    assert!(
        closed
            .cleanup
            .iter()
            .any(|c| matches!(c, RecoveryCleanup::Removed(_)))
    );
    assert!(!host.backend.files.contains_key(slot.as_path()));
}

#[test]
fn recovery_queue_and_closed_failed_cleanup_keep_large_pcm_pinned_until_actual_retirement() {
    use crate::{
        assets::{
            CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate,
        },
        authoring::operations::{
            AssetCollectionEntryCount, AssetCollectionLimits, AssetCollectionOutcome,
            AssetCollectionStatus, DeleteEntity, PcmSampleImport, SampleImportMetadata,
        },
        sampling::{SampleDefaults, SampleOrigin, SampleSource},
    };
    let template = crate::authoring::operations::tests::core().snapshot();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(template.document().candidate(), template.assets().clone())
        .unwrap();
    let mut a =
        ApplicationService::<()>::new(ApplicationCore::new(owner, application_limits()).unwrap());
    let pcm = CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(262_144).unwrap(),
        ),
        &vec![0.25; 262_144],
    )
    .unwrap();
    let imported = a
        .execute(
            a.read().snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::ImportPcmSample(
                PcmSampleImport::new(
                    pcm,
                    None,
                    SampleImportMetadata {
                        name: "Queued PCM".into(),
                        description: String::new(),
                        defaults: SampleDefaults::new(None, None, None).unwrap(),
                        source: SampleSource::new(SampleOrigin::Imported { path_hint: None }, None),
                    },
                    None,
                )
                .unwrap(),
            )),
        )
        .unwrap();
    assert_eq!(imported.operation().effect(), OperationEffect::Complete);
    let mut host = host();
    let session = host.register_new(&a).unwrap();
    let _auto = request(&mut host, &session, &a, SaveIntent::Autosave);
    let copy = request(
        &mut host,
        &session,
        &a,
        SaveIntent::ExportCopy(path("pcm-copy")),
    );
    let sample = a.read().snapshot().document().data().sampling.samples()[0].id();
    assert_eq!(
        a.execute(
            a.read().snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Sample(sample)))
        )
        .unwrap()
        .operation()
        .effect(),
        OperationEffect::Complete
    );
    let _trimmed = a.trim_history(HistoryUnitCount::new(2)).unwrap();
    let collection = AssetCollectionLimits {
        entries: AssetCollectionEntryCount::new(8),
        storage: SnapshotStorageBytes::new(4096),
    };
    let check_pin = |a: &ApplicationService<()>| {
        a.prepare_asset_collection(a.read().snapshot().revision().expected(), collection)
            .unwrap()
    };
    assert_eq!(
        check_pin(&a).entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    let _published = publish(&mut host, &session);
    assert_eq!(host.cancel(&copy).unwrap(), copy);
    assert_eq!(
        check_pin(&a).entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    host.backend.fail_cleanup = true;
    let closed = host.close(&session, &a, CloseDisposition::Discard).unwrap();
    let RecoveryCleanup::Failed { id: cleanup, .. } = closed.cleanup.into_iter().next().unwrap()
    else {
        panic!("failed cleanup retained")
    };
    assert_eq!(
        check_pin(&a).entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    host.backend.fail_cleanup = false;
    assert!(matches!(
        host.retry_cleanup(&cleanup).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
    let plan = check_pin(&a);
    assert_eq!(plan.entries()[0].status(), AssetCollectionStatus::Candidate);
    let AssetCollectionOutcome::Collected(report) = a.collect_assets(plan) else {
        panic!("exclusive release")
    };
    assert_eq!(report.released_bytes().as_u64(), 1_048_600);
}

#[test]
fn unclaimed_prior_lines_are_untouched_by_save_as_and_discard() {
    let mut instances = OpenInstanceRegistry::new(OpenInstanceCount::new(32));
    let mut host = host();
    let seed = application();
    host.backend.seed(&path("old"), &seed);
    let old_slot = host.backend.historical_line(Some(&path("old"))).unwrap();
    let new_slot = host.backend.historical_line(Some(&path("new"))).unwrap();
    let bytes = serde_json::to_vec(seed.read().snapshot().document()).unwrap();
    host.backend
        .files
        .insert(old_slot.as_path().to_path_buf(), bytes.clone());
    host.backend
        .files
        .insert(new_slot.as_path().to_path_buf(), bytes.clone());
    let (id, a) = host
        .open_saved::<()>(path("old"), &mut instances, application_limits())
        .unwrap();
    let _save = request(&mut host, &id, &a, SaveIntent::SaveAs(path("new")));
    let result = publish(&mut host, &id);
    assert!(result.cleanup.is_empty());
    assert!(host.backend.files.contains_key(old_slot.as_path()));
    assert!(host.backend.files.contains_key(new_slot.as_path()));
    let _closed = host.close(&id, &a, CloseDisposition::Clean).unwrap();
    host.backend
        .files
        .insert(new_slot.as_path().to_path_buf(), bytes);
    let (id, a) = host
        .open_saved::<()>(path("new"), &mut instances, application_limits())
        .unwrap();
    let closed = host.close(&id, &a, CloseDisposition::Discard).unwrap();
    assert!(closed.cleanup.is_empty());
    assert!(host.backend.files.contains_key(new_slot.as_path()));
}

#[test]
fn old_cleanup_token_cannot_retire_a_new_head_even_when_that_new_head_later_needs_cleanup() {
    let mut host = host();
    let mut a = application();
    let session = host.register_new(&a).unwrap();
    initial_save(&mut host, &session, &a, "versioned");
    let _auto = request(&mut host, &session, &a, SaveIntent::Autosave);
    let _written = publish(&mut host, &session);
    host.backend.fail_cleanup = true;
    let _save = request(&mut host, &session, &a, SaveIntent::Save);
    let first = publish(&mut host, &session);
    let RecoveryCleanup::Failed { id: old, .. } = first.cleanup.into_iter().next().unwrap() else {
        panic!("old cleanup")
    };
    pitch(&mut a, 62);
    let _auto = request(&mut host, &session, &a, SaveIntent::Autosave);
    let written = publish(&mut host, &session);
    assert!(
        written
            .cleanup
            .iter()
            .any(|c| matches!(c, RecoveryCleanup::Superseded(id) if id == &old))
    );
    let _save = request(&mut host, &session, &a, SaveIntent::Save);
    let second = publish(&mut host, &session);
    let RecoveryCleanup::Failed { id: new, .. } = second.cleanup.into_iter().next().unwrap() else {
        panic!("new cleanup")
    };
    assert_ne!(old, new);
    host.backend.fail_cleanup = false;
    let calls = host.backend.retired.len();
    assert!(matches!(
        host.retry_cleanup(&old),
        Err(SaveError::ExpiredRecovery)
    ));
    assert_eq!(host.backend.retired.len(), calls);
    assert!(matches!(
        host.retry_cleanup(&new).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
}

#[test]
fn clean_close_retires_only_its_line_after_edit_then_undo() {
    let mut host = host();
    for round in 0..12 {
        let mut application = application();
        let id = host.register_new(&application).unwrap();
        initial_save(&mut host, &id, &application, &format!("closed-{round}"));
        pitch(&mut application, 65);
        let _auto = request(&mut host, &id, &application, SaveIntent::Autosave);
        let _written = publish(&mut host, &id);
        travel(&mut application, HistoryDirection::Undo);
        let closed = host
            .close(&id, &application, CloseDisposition::Clean)
            .unwrap();
        assert!(closed.warning.is_none());
        assert!(matches!(
            closed.cleanup.as_slice(),
            [RecoveryCleanup::Removed(_)]
        ));
        assert!(host.recovery.iter().all(Option::is_none));
    }
    assert_eq!(
        host.backend.files.len(),
        12,
        "only the twelve manual files remain"
    );
}

#[test]
fn discard_offer_reports_exact_removal_and_failed_discard_keeps_protection() {
    let mut host = host();
    let seed = application();
    let slot = host.backend.historical_line(None).unwrap();
    host.backend.seed(
        &SavePath::try_from(slot.as_path().to_path_buf()).unwrap(),
        &seed,
    );
    host.backend.offered = Some(slot.as_path().into());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    let a = application();
    let id = host.register_new(&a).unwrap();
    let _save = request(
        &mut host,
        &id,
        &a,
        SaveIntent::SaveAs(path("discard-offer")),
    );
    let saved = publish(&mut host, &id);
    assert!(saved.cleanup.is_empty());
    host.backend.fail_cleanup = true;
    assert!(matches!(
        host.discard_offer(&offer).unwrap(),
        RecoveryCleanup::Failed {
            error: TestError::Injected,
            ..
        }
    ));
    assert!(!host.observe(&id, &a).unwrap().recovery_blocked_by_offer);
    assert_eq!(
        host.recovery_inspections().collect::<Vec<_>>(),
        vec![offer.clone()]
    );
    assert!(host.backend.files.contains_key(slot.as_path()));
    host.backend.fail_cleanup = false;
    assert!(
        matches!(host.discard_offer(&offer).unwrap(), RecoveryCleanup::Removed(id) if id == offer)
    );
    assert!(!host.backend.files.contains_key(slot.as_path()));
    assert!(!host.observe(&id, &a).unwrap().recovery_blocked_by_offer);
    assert!(matches!(
        host.retry_cleanup(&offer),
        Err(SaveError::ExpiredRecovery)
    ));
}

#[test]
fn inspection_capacity_and_discard_never_take_another_offers_gate_or_session_line() {
    let mut configured = limits();
    configured.recovery_slots = RecoverySlotCount::new(1);
    configured.recovery_inspections = RecoverySlotCount::new(2);
    let mut host = SaveHost::new(MemoryBackend::default(), configured).unwrap();
    let application = application();
    let first = path("recovery/inspection");
    host.backend.seed(&first, &application);
    host.backend.offered = Some(first.as_path().into());
    host.backend.offered_kind = Some(RecoveryOfferKind::Inspection);
    assert!(matches!(
        host.offer_recovery().unwrap(),
        RecoveryDiscovery::Inspection(_)
    ));
    let inspection = host.recovery_inspections().next().unwrap();
    let session = host.register_new(&application).unwrap();
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    let second = path("recovery/ordinary-offer");
    host.backend.seed(&second, &application);
    host.backend.offered = Some(second.as_path().into());
    let ordinary = ordinary_offer(host.offer_recovery().unwrap());
    let _discarded = host.discard_offer(&inspection).unwrap();
    assert!(
        host.observe(&session, &application)
            .unwrap()
            .recovery_blocked_by_offer
    );
    assert!(host.backend.files.contains_key(second.as_path()));
    let _discarded = host.discard_offer(&ordinary).unwrap();
    assert!(
        !host
            .observe(&session, &application)
            .unwrap()
            .recovery_blocked_by_offer
    );
}

#[test]
fn uncertain_discard_releases_its_gate_but_retains_custody_and_exact_retry_capability() {
    let mut host = host();
    let application = application();
    let original = path("recovery/uncertain-discard");
    host.backend.seed(&original, &application);
    host.backend.offered = Some(original.as_path().into());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    host.backend.uncertain_cleanup = true;
    assert!(matches!(
        host.discard_offer(&offer).unwrap(),
        RecoveryCleanup::Failed {
            error: TestError::Injected,
            ..
        }
    ));
    assert!(host.offer.is_none());
    assert_eq!(
        host.recovery_inspections().collect::<Vec<_>>(),
        vec![offer.clone()]
    );
    assert_eq!(
        host.pending_cleanup().collect::<Vec<_>>(),
        vec![offer.clone()]
    );
    assert!(host.backend.files.contains_key(original.as_path()));
    let second = path("recovery/second-unanswered");
    host.backend.seed(&second, &application);
    host.backend.offered = Some(second.as_path().into());
    let unanswered = ordinary_offer(host.offer_recovery().unwrap());
    host.backend.uncertain_cleanup = false;
    assert!(matches!(
        host.retry_cleanup(&offer).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
    assert_eq!(host.offer, Some(unanswered.incarnation));
    assert!(!host.backend.files.contains_key(original.as_path()));
    assert!(host.backend.files.contains_key(second.as_path()));
}

#[test]
fn durable_autosave_with_cleanup_failure_retains_capability_and_names_maintenance_failure() {
    let mut host = host();
    let application = application();
    let session = host.register_new(&application).unwrap();
    host.backend.pending_write_cleanup = true;
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    assert!(matches!(
        host.publish_next(&session).unwrap_err().cause,
        SaveError::RecoveryCleanupPending {
            source: TestError::Injected,
            ..
        }
    ));
    let id = host.session_recovery(&session).unwrap().unwrap();
    let row = host
        .recovery
        .iter()
        .flatten()
        .find(|row| row.incarnation == id.incarnation)
        .unwrap();
    assert!(row.present);
    assert_eq!(
        row.head.as_ref(),
        host.backend.heads.get(row.line.as_path())
    );
    host.backend.pending_write_cleanup = false;
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
}

#[test]
fn durable_retirement_with_pending_cleanup_retains_exact_retry_without_a_live_capture() {
    let mut host = host();
    let application = application();
    let original = path("recovery/pending-cleanup");
    host.backend.seed(&original, &application);
    host.backend.offered = Some(original.as_path().into());
    let offer = ordinary_offer(host.offer_recovery().unwrap());
    host.backend.pending_cleanup = true;
    assert!(matches!(
        host.discard_offer(&offer).unwrap(),
        RecoveryCleanup::Failed { .. }
    ));
    assert!(host.offer.is_none());
    let row = host
        .recovery
        .iter()
        .flatten()
        .find(|row| row.incarnation == offer.incarnation)
        .unwrap();
    assert!(!row.present);
    assert_eq!(
        row.head.as_ref(),
        host.backend.heads.get(original.as_path())
    );
    assert_eq!(
        host.pending_cleanup().collect::<Vec<_>>(),
        vec![offer.clone()]
    );
    host.backend.pending_cleanup = false;
    assert!(matches!(
        host.retry_cleanup(&offer).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
}

#[test]
fn close_retains_durably_retired_pending_cleanup_and_its_receipt() {
    let mut host = host();
    let application = application();
    let session = host.register_new(&application).unwrap();
    let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
    let _published = publish(&mut host, &session);
    host.backend.pending_cleanup = true;
    let _request = request(
        &mut host,
        &session,
        &application,
        SaveIntent::SaveAs(path("pending-close")),
    );
    let published = publish(&mut host, &session);
    let RecoveryCleanup::Failed { id, .. } = published.cleanup.into_iter().next().unwrap() else {
        panic!("pending cleanup");
    };
    let closed = host
        .close(&session, &application, CloseDisposition::Clean)
        .unwrap();
    assert!(
        matches!(closed.cleanup.as_slice(), [RecoveryCleanup::Failed { id: retained, .. }] if retained == &id)
    );
    assert_eq!(host.pending_cleanup().collect::<Vec<_>>(), vec![id.clone()]);
    host.backend.pending_cleanup = false;
    assert!(matches!(
        host.retry_cleanup(&id).unwrap(),
        RecoveryCleanup::Removed(_)
    ));
}

#[test]
fn incomplete_autosave_reports_the_superseded_cleanup_identity() {
    for uncertain in [false, true] {
        let mut host = host();
        let application = application();
        let session = host.register_new(&application).unwrap();
        let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
        let _published = publish(&mut host, &session);
        host.backend.pending_cleanup = true;
        let _request = request(
            &mut host,
            &session,
            &application,
            SaveIntent::SaveAs(path("superseded")),
        );
        let published = publish(&mut host, &session);
        let RecoveryCleanup::Failed { id, .. } = published.cleanup.into_iter().next().unwrap()
        else {
            panic!("pending cleanup");
        };
        host.backend.uncertain_write = uncertain;
        host.backend.pending_write_cleanup = !uncertain;
        let _request = request(&mut host, &session, &application, SaveIntent::Autosave);
        let cause = host.publish_next(&session).unwrap_err().cause;
        let superseded = match cause {
            SaveError::RecoveryUncertain { superseded, .. } if uncertain => superseded,
            SaveError::RecoveryCleanupPending { superseded, .. } if !uncertain => superseded,
            other => panic!("unexpected failure: {other:?}"),
        };
        assert_eq!(superseded, Some(id));
        assert_eq!(host.pending_cleanup().count(), 0);
    }
}

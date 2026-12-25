//! Leases, tickets and captures that pin payloads.
use super::*;

#[test]
fn dry_run_classifies_current_history_and_exclusive_orphan_without_pinning_it() {
    let mut core = core();
    let id = import(&mut core, 0.25);
    let live = plan(&core);
    assert_eq!(
        live.entries()[0].status(),
        AssetCollectionStatus::CurrentAndHistory
    );
    assert_eq!(
        collected(core.collect_assets(live)).released_count().get(),
        0
    );
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    assert_eq!(
        plan(&core).entries()[0].status(),
        AssetCollectionStatus::CurrentDocument
    );
    remove_references(&mut core);
    assert_eq!(
        plan(&core).entries()[0].status(),
        AssetCollectionStatus::RetainedHistory
    );
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    let before = core.snapshot();
    let state = core.history_state().unwrap();
    let epoch = core.preparation_epoch;
    let first = plan(&core);
    let second = plan(&core);
    assert_eq!(first.entries()[0].id(), id);
    assert_eq!(
        first.entries()[0].status(),
        AssetCollectionStatus::Candidate
    );
    assert_eq!(
        second.entries()[0].status(),
        AssetCollectionStatus::Candidate
    );
    assert_eq!(core.preparation_epoch, epoch);
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
    let report = collected(core.collect_assets(first));
    assert_eq!(report.released_count().get(), 1);
    assert_eq!(report.released_bytes().as_u64(), 1_048_600);
    assert_eq!(
        report.entries()[0].status(),
        AssetCollectionStatus::Reclaimed
    );
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert_eq!(core.history_state().unwrap(), state);
    assert_eq!(core.history_position().get(), 0);
    assert!(core.history().is_empty());
    assert_eq!(core.owner.admitted_assets().entry_count(), 0);
    assert!(matches!(
        core.collect_assets(second),
        AssetCollectionOutcome::Refused(AssetCollectionError::StalePreparation)
    ));
}

#[test]
fn external_snapshot_and_lease_pins_defer_credit_until_their_last_drop() {
    let mut core = core();
    let id = import(&mut core, 0.25);
    let pin = core.snapshot();
    let lease = pin.assets().lease(id, AssetEncoding::PcmF32LeV1).unwrap();
    let address = lease.asset().bytes().as_ptr();
    remove_references(&mut core);
    let _trim = core.trim_history(HistoryUnitCount::new(2)).unwrap();
    assert_eq!(
        plan(&core).entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    let epoch = core.preparation_epoch;
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_count()
            .get(),
        0
    );
    assert_eq!(core.preparation_epoch, epoch);
    drop(pin);
    assert_eq!(lease.asset().bytes().as_ptr(), address);
    assert_eq!(
        plan(&core).entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    drop(lease);
    let report = collected(core.collect_assets(plan(&core)));
    assert_eq!(report.released_bytes().as_u64(), 1_048_600);
}

#[test]
fn owner_drop_before_external_pin_preserves_the_original_blob() {
    let mut core = core();
    let id = import(&mut core, 0.25);
    let pin = core.snapshot();
    remove_references(&mut core);
    let _trim = core.trim_history(HistoryUnitCount::new(2)).unwrap();
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_bytes()
            .as_u64(),
        0
    );
    drop(core);
    assert_eq!(
        pin.assets()
            .get(id, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .len(),
        1_048_600
    );
}

#[test]
fn new_preparation_pin_after_dry_run_defers_release_and_preserves_its_capability() {
    let mut core = core();
    let _id = orphan(&mut core);
    let before = plan(&core);
    assert_eq!(
        before.entries()[0].status(),
        AssetCollectionStatus::Candidate
    );
    let prepared = core
        .prepare(core.snapshot().revision().expected(), pitch(&core))
        .unwrap();
    let epoch = core.preparation_epoch;
    let report = collected(core.collect_assets(before));
    assert_eq!(
        report.entries()[0].status(),
        AssetCollectionStatus::DeferredCandidate
    );
    assert_eq!(report.released_bytes().as_u64(), 0);
    assert_eq!(core.preparation_epoch, epoch);
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_count()
            .get(),
        1
    );
}

#[test]
fn dropping_a_pin_does_not_expand_an_old_plans_authorized_candidates() {
    let mut core = core();
    let id = import(&mut core, 0.25);
    let pin = core.snapshot();
    remove_references(&mut core);
    let _trim = core.trim_history(HistoryUnitCount::new(2)).unwrap();
    let old = plan(&core);
    assert_eq!(
        old.entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    drop(pin);
    assert_eq!(
        collected(core.collect_assets(old)).released_count().get(),
        0
    );
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
    let current = plan(&core);
    assert_eq!(current.entries()[0].id(), id);
    assert_eq!(
        collected(core.collect_assets(current))
            .released_count()
            .get(),
        1
    );
}

#[test]
fn an_actual_compilation_ticket_pins_its_source_across_reference_removal_and_trim() {
    let mut core = core();
    let id = import(&mut core, 0.25);
    let sample = core.snapshot().document().data().sampling.samples()[0].id();
    let mut service = ApplicationService::<()>::new(core);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(
        ticket
            .snapshot()
            .assets()
            .get(id, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .len(),
        1_048_600
    );
    let prepared = service
        .prepare(
            service.read().snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Sample(sample))),
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("delete refused")
    };
    assert_eq!(
        reserved.publish().schedule().operation().effect(),
        OperationEffect::Complete
    );
    let _trim = service.trim_history(HistoryUnitCount::new(2)).unwrap();
    let pending = service
        .prepare_asset_collection(service.read().snapshot().revision().expected(), limits())
        .unwrap();
    assert_eq!(
        pending.entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    assert_eq!(
        collected(service.collect_assets(pending))
            .released_count()
            .get(),
        0
    );
    let _completion = service.finish_compilation(ticket, Ok(())).unwrap();
    let ready = service
        .prepare_asset_collection(service.read().snapshot().revision().expected(), limits())
        .unwrap();
    assert_eq!(
        collected(service.collect_assets(ready))
            .released_count()
            .get(),
        1
    );
}

#[test]
fn a_mixed_candidate_set_releases_only_the_still_exclusive_payload() {
    let mut core = core();
    let first = import(&mut core, 0.25);
    let second = import(&mut core, 0.5);
    let removals = core
        .snapshot()
        .document()
        .data()
        .sampling
        .samples()
        .iter()
        .map(|sample| ProjectOperation::Delete(DeleteEntity::Sample(sample.id())))
        .collect();
    assert_eq!(
        core.execute(
            core.snapshot().revision().expected(),
            AtomicEdit::new(removals)
        )
        .unwrap()
        .effect(),
        OperationEffect::Complete
    );
    let _trim = core.trim_history(HistoryUnitCount::new(3)).unwrap();
    let before_pin = plan(&core);
    assert!(
        before_pin
            .entries()
            .iter()
            .all(|entry| entry.status() == AssetCollectionStatus::Candidate)
    );
    let pin = core
        .owner
        .admitted_assets()
        .lease(first, AssetEncoding::PcmF32LeV1)
        .unwrap();
    let report = collected(core.collect_assets(before_pin));
    assert_eq!(report.released_count().get(), 1);
    assert_eq!(report.released_bytes().as_u64(), 1_048_600);
    assert_eq!(
        report
            .entries()
            .iter()
            .find(|entry| entry.id() == first)
            .unwrap()
            .status(),
        AssetCollectionStatus::DeferredCandidate
    );
    assert_eq!(
        report
            .entries()
            .iter()
            .find(|entry| entry.id() == second)
            .unwrap()
            .status(),
        AssetCollectionStatus::Reclaimed
    );
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
    drop(pin);
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_count()
            .get(),
        1
    );
}

#[test]
fn canonical_capture_pins_removed_pcm_through_trim_collection_and_rollback() {
    let mut core = core();
    let id = import(&mut core, 0.25);
    let capture = core
        .capture(
            core.snapshot().revision().expected(),
            SnapshotStorageBytes::new(u64::MAX),
        )
        .unwrap();
    let original = capture
        .snapshot()
        .assets()
        .get(id, AssetEncoding::PcmF32LeV1)
        .unwrap()
        .bytes()
        .as_ptr();
    remove_references(&mut core);
    let count = core.history_position().get();
    let _trim = core.trim_history(HistoryUnitCount::new(count)).unwrap();
    let request = plan(&core);
    assert_eq!(
        request.entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    assert_eq!(
        collected(core.collect_assets(request))
            .released_count()
            .get(),
        0
    );
    let prepared = core
        .prepare_rollback(core.snapshot().revision().expected(), &capture)
        .unwrap();
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        core.snapshot()
            .assets()
            .get(id, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .as_ptr(),
        original
    );
    drop(capture);
    assert!(matches!(
        plan(&core).entries()[0].status(),
        AssetCollectionStatus::CurrentAndHistory
    ));
}

#[test]
fn portable_export_images_pin_only_their_selected_asset_closure_until_drop() {
    use crate::sampling::{SourceProvenancePolicy, prepare_portable_project};
    for policy in [
        SourceProvenancePolicy::Preserve,
        SourceProvenancePolicy::Redact,
    ] {
        let mut core = core();
        let pcm = CanonicalAsset::from_pcm(
            PcmShape::new(
                SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
                SourceChannelCount::try_from(1).unwrap(),
                SourceFrameCount::try_from(4).unwrap(),
            ),
            &[0.125, -0.25, 0.5, -0.75],
        )
        .unwrap();
        let pcm_id = pcm.id();
        let raw = b"private source metadata";
        let original = CanonicalAsset::from_bytes(
            AssetEncoding::SourceBytesV1,
            raw.to_vec().into_boxed_slice(),
        )
        .unwrap();
        let original_id = original.id();
        let import = PcmSampleImport::new(
            pcm,
            Some(original),
            SampleImportMetadata {
                name: "Portable source".into(),
                description: String::new(),
                defaults: SampleDefaults::new(None, None, None).unwrap(),
                source: SampleSource::new(
                    SampleOrigin::Imported {
                        path_hint: Some("/private/source.wav".into()),
                    },
                    Some(original_id),
                ),
            },
            None,
        )
        .unwrap();
        {
            let result = core
                .execute(
                    core.snapshot().revision().expected(),
                    AtomicEdit::single(ProjectOperation::ImportPcmSample(import)),
                )
                .unwrap();
            assert_eq!(result.effect(), OperationEffect::Complete);
        }
        let snapshot = core.snapshot();
        let image = prepare_portable_project(
            snapshot.document().candidate(),
            snapshot.assets(),
            policy,
            SnapshotStorageBytes::new(64 * 1024 * 1024),
        )
        .unwrap();
        drop(snapshot);
        remove_references(&mut core);
        let count = core.history_position().get();
        let _trim = core.trim_history(HistoryUnitCount::new(count)).unwrap();
        let request = plan(&core);
        let status = |id| {
            request
                .entries()
                .iter()
                .find(|entry| entry.id() == id)
                .unwrap()
                .status()
        };
        assert_eq!(status(pcm_id), AssetCollectionStatus::PinnedOrphan);
        assert_eq!(
            status(original_id),
            match policy {
                SourceProvenancePolicy::Preserve => AssetCollectionStatus::PinnedOrphan,
                SourceProvenancePolicy::Redact => AssetCollectionStatus::Candidate,
            }
        );
        let first = collected(core.collect_assets(request));
        assert_eq!(
            first.released_bytes().as_u64(),
            match policy {
                SourceProvenancePolicy::Preserve => 0,
                SourceProvenancePolicy::Redact => u64::try_from(raw.len()).unwrap(),
            }
        );
        assert_eq!(
            image
                .assets()
                .get(pcm_id, AssetEncoding::PcmF32LeV1)
                .unwrap()
                .bytes()
                .len(),
            40
        );
        drop(image);
        let last = collected(core.collect_assets(plan(&core)));
        assert_eq!(
            last.released_bytes().as_u64(),
            40 + match policy {
                SourceProvenancePolicy::Preserve => u64::try_from(raw.len()).unwrap(),
                SourceProvenancePolicy::Redact => 0,
            }
        );
        assert!(plan(&core).entries().is_empty());
    }
}

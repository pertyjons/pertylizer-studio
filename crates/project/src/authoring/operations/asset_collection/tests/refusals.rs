//! Stale plans, epochs and storage limits.
use super::*;

pub(super) fn limits() -> AssetCollectionLimits {
    AssetCollectionLimits {
        entries: AssetCollectionEntryCount::new(16),
        storage: SnapshotStorageBytes::new(4096),
    }
}

#[test]
fn actual_collection_fences_an_old_noop_without_changing_canonical_revision() {
    let mut core = core();
    let _id = orphan(&mut core);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), AtomicEdit::new(vec![]))
        .unwrap();
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_count()
            .get(),
        1
    );
    assert_eq!(core.snapshot().revision(), before.revision());
    let result = core.finish_preparation(prepared).unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::StalePreparation
    );
}

#[test]
fn foreign_plan_with_equal_public_revision_and_digest_is_returned_unchanged() {
    let mut source = core();
    let source_id = orphan(&mut source);
    let source_plan = plan(&source);
    let mut other = core();
    let other_id = orphan(&mut other);
    assert_eq!(source_id, other_id);
    assert_eq!(source.snapshot().revision(), other.snapshot().revision());
    assert_eq!(source.preparation_epoch, other.preparation_epoch);
    // Identical public headers and digests do not substitute owner provenance.
    let before = other.snapshot();
    let AssetCollectionOutcome::Foreign(returned) = other.collect_assets(source_plan) else {
        panic!("foreign plan lost")
    };
    assert_eq!(returned.entries()[0].id(), source_id);
    assert_eq!(other.snapshot().revision(), before.revision());
    assert_eq!(other.owner.admitted_assets().entry_count(), 1);
    assert_eq!(
        collected(source.collect_assets(returned))
            .released_count()
            .get(),
        1
    );
}

#[test]
fn stale_revision_and_reclamation_epoch_refuse_without_registry_mutation() {
    let mut core = core();
    let _id = orphan(&mut core);
    let old = plan(&core);
    let result = core
        .execute(core.snapshot().revision().expected(), pitch(&core))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(matches!(
        core.collect_assets(old),
        AssetCollectionOutcome::Refused(AssetCollectionError::Revision(_))
    ));
    let old = plan(&core);
    let before = core.snapshot();
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    assert_eq!(core.snapshot().revision(), before.revision());
    assert!(matches!(
        core.collect_assets(old),
        AssetCollectionOutcome::Refused(AssetCollectionError::StalePreparation)
    ));
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
}

#[test]
fn report_exact_storage_limits_and_allocation_failures_preserve_every_owner() {
    let mut core = core();
    let _id = orphan(&mut core);
    let quote = plan(&core).storage_bytes();
    let exact = AssetCollectionLimits {
        storage: quote,
        ..limits()
    };
    assert_eq!(
        core.prepare_asset_collection(core.snapshot().revision().expected(), exact)
            .unwrap()
            .storage_bytes(),
        quote
    );
    for restriction in [
        AssetCollectionLimits {
            storage: SnapshotStorageBytes::new(quote.as_u64() - 1),
            ..limits()
        },
        AssetCollectionLimits {
            entries: AssetCollectionEntryCount::new(0),
            ..limits()
        },
    ] {
        assert!(matches!(
            core.prepare_asset_collection(core.snapshot().revision().expected(), restriction),
            Err(AssetCollectionError::ReportLimit)
        ));
    }
    assert!(matches!(
        core.prepare_asset_collection_with(
            core.snapshot().revision().expected(),
            limits(),
            |entries, _| entries.try_reserve_exact(usize::MAX)
        ),
        Err(AssetCollectionError::ReportAllocation(_))
    ));
    assert!(matches!(
        core.prepare_asset_collection_with(
            core.snapshot().revision().expected(),
            exact,
            |entries, count| entries.try_reserve_exact(count + 1)
        ),
        Err(AssetCollectionError::ReportLimit)
    ));
    assert!(matches!(
        core.prepare_asset_collection_with(
            core.snapshot().revision().expected(),
            exact,
            |_, _| Ok(())
        ),
        Err(AssetCollectionError::ReportLimit)
    ));
    assert!(report_storage(usize::MAX).is_err());
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_count()
            .get(),
        1
    );
}

#[test]
fn epoch_exhaustion_preserves_registry_and_noop_collection_keeps_work_valid() {
    let mut core = core();
    let _id = orphan(&mut core);
    core.preparation_epoch = PreparationEpoch::EXHAUSTED;
    let old = plan(&core);
    assert!(matches!(
        core.collect_assets(old),
        AssetCollectionOutcome::Refused(AssetCollectionError::EpochExhausted)
    ));
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
    let prepared = core
        .prepare(core.snapshot().revision().expected(), pitch(&core))
        .unwrap();
    let pinned = plan(&core);
    assert_eq!(
        pinned.entries()[0].status(),
        AssetCollectionStatus::PinnedOrphan
    );
    assert_eq!(
        collected(core.collect_assets(pinned))
            .released_count()
            .get(),
        0
    );
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
}

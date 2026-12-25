use super::*;
use crate::{
    assets::{
        AssetEncoding, CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{
        application::{ApplicationReservation, ApplicationService},
        operations::{
            AtomicEdit, DeleteEntity, DiagnosticCode, HistoryUnitCount, OperationEffect,
            PcmSampleImport, ProjectOperation, SampleImportMetadata,
        },
    },
    sampling::{SampleDefaults, SampleOrigin, SampleSource},
};

mod pins;
mod refusals;
use refusals::*;

fn core() -> ApplicationCore {
    let mut core = crate::authoring::operations::tests::core();
    core.limits.retained_asset_bytes = RetainedAssetByteCount::new(32 * 1024 * 1024);
    core.limits.preparation_bytes = super::super::PreparationByteCount::new(128 * 1024 * 1024);
    let snapshot = core.snapshot();
    let owner = crate::authoring::revision::OpenInstanceRegistry::new(
        crate::authoring::revision::OpenInstanceCount::new(1),
    )
    .open_with(
        snapshot.document().data().clone(),
        snapshot.assets().clone(),
        |bytes| {
            bytes.fill(99);
            Ok(())
        },
    )
    .unwrap();
    ApplicationCore::new(owner, core.limits).unwrap()
}
fn import(core: &mut ApplicationCore, value: f32) -> AssetId {
    let (id, edit) = imported(value);
    let result = core
        .execute(core.snapshot().revision().expected(), edit)
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    id
}
fn imported(value: f32) -> (AssetId, AtomicEdit) {
    let pcm = CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(262_144).unwrap(),
        ),
        &vec![value; 262_144],
    )
    .unwrap();
    let id = pcm.id();
    let edit = AtomicEdit::single(ProjectOperation::ImportPcmSample(
        PcmSampleImport::new(
            pcm,
            None,
            SampleImportMetadata {
                name: "Collection PCM".into(),
                description: String::new(),
                defaults: SampleDefaults::new(None, None, None).unwrap(),
                source: SampleSource::new(SampleOrigin::Imported { path_hint: None }, None),
            },
            None,
        )
        .unwrap(),
    ));
    (id, edit)
}
fn remove_references(core: &mut ApplicationCore) {
    let snapshot = core.snapshot();
    let sample = snapshot.document().data().sampling.samples()[0].id();
    let result = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Sample(sample))),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
}
fn orphan(core: &mut ApplicationCore) -> AssetId {
    let id = import(core, 0.25);
    remove_references(core);
    let _trim = core.trim_history(HistoryUnitCount::new(2)).unwrap();
    id
}
fn plan(core: &ApplicationCore) -> AssetCollectionPlan {
    core.prepare_asset_collection(core.snapshot().revision().expected(), limits())
        .unwrap()
}
fn collected(outcome: AssetCollectionOutcome) -> AssetCollectionReport {
    let AssetCollectionOutcome::Collected(report) = outcome else {
        panic!("collection refused: {outcome:?}")
    };
    report
}
fn pitch(core: &ApplicationCore) -> AtomicEdit {
    let snapshot = core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    AtomicEdit::single(ProjectOperation::SetNotePitch {
        pattern: pattern.id,
        note: pattern.note_order[0],
        pitch: perty_core::MidiNote::new(62).unwrap(),
    })
}

#[test]
fn released_payload_budget_credit_allows_a_new_distinct_import() {
    let mut core = core();
    core.limits.retained_asset_bytes = RetainedAssetByteCount::new(1_048_600);
    let old_id = orphan(&mut core);
    let refused = core
        .execute(core.snapshot().revision().expected(), imported(0.5).1)
        .unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    let before = core.snapshot();
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_bytes()
            .as_u64(),
        1_048_600
    );
    let new_id = import(&mut core, 0.5);
    assert_ne!(old_id, new_id);
    assert!(
        core.snapshot().document().data().allocation.high_water()
            > before.document().data().allocation.high_water()
    );
}

#[test]
fn collecting_a_zero_byte_original_still_advances_the_preparation_epoch() {
    let mut core = core();
    let pcm = CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(1).unwrap(),
        ),
        &[0.25],
    )
    .unwrap();
    let pcm_id = pcm.id();
    let original =
        CanonicalAsset::from_bytes(AssetEncoding::SourceBytesV1, Vec::new().into_boxed_slice())
            .unwrap();
    let original_id = original.id();
    let import = PcmSampleImport::new(
        pcm,
        Some(original),
        SampleImportMetadata {
            name: "Empty original source".into(),
            description: String::new(),
            defaults: SampleDefaults::new(None, None, None).unwrap(),
            source: SampleSource::new(
                SampleOrigin::Imported { path_hint: None },
                Some(original_id),
            ),
        },
        None,
    )
    .unwrap();
    assert_eq!(
        core.execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import))
        )
        .unwrap()
        .effect(),
        OperationEffect::Complete
    );
    let pin = core
        .snapshot()
        .assets()
        .lease(pcm_id, AssetEncoding::PcmF32LeV1)
        .unwrap();
    remove_references(&mut core);
    let _trim = core.trim_history(HistoryUnitCount::new(2)).unwrap();
    let noop = core
        .prepare(
            core.snapshot().revision().expected(),
            AtomicEdit::new(vec![]),
        )
        .unwrap();
    let epoch = core.preparation_epoch;
    let report = collected(core.collect_assets(plan(&core)));
    assert_eq!(report.released_count().get(), 1);
    assert_eq!(report.released_bytes().as_u64(), 0);
    assert_eq!(
        report
            .entries()
            .iter()
            .find(|entry| entry.id() == original_id)
            .unwrap()
            .status(),
        AssetCollectionStatus::Reclaimed
    );
    assert_ne!(core.preparation_epoch, epoch);
    let result = core.finish_preparation(noop).unwrap();
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::StalePreparation
    );
    assert_eq!(pin.asset().bytes().len(), 28);
}

#[test]
fn collected_bytes_can_be_reimported_with_the_same_asset_id_and_fresh_sample_identity() {
    let mut core = core();
    let id = orphan(&mut core);
    let before = core.snapshot().document().data().allocation.high_water();
    assert_eq!(
        collected(core.collect_assets(plan(&core)))
            .released_count()
            .get(),
        1
    );
    assert_eq!(import(&mut core, 0.25), id);
    assert!(core.snapshot().document().data().allocation.high_water() > before);
    assert_eq!(core.owner.admitted_assets().entry_count(), 1);
    assert_eq!(
        plan(&core).entries()[0].status(),
        AssetCollectionStatus::CurrentAndHistory
    );
}

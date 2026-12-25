//! Actual runtime/job consumer collection controls; no extra snapshot/lease pins.
use perty_project::{
    assets::{
        AssetId, CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{application::ApplicationService, operations::*},
    document::ProjectCandidate,
    sampling::{SampleAsset, SamplingData},
    snapshot_storage::SnapshotStorageBytes,
};

pub(crate) fn large_pcm(data: &mut ProjectCandidate, assets: &mut CanonicalAssets) -> AssetId {
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(131_072).unwrap(),
                ),
                &vec![0.25; 131_072],
            )
            .unwrap(),
        )
        .unwrap();
    let original = &data.sampling.samples()[0];
    let sample = SampleAsset::new(
        original.id(),
        original.name().into(),
        original.description().into(),
        pcm,
        original.defaults(),
        original.source().clone(),
    );
    data.sampling = SamplingData::new(vec![sample], data.sampling.maps().to_vec()).unwrap();
    pcm
}

pub(crate) fn remove_sample_references<P>(service: &mut ApplicationService<P>) {
    let snapshot = service.read().snapshot().clone();
    let data = snapshot.document().data();
    let mut operations = vec![
        ProjectOperation::ResetSong(SongReset {
            name: "No sample references".into(),
            tempo: data.transport.default_tempo,
            meter: data.transport.default_meter,
            master_volume: data.master.volume,
        }),
        ProjectOperation::Editor(EditorEdit::SetFocusedInstrument(None)),
    ];
    operations.extend(
        data.editor
            .layouts
            .iter()
            .map(|v| ProjectOperation::Delete(DeleteEntity::EditorLayout(v.id))),
    );
    operations.extend(
        data.instruments
            .iter()
            .map(|v| ProjectOperation::Delete(DeleteEntity::Instrument(v.id))),
    );
    operations.extend(
        data.sampling
            .maps()
            .iter()
            .map(|v| ProjectOperation::Delete(DeleteEntity::SampleMap(v.id()))),
    );
    operations.extend(
        data.sampling
            .samples()
            .iter()
            .map(|v| ProjectOperation::Delete(DeleteEntity::Sample(v.id()))),
    );
    let edited = service
        .execute(snapshot.revision().expected(), AtomicEdit::new(operations))
        .unwrap();
    assert_eq!(
        edited.operation().effect(),
        OperationEffect::Complete,
        "{:?}",
        edited.operation().diagnostics()
    );
    drop(snapshot);
    let _trimmed = service
        .trim_history(HistoryUnitCount::new(service.history_position().get()))
        .unwrap();
    assert!(service.history().is_empty());
}

pub(crate) fn collect<P>(
    service: &mut ApplicationService<P>,
    id: AssetId,
    expected: AssetCollectionStatus,
) {
    let plan = service
        .prepare_asset_collection(
            service.read().snapshot().revision().expected(),
            AssetCollectionLimits {
                entries: AssetCollectionEntryCount::new(16),
                storage: SnapshotStorageBytes::new(8192),
            },
        )
        .unwrap();
    assert_eq!(
        plan.entries()
            .iter()
            .find(|e| e.id() == id)
            .unwrap()
            .status(),
        expected
    );
    let before: Vec<_> = plan
        .entries()
        .iter()
        .map(|entry| (entry.id(), entry.payload_bytes()))
        .collect();
    let AssetCollectionOutcome::Collected(report) = service.collect_assets(plan) else {
        panic!("collection executes")
    };
    let entry = report.entries().iter().find(|e| e.id() == id).unwrap();
    assert_eq!(
        entry.status(),
        if expected == AssetCollectionStatus::Candidate {
            AssetCollectionStatus::Reclaimed
        } else {
            expected
        }
    );
    assert_eq!(entry.payload_bytes().as_u64(), 524_312);
    // Read the registry again independently of the returned report. No plan
    // owns the original PCM, so this check cannot change its release eligibility.
    let after = service
        .prepare_asset_collection(
            service.read().snapshot().revision().expected(),
            AssetCollectionLimits {
                entries: AssetCollectionEntryCount::new(16),
                storage: SnapshotStorageBytes::new(8192),
            },
        )
        .unwrap();
    if expected == AssetCollectionStatus::Candidate {
        assert!(after.entries().iter().all(|entry| entry.id() != id));
    } else {
        assert_eq!(
            after
                .entries()
                .iter()
                .find(|entry| entry.id() == id)
                .unwrap()
                .status(),
            expected
        );
    }
    let actually_removed: Vec<_> = before
        .iter()
        .filter(|(id, _)| after.entries().iter().all(|entry| entry.id() != *id))
        .collect();
    let released: u64 = actually_removed
        .iter()
        .map(|(_, bytes)| bytes.as_u64())
        .sum();
    assert_eq!(
        report.released_bytes().as_u64(),
        released,
        "only actual registry removal receives credit"
    );
    assert_eq!(report.released_count().get(), actually_removed.len());
}

//! Real staged authoring and private owner validation.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;

use perty_core::midi::MidiNote;
use perty_project::authoring::{
    operations::{
        ApplicationCore, ApplicationLimits, AtomicEdit, CreateTrack, DiagnosticCode,
        DocumentByteCount, HistoryUnitCount, OperationCount, OperationEffect, OperationReservation,
        PreparationByteCount, ProjectOperation, RetainedAssetByteCount,
    },
    revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
};

/// The first note of the pattern at another pitch.
fn replace_pitch(
    pattern: &perty_project::patterns::Pattern,
    pitch: perty_core::midi::MidiNote,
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

fn core(history: usize) -> ApplicationCore {
    core_with_entropy(history, 17)
}
fn core_with_entropy(history: usize, entropy: u8) -> ApplicationCore {
    let (candidate, assets) = canonical_fixture::fixture();
    // Independent registries deliberately mint identical public revision fields.
    // Their private ownership capabilities must nevertheless remain unrelated.
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open_with(candidate, assets, |bytes| {
            bytes.fill(entropy);
            Ok(())
        })
        .unwrap();
    ApplicationCore::new(
        owner,
        ApplicationLimits {
            operations: OperationCount::new(8),
            document_bytes: DocumentByteCount::new(1_000_000),
            history_units: HistoryUnitCount::new(history),
            history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
            preparation_bytes: PreparationByteCount::new(4_000_000),
        },
    )
    .unwrap()
}
fn edit(snapshot: &ProjectSnapshot, pitch: u8) -> AtomicEdit {
    assert!(pitch <= 127);
    let pattern = &snapshot.document().data().patterns[0];
    AtomicEdit::single(replace_pitch(pattern, MidiNote::new(pitch).unwrap()))
}

fn creation() -> AtomicEdit {
    AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Instrument {
        metadata: perty_project::document::TrackMetadata {
            name: "Prepared creation".into(),
            description: String::new(),
            color: perty_project::values::ProjectColor::new([0; 4]),
        },
        instrument: None,
        mix: perty_project::document::TrackPerformanceMix {
            volume: perty_project::sampling::UnitValue::try_from(1.0).unwrap(),
            pan: perty_project::values::Pan::try_from(0.0).unwrap(),
            mute: false,
        },
        sends: vec![],
    }))
}

#[test]
fn prepare_and_abandon_never_publish_but_admission_consumes_its_operation_id() {
    let mut core = core(4);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let admitted = prepared.id();
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert!(core.history().is_empty());
    drop(prepared);
    let result = core
        .execute(before.revision().expected(), edit(&before, 62))
        .unwrap();
    assert_eq!(
        result.id().ordinal().as_u64(),
        admitted.ordinal().as_u64() + 1
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        core.snapshot().document().data().patterns[0].notes[0].pitch,
        MidiNote::new(62).unwrap()
    );
}

#[test]
fn reserved_publish_moves_one_fully_prepared_history_and_result_with_original_id() {
    let mut core = core(1);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let id = prepared.id();
    let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
        panic!("valid prepared candidate was refused");
    };
    let result = reserved.publish();
    assert_eq!(result.id(), id);
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.created().is_empty());
    assert_eq!(core.history().len(), 1);
    assert_eq!(core.history()[0].operation(), id);
    assert_eq!(core.history()[0].before().document(), before.document());
    assert_eq!(
        core.history()[0].after().document(),
        core.snapshot().document()
    );
    assert_eq!(result.result_revision(), core.snapshot().revision());
    let mut expected = before.document().candidate();
    expected.patterns[0].notes[0].pitch = MidiNote::new(61).unwrap();
    assert_eq!(
        core.snapshot().document(),
        &expected.validate(before.assets()).unwrap()
    );
}

#[test]
fn dropping_a_final_reservation_preserves_document_history_and_allocation_floor() {
    let mut core = core(1);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), creation())
        .unwrap();
    let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
        panic!("valid prepared candidate was refused");
    };
    drop(reserved);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert!(core.history().is_empty());
}

#[test]
fn intervening_commit_refuses_stale_preparation_without_another_operation_id_or_effect() {
    let mut core = core(4);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let id = prepared.id();
    let newer = core
        .execute(before.revision().expected(), edit(&before, 62))
        .unwrap();
    let current = core.snapshot();
    let OperationReservation::Refused(refused) = core.reserve(prepared) else {
        panic!("stale prepared candidate was reserved");
    };
    assert_eq!(refused.id(), id);
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.base_revision(), before.revision());
    assert_eq!(refused.result_revision(), current.revision());
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert!(refused.created().is_empty());
    assert!(refused.affected().is_empty());
    assert_eq!(core.history().len(), 1);
    assert_eq!(core.snapshot().document(), current.document());
    let no_op = core
        .execute(current.revision().expected(), edit(&current, 62))
        .unwrap();
    assert_eq!(
        no_op.id().ordinal().as_u64(),
        newer.id().ordinal().as_u64() + 1
    );
}

#[test]
fn equal_public_revisions_never_authorize_foreign_preparations() {
    let mut original = core(4);
    let mut unrelated = core(4);
    let before = original.snapshot();
    let other = unrelated.snapshot();
    assert_eq!(before.revision(), other.revision());
    let prepared = original
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let id = prepared.id();
    let OperationReservation::Foreign(returned) = unrelated.reserve(prepared) else {
        panic!("equal public revision bypassed private ownership");
    };
    assert_eq!(returned.id(), id);
    let OperationReservation::Ready(reserved) = original.reserve(returned) else {
        panic!("foreign submission destroyed the original valid capability");
    };
    drop(reserved);
    assert_eq!(unrelated.snapshot().document(), other.document());
    assert!(unrelated.history().is_empty());
    assert!(original.history().is_empty());
}

#[test]
fn same_base_preparations_share_spare_history_but_only_one_can_publish() {
    let mut core = core(1);
    let before = core.snapshot();
    let mut candidates = (61..=68)
        .map(|pitch| {
            core.prepare(before.revision().expected(), edit(&before, pitch))
                .unwrap()
        })
        .collect::<Vec<_>>();
    let first = candidates.remove(0);
    let OperationReservation::Ready(reserved) = core.reserve(first) else {
        panic!("preparation consumed a history slot before publication");
    };
    assert_eq!(reserved.publish().effect(), OperationEffect::Complete);
    for candidate in candidates {
        let OperationReservation::Refused(result) = core.reserve(candidate) else {
            panic!("a second same-base candidate published");
        };
        assert_eq!(result.effect(), OperationEffect::None);
        assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    }
    assert_eq!(core.history().len(), 1);
    assert_eq!(
        core.snapshot().document().data().patterns[0].notes[0].pitch,
        MidiNote::new(61).unwrap()
    );
}

#[test]
fn no_op_between_prepare_and_publish_preserves_the_reserved_base() {
    let mut core = core(1);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let no_op = core
        .execute(before.revision().expected(), edit(&before, 60))
        .unwrap();
    assert_eq!(no_op.effect(), OperationEffect::None);
    let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
        panic!("no-op incorrectly invalidated preparation");
    };
    assert_eq!(reserved.publish().effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 1);
}

#[test]
fn final_canonical_publication_performs_no_allocation() {
    let mut core = core(4);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
        panic!("valid prepared candidate was refused");
    };
    let mut result_cell = None;
    let allocations = allocation_counter::measure(|| {
        result_cell = Some(reserved.publish());
    });
    assert_eq!(allocations.count_total, 0);
    let result = result_cell.unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.result_revision(), core.snapshot().revision());
}

#[test]
fn stale_prepared_creation_does_not_publish_ids_or_advance_the_allocation_floor() {
    let mut core = core(4);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), creation())
        .unwrap();
    let admitted_id = prepared.id();
    let changed = core
        .execute(before.revision().expected(), edit(&before, 62))
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    let current = core.snapshot();
    let OperationReservation::Refused(result) = core.reserve(prepared) else {
        panic!("stale prepared creation was reserved");
    };
    assert_eq!(result.id(), admitted_id);
    assert_eq!(result.effect(), OperationEffect::None);
    assert!(result.created().is_empty());
    assert!(result.affected().is_empty());
    assert_eq!(core.snapshot().document(), current.document());
    assert_eq!(
        core.snapshot().document().data().allocation,
        before.document().data().allocation
    );
    assert_eq!(core.history().len(), 1);
    let created = core
        .execute(current.revision().expected(), creation())
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);
    assert_eq!(created.created().len(), 1);
    assert_eq!(core.history().len(), 2);
}

#[test]
fn stale_prepared_pcm_import_never_admits_assets_or_sample_entities() {
    use perty_project::{
        assets::{
            AssetEncoding, CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount,
            SourceSampleRate,
        },
        authoring::operations::{PcmSampleImport, SampleImportMetadata},
        sampling::{SampleDefaults, SampleOrigin, SampleSource},
    };
    let pcm = CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(perty_core::units::DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(4).unwrap(),
        ),
        &[0.25, -0.5, 0.0, 1.0],
    )
    .unwrap();
    let asset_id = pcm.id();
    let imported = PcmSampleImport::new(
        pcm,
        None,
        SampleImportMetadata {
            name: "Prepared PCM".into(),
            description: "Retain exact original frames".into(),
            defaults: SampleDefaults::new(Some(MidiNote::A4), None, None).unwrap(),
            source: SampleSource::new(SampleOrigin::Recorded {}, None),
        },
        None,
    )
    .unwrap();
    let request = AtomicEdit::single(ProjectOperation::ImportPcmSample(imported));
    let mut core = core(4);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), request.clone())
        .unwrap();
    let changed = core
        .execute(before.revision().expected(), edit(&before, 62))
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    let current = core.snapshot();
    let OperationReservation::Refused(refused) = core.reserve(prepared) else {
        panic!("stale prepared PCM import was reserved");
    };
    assert_eq!(refused.effect(), OperationEffect::None);
    assert!(refused.created().is_empty());
    assert_eq!(core.snapshot().document(), current.document());
    assert!(
        core.snapshot()
            .assets()
            .get(asset_id, AssetEncoding::PcmF32LeV1)
            .is_err()
    );
    assert_eq!(core.history().len(), 1);
    let admitted = core
        .execute(current.revision().expected(), request)
        .unwrap();
    assert_eq!(admitted.effect(), OperationEffect::Complete);
    assert_eq!(admitted.created().len(), 1);
    assert!(
        core.snapshot()
            .assets()
            .get(asset_id, AssetEncoding::PcmF32LeV1)
            .is_ok()
    );
    assert_eq!(core.history().len(), 2);
}

#[test]
fn wrong_expected_instance_is_an_ordinary_receiver_admitted_none_result() {
    let mut receiver = core_with_entropy(4, 17);
    let foreign = core_with_entropy(4, 18).snapshot();
    let before = receiver.snapshot();
    let result = receiver
        .execute(foreign.revision().expected(), edit(&before, 61))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::ForeignInstance
    );
    assert_eq!(result.id().instance(), before.revision().instance());
    assert_eq!(result.base_revision(), before.revision());
    assert_eq!(result.result_revision(), before.revision());
}

//! Real staged authoring, private owner validation and deferred runtime scheduling.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;

use perty_core::MidiNote;
use perty_project::authoring::{
    application::{ApplicationReservation, ApplicationService},
    compilation::CoordinatorError,
    copy::{CopyChoiceCount, CopyEntityCount},
    operations::{
        ApplicationCore, ApplicationLimits, AtomicEdit, CompileImpact, CreateTrack, DiagnosticCode,
        DocumentByteCount, HistoryUnitCount, OperationCount, OperationEffect, OperationReservation,
        PreparationByteCount, ProjectOperation, RetainedAssetByteCount,
    },
    revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
};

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
            copy_entities: CopyEntityCount::new(4096),
            copy_choices: CopyChoiceCount::new(4096),
        },
    )
    .unwrap()
}
fn edit(snapshot: &ProjectSnapshot, pitch: u8) -> AtomicEdit {
    assert!(pitch <= 127);
    let pattern = &snapshot.document().data().patterns[0];
    AtomicEdit::single(ProjectOperation::SetNotePitch {
        pattern: pattern.id,
        note: pattern.note_order[0],
        pitch: MidiNote::new(pitch).unwrap(),
    })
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
    assert_eq!(prepared.source().document(), before.document());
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
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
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
    assert_eq!(refused.compile_impact(), CompileImpact::None);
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
    assert_eq!(returned.source().revision(), before.revision());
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
fn service_retains_actual_canonical_result_before_runtime_scheduling() {
    let mut service = ApplicationService::<()>::new(core(4));
    let before = service.read();
    let revision = before.snapshot().revision();
    let prepared = service
        .prepare(revision.expected(), edit(before.snapshot(), 61))
        .unwrap();
    assert_eq!(service.read().snapshot().revision(), revision);
    assert_eq!(service.read().runtime().editing(), revision);
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid service preparation was refused");
    };
    let mut published_cell = None;
    let allocations = allocation_counter::measure(|| {
        published_cell = Some(reserved.publish());
    });
    assert_eq!(allocations.count_total, 0);
    let published = published_cell.unwrap();
    assert_eq!(published.operation().effect(), OperationEffect::Complete);
    let (operation, scheduling) = published.into_parts();
    assert_eq!(
        scheduling.observation().editing(),
        operation.result_revision()
    );
    // Reserved result cell, with ownership moved before calling runtime code.
    let mut retained_result = None;
    assert!(retained_result.replace(operation).is_none());
    let outcome = scheduling.schedule();
    let result = retained_result.unwrap();
    assert!(outcome.scheduling_failure().is_none());
    assert_eq!(outcome.runtime().editing(), result.result_revision());
    assert_eq!(
        service.read().snapshot().revision(),
        result.result_revision()
    );
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().revision(), result.result_revision());
    assert_eq!(service.history().len(), 1);
}

#[test]
fn retired_runtime_retains_complete_authoring_and_schedules_latest_capture_on_restart() {
    let mut service = ApplicationService::<()>::new(core(4));
    service.observe_session_ended().unwrap();
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("document preparation depends on a live runtime session");
    };
    let (operation, scheduling) = reserved.publish().into_parts();
    let id = operation.id();
    let mut retained_result = None;
    assert!(retained_result.replace(operation).is_none());
    let outcome = scheduling.schedule();
    assert!(outcome.scheduling_failure().is_none());
    assert!(outcome.runtime().is_ended());
    let retained = retained_result.unwrap();
    assert_eq!(retained.id(), id);
    assert_eq!(retained.effect(), OperationEffect::Complete);
    assert_eq!(
        service.read().snapshot().revision(),
        retained.result_revision()
    );
    assert_eq!(service.history().len(), 1);
    assert!(matches!(
        service.begin_compilation(),
        Err(CoordinatorError::SessionEnded)
    ));
    let _session = service.begin_session().unwrap();
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().revision(), retained.result_revision());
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
fn stale_service_preparation_never_schedules_its_unpublished_candidate() {
    let mut service = ApplicationService::<()>::new(core(4));
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let id = prepared.id();
    let newer = service
        .execute(before.revision().expected(), edit(&before, 62))
        .unwrap();
    let ApplicationReservation::Refused(refused) = service.reserve(prepared) else {
        panic!("stale service preparation was reserved");
    };
    assert_eq!(refused.operation().id(), id);
    assert_eq!(refused.operation().effect(), OperationEffect::None);
    assert_eq!(
        refused.runtime().editing(),
        newer.operation().result_revision()
    );
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(
        ticket.snapshot().revision(),
        newer.operation().result_revision()
    );
    assert_eq!(
        ticket.snapshot().document().data().patterns[0].notes[0].pitch,
        MidiNote::new(62).unwrap()
    );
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
            SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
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

fn controls(snapshot: &ProjectSnapshot) -> AtomicEdit {
    let perty_project::document::Track::Instrument(track) = &snapshot.document().data().tracks[0]
    else {
        panic!("fixture track role changed");
    };
    let mut mix = track.mix.clone();
    mix.volume = perty_project::sampling::UnitValue::try_from(0.5).unwrap();
    AtomicEdit::single(ProjectOperation::Track(
        perty_project::authoring::operations::TrackEdit::SetMix {
            track: track.id,
            mix,
        },
    ))
}
fn editor(snapshot: &ProjectSnapshot) -> AtomicEdit {
    AtomicEdit::single(ProjectOperation::Editor(
        perty_project::authoring::operations::EditorEdit::SetNoteLane {
            note: snapshot.document().data().patterns[0].note_order[0],
            lane: Some(perty_project::editor::VoiceLaneIndex::new(1)),
        },
    ))
}
fn activate<P>(service: &mut ApplicationService<P>, plan: P) -> P {
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        service.finish_compilation(ticket, Ok(plan)).unwrap(),
        perty_project::authoring::compilation::CompilationCompletion::Prepared
    ));
    let request = service.take_activation().unwrap().unwrap();
    let (plan, token) = request.into_parts();
    service.confirm_activation(token).unwrap();
    plan
}

#[test]
fn dropping_published_plan_handoff_preserves_editing_and_plan_impact_before_later_controls() {
    let mut service = ApplicationService::<()>::new(core(8));
    activate(&mut service, ());
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid reservation refused");
    };
    let published = reserved.publish();
    let committed = published.operation().result_revision();
    drop(published);
    assert_eq!(service.read().runtime().editing(), committed);
    assert_eq!(service.read().runtime().audible(), Some(before.revision()));
    assert!(service.begin_compilation().unwrap().is_none());
    let current = service.read().snapshot().clone();
    let next = service
        .execute(current.revision().expected(), controls(&current))
        .unwrap();
    assert_eq!(next.operation().compile_impact(), CompileImpact::Controls);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
    assert_eq!(
        ticket.snapshot().revision(),
        next.operation().result_revision()
    );
}

#[test]
fn dropping_only_scheduling_token_preserves_plan_impact_before_later_editor_none() {
    let mut service = ApplicationService::<()>::new(core(8));
    activate(&mut service, ());
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid reservation refused");
    };
    let (actual, scheduling) = reserved.publish().into_parts();
    assert_eq!(scheduling.observation().editing(), actual.result_revision());
    drop(scheduling);
    let current = service.read().snapshot().clone();
    let next = service
        .execute(current.revision().expected(), editor(&current))
        .unwrap();
    assert_eq!(next.operation().compile_impact(), CompileImpact::None);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
    assert_eq!(
        ticket.snapshot().revision(),
        next.operation().result_revision()
    );
}

struct DropProbe(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn canonical_observation_never_drops_old_prepared_plan_and_cold_activation_refuses_it() {
    let drops = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut service = ApplicationService::<DropProbe>::new(core(8));
    let old = service.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        service
            .finish_compilation(old, Ok(DropProbe(drops.clone())))
            .unwrap(),
        perty_project::authoring::compilation::CompilationCompletion::Prepared
    ));
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid reservation refused");
    };
    let mut published = None;
    let allocations = allocation_counter::measure(|| {
        published = Some(reserved.publish());
    });
    assert_eq!(allocations.count_total, 0);
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
    drop(published);
    assert!(service.take_activation().unwrap().is_none());
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn dropped_plan_handoff_supersedes_old_inflight_result_without_installing_it() {
    let mut service = ApplicationService::<()>::new(core(8));
    let old = service.begin_compilation().unwrap().unwrap();
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid reservation refused");
    };
    drop(reserved.publish());
    assert!(matches!(
        service.finish_compilation(old, Ok(())).unwrap(),
        perty_project::authoring::compilation::CompilationCompletion::Superseded(Ok(()))
    ));
    assert!(service.take_activation().unwrap().is_none());
    let current = service.read().snapshot().clone();
    let changed = service
        .execute(current.revision().expected(), editor(&current))
        .unwrap();
    assert_eq!(changed.operation().compile_impact(), CompileImpact::None);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
    assert_eq!(
        ticket.snapshot().revision(),
        changed.operation().result_revision()
    );
}

#[test]
fn old_installing_ack_stays_truthful_and_does_not_clear_dropped_new_plan_requirement() {
    let mut service = ApplicationService::<()>::new(core(8));
    let old = service.begin_compilation().unwrap().unwrap();
    let old_revision = old.snapshot().revision();
    assert!(matches!(
        service.finish_compilation(old, Ok(())).unwrap(),
        perty_project::authoring::compilation::CompilationCompletion::Prepared
    ));
    let (_plan, token) = service.take_activation().unwrap().unwrap().into_parts();
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid reservation refused");
    };
    let published = reserved.publish();
    let committed = published.operation().result_revision();
    drop(published);
    service.confirm_activation(token).unwrap();
    assert_eq!(service.read().runtime().audible(), Some(old_revision));
    assert_eq!(service.read().runtime().editing(), committed);
    let current = service.read().snapshot().clone();
    let next = service
        .execute(current.revision().expected(), controls(&current))
        .unwrap();
    assert_eq!(next.operation().compile_impact(), CompileImpact::Controls);
    assert_eq!(
        service
            .begin_compilation()
            .unwrap()
            .unwrap()
            .compile_impact(),
        CompileImpact::Plan
    );
}

#[test]
fn truly_foreign_service_reservation_returns_original_capability_and_no_fabricated_result() {
    let mut original = ApplicationService::<()>::new(core_with_entropy(4, 17));
    let mut unrelated = ApplicationService::<()>::new(core_with_entropy(4, 18));
    let before = original.read().snapshot().clone();
    let other = unrelated.read().snapshot().clone();
    assert_ne!(before.revision().instance(), other.revision().instance());
    let prepared = original
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let id = prepared.id();
    let ApplicationReservation::Foreign(returned) = unrelated.reserve(prepared) else {
        panic!("foreign capability became a receiver result");
    };
    assert_eq!(returned.id(), id);
    assert_eq!(returned.source().revision(), before.revision());
    assert_eq!(id.instance(), before.revision().instance());
    assert_eq!(unrelated.read().snapshot().revision(), other.revision());
    let OperationEffect::None = unrelated
        .execute(other.revision().expected(), edit(&other, 60))
        .unwrap()
        .operation()
        .effect()
    else {
        panic!("fixture no-op published");
    };
    let ApplicationReservation::Ready(reserved) = original.reserve(returned) else {
        panic!("original capability was consumed");
    };
    let actual = reserved.publish().schedule();
    assert_eq!(actual.operation().id(), id);
    assert_eq!(actual.operation().base_revision().instance(), id.instance());
    assert_eq!(actual.operation().effect(), OperationEffect::Complete);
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

#[test]
fn repeated_editor_edits_do_not_supersede_a_pending_runtime_compile_or_install() {
    use perty_project::authoring::compilation::CompilationCompletion;
    let mut service = ApplicationService::<()>::new(core(64));
    let ticket = service.begin_compilation().unwrap().unwrap();
    let compiled = ticket.snapshot().revision();
    for lane in 2..22 {
        let before = service.read().snapshot().clone();
        let edit = AtomicEdit::single(ProjectOperation::Editor(
            perty_project::authoring::operations::EditorEdit::SetNoteLane {
                note: before.document().data().patterns[0].note_order[0],
                lane: Some(perty_project::editor::VoiceLaneIndex::new(lane)),
            },
        ));
        let result = service.execute(before.revision().expected(), edit).unwrap();
        assert_eq!(result.operation().effect(), OperationEffect::Complete);
        assert_eq!(result.operation().compile_impact(), CompileImpact::None);
        assert_eq!(service.read().runtime().compiling(), Some(compiled));
        assert_eq!(service.read().runtime().queued(), None);
    }
    assert!(matches!(
        service.finish_compilation(ticket, Ok(())).unwrap(),
        CompilationCompletion::Prepared
    ));
    let before = service.read().snapshot().clone();
    let _result = service
        .execute(before.revision().expected(), editor(&before))
        .unwrap();
    let (_, token) = service.take_activation().unwrap().unwrap().into_parts();
    let before = service.read().snapshot().clone();
    let _result = service
        .execute(before.revision().expected(), editor(&before))
        .unwrap();
    service.confirm_activation(token).unwrap();
    assert_eq!(service.read().runtime().audible(), Some(compiled));
    assert!(!service.read().runtime().scheduling_deferred());
    assert!(service.begin_compilation().unwrap().is_none());
}

#[test]
fn dropped_scheduling_handoff_is_observable_and_resumable_without_another_edit() {
    let mut service = ApplicationService::<()>::new(core(8));
    activate(&mut service, ());
    let before = service.read().snapshot().clone();
    let prepared = service
        .prepare(before.revision().expected(), edit(&before, 61))
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("valid reservation refused")
    };
    let published = reserved.publish();
    let changed = published.operation().result_revision();
    drop(published);
    assert!(service.read().runtime().scheduling_deferred());
    assert!(service.begin_compilation().unwrap().is_none());
    service.resume_scheduling().unwrap();
    service.resume_scheduling().unwrap();
    assert!(!service.read().runtime().scheduling_deferred());
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().revision(), changed);
    assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
    assert_eq!(service.history().len(), 1);
}

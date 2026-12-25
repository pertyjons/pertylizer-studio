use super::*;
use crate::authoring::operations::{
    ApplicationCore, AtomicEdit, DiagnosticCode, HistoryDirection, HistoryUnitCount,
    OperationEffect, OperationReservation, ProjectOperation,
};

fn core() -> ApplicationCore {
    crate::authoring::operations::tests::core()
}
fn matching_header_core() -> ApplicationCore {
    use crate::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};
    let core = core();
    let snapshot = core.snapshot();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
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
fn capture(core: &ApplicationCore) -> CanonicalCapture {
    core.capture(
        core.snapshot().revision().expected(),
        SnapshotStorageBytes::new(u64::MAX),
    )
    .unwrap()
}
fn pitch(core: &ApplicationCore, value: u8) -> AtomicEdit {
    let snapshot = core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    AtomicEdit::single(ProjectOperation::SetNotePitch {
        pattern: pattern.id,
        note: pattern.note_order[0],
        pitch: perty_core::MidiNote::new(value).unwrap(),
    })
}
fn commit(core: &mut ApplicationCore, value: u8) {
    assert_eq!(
        core.execute(core.snapshot().revision().expected(), pitch(core, value))
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
}
fn rollback(
    core: &mut ApplicationCore,
    captured: &CanonicalCapture,
) -> super::super::OperationResult {
    let prepared = core
        .prepare_rollback(core.snapshot().revision().expected(), captured)
        .unwrap();
    core.finish_preparation(prepared).unwrap()
}
fn assert_noop(result: &super::super::OperationResult) {
    assert_eq!(result.effect(), OperationEffect::None);
    assert!(
        result.diagnostics().is_empty(),
        "unexpected refusal: {:?}",
        result.diagnostics()
    );
    assert!(result.created().is_empty());
    assert!(result.affected().is_empty());
    assert_eq!(result.compile_impact(), super::super::CompileImpact::None);
    assert_eq!(result.base_revision(), result.result_revision());
}

fn travel(core: &mut ApplicationCore, direction: HistoryDirection) {
    let prepared = core
        .prepare_history(core.snapshot().revision().expected(), direction)
        .unwrap();
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
}

#[test]
fn capture_checks_exact_grant_and_expected_revision_without_admitting_an_operation() {
    let mut core = core();
    let initial = core.snapshot();
    let operation = core.last_operation;
    let captured = capture(&core);
    assert_eq!(core.last_operation, operation);
    assert_eq!(captured.history_state(), core.history_state().unwrap());
    let exact = core
        .capture(initial.revision().expected(), captured.storage_bytes())
        .unwrap();
    assert_eq!(exact.snapshot().document(), initial.document());
    assert!(matches!(
        core.capture(
            initial.revision().expected(),
            SnapshotStorageBytes::new(captured.storage_bytes().as_u64() - 1)
        ),
        Err(CaptureError::StorageLimit)
    ));
    assert_eq!(core.last_operation, operation);
    commit(&mut core, 62);
    assert_eq!(captured.snapshot().revision(), initial.revision());
    assert_eq!(captured.snapshot().document(), initial.document());
    assert!(matches!(
        core.capture(
            initial.revision().expected(),
            SnapshotStorageBytes::new(u64::MAX)
        ),
        Err(CaptureError::Revision(RevisionError::StaleRevision { .. }))
    ));
}

#[test]
fn retained_capture_rolls_back_after_trim_and_is_one_undoable_transaction() {
    let mut core = core();
    let initial = capture(&core);
    commit(&mut core, 62);
    let changed = core.snapshot();
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    let result = rollback(&mut core, &initial);
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.created().is_empty());
    assert_eq!(core.snapshot().document(), initial.snapshot().document());
    assert!(core.snapshot().revision().ordinal() > changed.revision().ordinal());
    assert_ne!(core.history_state().unwrap(), initial.history_state());
    assert_eq!(core.history().len(), 1);
    travel(&mut core, HistoryDirection::Undo);
    assert_eq!(core.snapshot().document(), changed.document());
    travel(&mut core, HistoryDirection::Redo);
    assert_eq!(core.snapshot().document(), initial.snapshot().document());
}

#[test]
fn rollback_preserves_floors_and_fresh_creation_cannot_reuse_an_abandoned_id() {
    use crate::{
        authoring::operations::{CreateTrack, TrackMetadata, TrackPerformanceMix},
        sampling::UnitValue,
        values::{Pan, ProjectColor},
    };
    let create = || {
        AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Instrument {
            metadata: TrackMetadata {
                name: "Capture creation".into(),
                description: String::new(),
                color: ProjectColor::new([0; 4]),
            },
            instrument: None,
            mix: TrackPerformanceMix {
                volume: UnitValue::try_from(1.0).unwrap(),
                pan: Pan::try_from(0.0).unwrap(),
                mute: false,
            },
            sends: vec![],
        }))
    };
    let mut core = core();
    let original = capture(&core);
    let first = core
        .execute(core.snapshot().revision().expected(), create())
        .unwrap();
    assert_eq!(first.effect(), OperationEffect::Complete);
    let floor = core.snapshot().document().data().allocation.high_water();
    assert_eq!(
        rollback(&mut core, &original).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        core.snapshot().document().data().allocation.high_water(),
        floor
    );
    let next = core
        .execute(core.snapshot().revision().expected(), create())
        .unwrap();
    assert_eq!(next.effect(), OperationEffect::Complete);
    assert!(!next.created().iter().any(|id| first.created().contains(id)));
    assert!(core.snapshot().document().data().allocation.high_water() > floor);
}

#[test]
fn rollback_noop_keeps_redo_and_successful_rollback_replaces_it() {
    let mut core = core();
    let original = capture(&core);
    commit(&mut core, 62);
    let changed = capture(&core);
    commit(&mut core, 63);
    travel(&mut core, HistoryDirection::Undo);
    let state = core.history_state().unwrap();
    assert_noop(&rollback(&mut core, &changed));
    assert_eq!(core.history_state().unwrap(), state);
    assert_eq!(core.history().len(), 2);
    let rolled_back = rollback(&mut core, &original);
    assert_eq!(rolled_back.effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 2);
    assert_eq!(core.history()[1].operation(), rolled_back.id());
    let prepared = core
        .prepare_history(
            core.snapshot().revision().expected(),
            HistoryDirection::Redo,
        )
        .unwrap();
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::None
    );
}

#[test]
fn foreign_stale_epoch_and_storage_refusals_preserve_the_receiving_document_and_history() {
    let mut core = matching_header_core();
    let original = capture(&core);
    let mut other = matching_header_core();
    assert_eq!(other.snapshot().revision(), core.snapshot().revision());
    let result = rollback(&mut other, &original);
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::ForeignInstance
    );
    assert!(other.history().is_empty());
    commit(&mut core, 62);
    let stale = core
        .prepare_rollback(original.snapshot().revision().expected(), &original)
        .unwrap();
    let result = core.finish_preparation(stale).unwrap();
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    let before = core.snapshot();
    core.limits.history_bytes = super::super::HistoryByteCount::new(0);
    let refused = rollback(&mut core, &original);
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().document(), before.document());
    core.limits.history_bytes = super::super::HistoryByteCount::new(u64::MAX);
    let prepared = core
        .prepare_rollback_with_origin(
            before.revision().expected(),
            &original,
            OperationOrigin::External,
        )
        .unwrap();
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    let OperationReservation::Refused(result) = core.reserve(prepared) else {
        panic!("epoch refused")
    };
    assert_eq!(result.origin(), OperationOrigin::External);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::StalePreparation
    );
    assert_eq!(core.snapshot().document(), before.document());
}

#[test]
fn captured_rollback_keeps_script_name_reservations_from_newer_commits() {
    use crate::{
        authoring::operations::{GraphTarget, NativeNodeFactory, NodeDraft, NodeTarget},
        graph::NodeDefinition,
        scripts::ScriptDomain,
        values::ParameterKey,
    };
    let mut core = core();
    let graph = core.snapshot().document().data().master.effects.id;
    let alpha = ParameterKey::try_from("alpha".to_owned()).unwrap();
    let beta = ParameterKey::try_from("beta".to_owned()).unwrap();
    let added = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: "Captured Script".into(),
                    factory: NativeNodeFactory::Script {
                        domain: ScriptDomain::AudioMono,
                        source: "invalid text".to_owned().into(),
                        reserve_names: vec![alpha.clone()],
                    },
                },
            }),
        )
        .unwrap();
    assert_eq!(added.effect(), OperationEffect::Complete);
    let original = capture(&core);
    let id = original
        .snapshot()
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Script(_)))
        .unwrap()
        .id;
    let changed = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::SetScriptSource {
                graph: GraphTarget::Existing(graph),
                node: NodeTarget::Existing(id),
                source: "different invalid text".to_owned().into(),
                reserve_names: vec![beta.clone()],
            }),
        )
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    assert_eq!(
        rollback(&mut core, &original).effect(),
        OperationEffect::Complete
    );
    let now = core.snapshot();
    let NodeDefinition::Script(script) = &now
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap()
        .definition
    else {
        panic!("Script")
    };
    assert!(script.parameters().get(&alpha).is_some());
    assert!(script.parameters().get(&beta).is_some());
    // The older source now differs only in reserved-name floor metadata.
    let history = history_identity(&core);
    let revision = core.snapshot().revision();
    assert_noop(&rollback(&mut core, &original));
    assert_eq!(core.snapshot().revision(), revision);
    assert_eq!(history_identity(&core), history);
}

#[test]
fn rollback_runtime_compile_failure_preserves_the_capture_and_previous_audible_revision() {
    use crate::authoring::{
        application::{ApplicationReservation, ApplicationService},
        compilation::{RuntimeDiagnostic, RuntimeDiagnosticCode, RuntimeDiagnostics},
    };
    let mut core = core();
    let original = capture(&core);
    commit(&mut core, 62);
    let changed = core.snapshot();
    let mut service = ApplicationService::<()>::new(core);
    let ticket = service.begin_compilation().unwrap().unwrap();
    let _complete = service.finish_compilation(ticket, Ok(())).unwrap();
    let (_, token) = service.take_activation().unwrap().unwrap().into_parts();
    service.confirm_activation(token).unwrap();
    assert_eq!(service.read().runtime().audible(), Some(changed.revision()));
    let prepared = service
        .prepare_rollback_with_origin(
            changed.revision().expected(),
            &original,
            OperationOrigin::External,
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("rollback ready")
    };
    let result = reserved.publish().schedule();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    assert_eq!(result.operation().origin(), OperationOrigin::External);
    let ticket = service.begin_compilation().unwrap().unwrap();
    let _complete = service
        .finish_compilation(
            ticket,
            Err(RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
                code: RuntimeDiagnosticCode::CompilationFailed,
                message: "rollback compile control".into(),
            }])
            .unwrap()),
        )
        .unwrap();
    assert_eq!(
        service.read().snapshot().document(),
        original.snapshot().document()
    );
    assert_eq!(service.read().runtime().audible(), Some(changed.revision()));
    assert_eq!(service.history().len(), 2);
}

fn history_identity(
    core: &ApplicationCore,
) -> (
    Vec<super::super::OperationId>,
    super::super::HistoryPosition,
    HistoryStateId,
) {
    (
        core.history()
            .iter()
            .map(super::super::CommittedChange::operation)
            .collect(),
        core.history_position(),
        core.history_state().unwrap(),
    )
}

#[test]
fn equal_content_at_another_history_identity_keeps_its_redo_and_revision() {
    let mut core = core();
    let original = capture(&core);
    let pattern = &original.snapshot().document().data().patterns[0];
    commit(&mut core, 62);
    let restored = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.note_order[0],
                pitch: pattern.notes[0].pitch,
            }),
        )
        .unwrap();
    assert_eq!(restored.effect(), OperationEffect::Complete);
    commit(&mut core, 63);
    travel(&mut core, HistoryDirection::Undo);
    assert_ne!(core.history_state().unwrap(), original.history_state());
    assert_eq!(core.snapshot().document(), original.snapshot().document());
    let before = core.snapshot();
    let history = history_identity(&core);
    assert_noop(&rollback(&mut core, &original));
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(history_identity(&core), history);
    travel(&mut core, HistoryDirection::Redo);
    assert_ne!(core.snapshot().document(), original.snapshot().document());
}

#[test]
fn failed_and_abandoned_rollbacks_preserve_a_real_redo_suffix() {
    let mut core = core();
    let original = capture(&core);
    commit(&mut core, 62);
    commit(&mut core, 63);
    travel(&mut core, HistoryDirection::Undo);
    let before = core.snapshot();
    let history = history_identity(&core);
    let stale = core
        .prepare_rollback(original.snapshot().revision().expected(), &original)
        .unwrap();
    assert_eq!(
        core.finish_preparation(stale).unwrap().diagnostics()[0].code,
        DiagnosticCode::StaleRevision
    );
    assert_eq!(history_identity(&core), history);
    let old_limit = core.limits.history_bytes;
    core.limits.history_bytes = super::super::HistoryByteCount::new(0);
    assert_eq!(
        rollback(&mut core, &original).diagnostics()[0].code,
        DiagnosticCode::ResourceLimit
    );
    core.limits.history_bytes = old_limit;
    assert_eq!(history_identity(&core), history);
    let dropped = core
        .prepare_rollback(before.revision().expected(), &original)
        .unwrap();
    assert!(dropped.changes_document());
    drop(dropped);
    assert_eq!(history_identity(&core), history);
    let prepared = core
        .prepare_rollback(before.revision().expected(), &original)
        .unwrap();
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    let trimmed = history_identity(&core);
    let OperationReservation::Refused(result) = core.reserve(prepared) else {
        panic!("epoch refusal")
    };
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::StalePreparation
    );
    assert_eq!(history_identity(&core), trimmed);
    assert_eq!(core.snapshot().revision(), before.revision());
    travel(&mut core, HistoryDirection::Redo);
    assert_ne!(core.snapshot().document(), before.document());
}

#[test]
fn full_history_refuses_changed_rollback_during_preparation_and_still_allows_noop() {
    let mut core = core();
    let original = capture(&core);
    for index in 0..core.limits.history_units.get() {
        commit(&mut core, if index % 2 == 0 { 62 } else { 63 });
    }
    let before = core.snapshot();
    let history = history_identity(&core);
    let refused = core
        .prepare_rollback(before.revision().expected(), &original)
        .unwrap();
    assert!(!refused.changes_document());
    let result = core.finish_preparation(refused).unwrap();
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(
        result.diagnostics()[0].message,
        "retained history is full; no change was published"
    );
    assert_eq!(history_identity(&core), history);
    let current = capture(&core);
    assert_noop(&rollback(&mut core, &current));
    assert_eq!(history_identity(&core), history);
}

#[test]
fn full_history_allows_equal_content_at_a_different_history_identity() {
    let mut core = core();
    let original = capture(&core);
    let pattern = &original.snapshot().document().data().patterns[0];
    for index in 0..core.limits.history_units.get() - 1 {
        commit(&mut core, if index % 2 == 0 { 62 } else { 63 });
    }
    let last = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.note_order[0],
                pitch: pattern.notes[0].pitch,
            }),
        )
        .unwrap();
    assert_eq!(last.effect(), OperationEffect::Complete);
    assert_eq!(
        core.history_position().get(),
        core.limits.history_units.get()
    );
    assert_ne!(core.history_state().unwrap(), original.history_state());
    let before = core.snapshot().revision();
    let history = history_identity(&core);
    assert_noop(&rollback(&mut core, &original));
    assert_eq!(core.snapshot().revision(), before);
    assert_eq!(history_identity(&core), history);
}

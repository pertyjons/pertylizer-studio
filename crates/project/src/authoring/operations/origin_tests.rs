use super::*;
use crate::authoring::application::{ApplicationReservation, ApplicationService};

fn pitch(core: &ApplicationCore, value: u8) -> AtomicEdit {
    let snap = core.snapshot();
    let pattern = &snap.document().data().patterns[0];
    AtomicEdit::single(ProjectOperation::SetNotePitch {
        pattern: pattern.id,
        note: pattern.note_order[0],
        pitch: perty_core::MidiNote::new(value).unwrap(),
    })
}
fn commit(core: &mut ApplicationCore, value: u8, origin: OperationOrigin) -> OperationResult {
    core.execute_with_origin(
        core.snapshot().revision().expected(),
        pitch(core, value),
        origin,
    )
    .unwrap()
}
fn travel(
    core: &mut ApplicationCore,
    direction: HistoryDirection,
    origin: OperationOrigin,
) -> OperationResult {
    let prepared = core
        .prepare_history_with_origin(core.snapshot().revision().expected(), direction, origin)
        .unwrap();
    core.finish_preparation(prepared).unwrap()
}

#[test]
fn interleaved_authors_share_order_and_restoration_preserves_original_attribution() {
    let mut core = tests::core();
    let original = core.snapshot();
    let local = commit(&mut core, 62, OperationOrigin::Local);
    let local_document = core.snapshot();
    let external = commit(&mut core, 63, OperationOrigin::External);
    let external_document = core.snapshot();
    assert_eq!(external.origin(), OperationOrigin::External);
    let undone = travel(&mut core, HistoryDirection::Undo, OperationOrigin::Local);
    assert_eq!(undone.origin(), OperationOrigin::Local);
    assert_eq!(core.snapshot().document(), local_document.document());
    let undone = travel(&mut core, HistoryDirection::Undo, OperationOrigin::External);
    assert_eq!(undone.origin(), OperationOrigin::External);
    assert_eq!(core.snapshot().document(), original.document());
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo, OperationOrigin::External).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo, OperationOrigin::Local).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), external_document.document());
    assert_eq!(core.history().len(), 2);
    assert_eq!(core.history()[0].operation(), local.id());
    assert_eq!(core.history()[0].origin(), OperationOrigin::Local);
    assert_eq!(core.history()[1].operation(), external.id());
    assert_eq!(core.history()[1].origin(), OperationOrigin::External);
    // Restored entities keep their original identities, not a fresh copy's IDs.
    assert_eq!(
        core.snapshot().document().data().patterns[0].id,
        original.document().data().patterns[0].id
    );
}

#[test]
fn external_compound_is_one_unit_and_replaces_the_redo_suffix() {
    let mut core = tests::core();
    assert_eq!(
        commit(&mut core, 62, OperationOrigin::Local).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        commit(&mut core, 63, OperationOrigin::Local).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo, OperationOrigin::Local).effect(),
        OperationEffect::Complete
    );
    let before = core.snapshot();
    let mut edit = pitch(&core, 64).0;
    edit.extend(pitch(&core, 65).0);
    let receipt = core
        .execute_with_origin(
            before.revision().expected(),
            AtomicEdit::new(edit),
            OperationOrigin::External,
        )
        .unwrap();
    assert_eq!(receipt.effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 2);
    assert_eq!(core.history()[1].origin(), OperationOrigin::External);
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo, OperationOrigin::External).effect(),
        OperationEffect::None
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo, OperationOrigin::Local).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), before.document());
}

#[test]
fn gesture_origin_is_fixed_at_begin_and_external_commit_stales_local_work() {
    let mut core = tests::core();
    let mut external = core
        .begin_gesture_with_origin(
            core.snapshot().revision().expected(),
            OperationOrigin::External,
        )
        .unwrap();
    assert_eq!(external.origin(), OperationOrigin::External);
    let _update = core
        .update_gesture(&mut external, pitch(&core, 62))
        .unwrap();
    let _update = core
        .update_gesture(&mut external, pitch(&core, 63))
        .unwrap();
    let prepared = external.finish().unwrap();
    assert_eq!(prepared.origin(), OperationOrigin::External);
    let receipt = core.finish_preparation(prepared).unwrap();
    assert_eq!(receipt.origin(), OperationOrigin::External);
    assert_eq!(core.history().len(), 1);
    let mut local = core
        .begin_gesture(core.snapshot().revision().expected())
        .unwrap();
    let _update = core.update_gesture(&mut local, pitch(&core, 64)).unwrap();
    assert_eq!(
        commit(&mut core, 65, OperationOrigin::External).effect(),
        OperationEffect::Complete
    );
    let _update = core.update_gesture(&mut local, pitch(&core, 66)).unwrap();
    let refused = core.finish_preparation(local.finish().unwrap()).unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.origin(), OperationOrigin::Local);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert_eq!(core.history().len(), 2);
}

#[test]
fn noops_refusals_drops_and_foreign_returns_cannot_reclassify_admitted_origin() {
    let mut core = tests::core();
    let original = core.snapshot();
    let empty = core
        .execute_with_origin(
            original.revision().expected(),
            AtomicEdit::new(vec![]),
            OperationOrigin::External,
        )
        .unwrap();
    assert_eq!(empty.effect(), OperationEffect::None);
    assert_eq!(empty.origin(), OperationOrigin::External);
    let empty_undo = travel(&mut core, HistoryDirection::Undo, OperationOrigin::External);
    assert_eq!(empty_undo.effect(), OperationEffect::None);
    assert_eq!(empty_undo.origin(), OperationOrigin::External);
    let dropped = core
        .prepare_with_origin(
            original.revision().expected(),
            pitch(&core, 62),
            OperationOrigin::External,
        )
        .unwrap();
    drop(dropped);
    let prepared = core
        .prepare_with_origin(
            original.revision().expected(),
            pitch(&core, 63),
            OperationOrigin::External,
        )
        .unwrap();
    let id = prepared.id();
    let mut other = tests::core();
    let OperationReservation::Foreign(prepared) = other.reserve(prepared) else {
        panic!("foreign capability")
    };
    assert_eq!(prepared.id(), id);
    assert_eq!(prepared.origin(), OperationOrigin::External);
    assert!(other.history().is_empty());
    let returned = core.finish_preparation(prepared).unwrap();
    assert_eq!(returned.effect(), OperationEffect::Complete);
    assert_eq!(returned.origin(), OperationOrigin::External);
    assert_eq!(core.history()[0].origin(), OperationOrigin::External);
    let stale = core
        .execute_with_origin(
            original.revision().expected(),
            pitch(&core, 64),
            OperationOrigin::External,
        )
        .unwrap();
    assert_eq!(stale.origin(), OperationOrigin::External);
    assert_eq!(stale.effect(), OperationEffect::None);
    assert_eq!(stale.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert_eq!(core.history().len(), 1);
}

#[test]
fn reclaimed_gesture_refusal_retains_external_origin() {
    let mut core = tests::core();
    assert_eq!(
        commit(&mut core, 62, OperationOrigin::Local).effect(),
        OperationEffect::Complete
    );
    let mut draft = core
        .begin_gesture_with_origin(
            core.snapshot().revision().expected(),
            OperationOrigin::External,
        )
        .unwrap();
    let _trimmed = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    let _update = core.update_gesture(&mut draft, pitch(&core, 63)).unwrap();
    let result = core.finish_preparation(draft.finish().unwrap()).unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.origin(), OperationOrigin::External);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::StalePreparation
    );
}

#[test]
fn service_runtime_publication_and_history_receipts_keep_admission_origin() {
    let core = tests::core();
    let edit = pitch(&core, 62);
    let mut service = ApplicationService::<()>::new(core);
    let prepared = service
        .prepare_with_origin(
            service.read().snapshot().revision().expected(),
            edit,
            OperationOrigin::External,
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("ready")
    };
    let result = reserved.publish().schedule();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    assert_eq!(result.operation().origin(), OperationOrigin::External);
    assert!(result.scheduling_failure().is_none());
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(
        ticket.snapshot().revision(),
        result.operation().result_revision()
    );
    assert!(matches!(
        service.finish_compilation(ticket, Ok(())).unwrap(),
        crate::authoring::compilation::CompilationCompletion::Prepared
    ));
    let (_, token) = service.take_activation().unwrap().unwrap().into_parts();
    service.confirm_activation(token).unwrap();
    assert_eq!(service.history()[0].origin(), OperationOrigin::External);
    let prepared = service
        .prepare_history_with_origin(
            service.read().snapshot().revision().expected(),
            HistoryDirection::Undo,
            OperationOrigin::Local,
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("ready undo")
    };
    let result = reserved.publish().schedule();
    assert_eq!(result.operation().origin(), OperationOrigin::Local);
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    assert_eq!(service.history()[0].origin(), OperationOrigin::External);
    assert!(service.begin_compilation().unwrap().is_some());
}

#[test]
fn symbolic_proposal_applies_through_the_authored_runtime_path() {
    use crate::authoring::symbolic::{
        AuthoredNoteCount, NoteSelection, SymbolicLimits, propose_transpose,
    };
    let core = tests::core();
    let snapshot = core.snapshot();
    let pattern = snapshot.document().data().patterns[0].id;
    let proposal = propose_transpose(
        snapshot,
        pattern,
        NoteSelection::All,
        crate::note_grid::ChromaticInterval::new(1),
        SymbolicLimits {
            notes: AuthoredNoteCount::new(100),
        },
    )
    .unwrap();
    let mut service = ApplicationService::<()>::new(core);
    let result = proposal
        .apply_with_origin(&mut service, OperationOrigin::External)
        .unwrap();
    assert_eq!(result.operation().origin(), OperationOrigin::External);
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    assert_eq!(service.history().len(), 1);
    assert_eq!(service.history()[0].origin(), OperationOrigin::External);
    assert!(service.begin_compilation().unwrap().is_some());
}

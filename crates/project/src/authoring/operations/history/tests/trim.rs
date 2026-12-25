//! History trimming and epochs.
use super::*;

#[test]
fn explicit_trim_preserves_current_identity_floors_revision_capacity_and_redo() {
    let mut core = super::super::super::tests::core();
    let root = core.history_state().unwrap();
    assert_eq!(root.operation_ordinal().as_u64(), 0);
    set_pitch(&mut core, 62);
    let first = core.snapshot();
    let first_state = core.history_state().unwrap();
    set_pitch(&mut core, 63);
    let second = core.snapshot();
    let second_state = core.history_state().unwrap();
    set_pitch(&mut core, 64);
    let third = core.snapshot();
    let third_state = core.history_state().unwrap();
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.history_state().unwrap(), second_state);
    let before = core.snapshot();
    let capacity = core.history.capacity();
    let report = core
        .trim_history(super::super::super::HistoryUnitCount::new(1))
        .unwrap();
    assert_eq!(report.removed().get(), 1);
    assert_eq!(report.base(), first_state);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert_eq!(core.history_state().unwrap(), second_state);
    assert_eq!(core.history.capacity(), capacity);
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(core.history().len(), 2);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), first.document());
    assert_eq!(core.history_state().unwrap(), first_state);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::None
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), second.document());
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), third.document());
    assert_eq!(core.history_state().unwrap(), third_state);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    set_pitch(&mut core, 65);
    assert_ne!(core.history_state().unwrap(), third_state);
    assert_eq!(core.history_position().get(), 2);
}

#[test]
fn trim_fences_old_forward_noop_undo_and_redo_preparations() {
    let mut core = super::super::super::tests::core();
    for value in [62, 63, 64] {
        set_pitch(&mut core, value);
    }
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    let before = core.snapshot();
    let expected = before.revision().expected();
    let undo = core
        .prepare_history(expected, HistoryDirection::Undo)
        .unwrap();
    let redo = core
        .prepare_history(expected, HistoryDirection::Redo)
        .unwrap();
    let edit = core.prepare(expected, pitch(&core, 65)).unwrap();
    let noop = core.prepare(expected, AtomicEdit::new(vec![])).unwrap();
    let _report = core
        .trim_history(super::super::super::HistoryUnitCount::new(1))
        .unwrap();
    for prepared in [undo, redo, edit, noop] {
        let result = core.finish_preparation(prepared).unwrap();
        assert_eq!(result.effect(), OperationEffect::None);
        assert_eq!(
            result.diagnostics()[0].code,
            DiagnosticCode::StalePreparation
        );
        assert_eq!(core.snapshot().revision(), before.revision());
        assert_eq!(core.snapshot().document(), before.document());
        assert_eq!(core.history_position().get(), 1);
        assert_eq!(core.history().len(), 2);
    }
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
}

#[test]
fn zero_trim_and_refused_trim_preserve_epoch_and_outstanding_work() {
    let mut core = super::super::super::tests::core();
    set_pitch(&mut core, 62);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), pitch(&core, 63))
        .unwrap();
    let epoch = core.preparation_epoch;
    assert_eq!(
        core.trim_history(super::super::super::HistoryUnitCount::new(2))
            .unwrap_err(),
        HistoryControlError::BeyondAppliedPrefix
    );
    let report = core
        .trim_history(super::super::super::HistoryUnitCount::new(0))
        .unwrap();
    assert_eq!(report.removed().get(), 0);
    assert_eq!(core.preparation_epoch, epoch);
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
}

#[test]
fn exhausted_epoch_refuses_trim_without_losing_history_or_invalidating_work() {
    let mut core = super::super::super::tests::core();
    set_pitch(&mut core, 62);
    core.preparation_epoch = PreparationEpoch(u64::MAX);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), pitch(&core, 63))
        .unwrap();
    let state = core.history_state().unwrap();
    assert_eq!(
        core.trim_history(super::super::super::HistoryUnitCount::new(1))
            .unwrap_err(),
        HistoryControlError::EpochExhausted
    );
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.history_state().unwrap(), state);
    assert_eq!(core.history().len(), 1);
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
}

#[test]
fn foreign_owner_precedes_a_different_receiving_preparation_epoch() {
    let mut source = super::super::super::tests::core();
    let prepared = source
        .prepare(source.snapshot().revision().expected(), pitch(&source, 64))
        .unwrap();
    let mut receiving = super::super::super::tests::core();
    set_pitch(&mut receiving, 62);
    let _trim = receiving
        .trim_history(super::super::super::HistoryUnitCount::new(1))
        .unwrap();
    assert_ne!(source.preparation_epoch, receiving.preparation_epoch);
    let counter = receiving.last_operation;
    let before = receiving.snapshot();
    let OperationReservation::Foreign(prepared) = receiving.reserve(prepared) else {
        panic!("a foreign capability must survive even when its epoch differs");
    };
    assert_eq!(receiving.last_operation, counter);
    assert_eq!(receiving.snapshot().revision(), before.revision());
    assert_eq!(
        source.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
}

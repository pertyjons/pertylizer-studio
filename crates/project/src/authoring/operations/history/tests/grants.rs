//! Retained byte and capacity grants.
use super::*;

#[test]
fn restoration_budget_refusal_preserves_document_and_position() {
    let mut core = super::super::super::tests::core();
    set_pitch(&mut core, 62);
    let before = core.snapshot();
    let limits = core.limits;
    for document_limit in [false, true] {
        core.limits = limits;
        if document_limit {
            core.limits.document_bytes = super::super::super::DocumentByteCount::new(0);
        } else {
            core.limits.preparation_bytes = super::super::super::PreparationByteCount::new(0);
        }
        let result = travel(&mut core, HistoryDirection::Undo);
        assert_eq!(result.effect(), OperationEffect::None);
        assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
        assert_eq!(core.history_position().get(), 1);
        assert_eq!(core.snapshot().revision(), before.revision());
        assert_eq!(core.history().len(), 1);
    }
}

#[test]
fn retained_byte_refusal_preserves_redo_and_document() {
    use super::super::super::HistoryByteCount;
    let mut core = super::super::super::tests::core();
    set_pitch(&mut core, 62);
    set_pitch(&mut core, 63);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    let before = core.snapshot();
    let retained = core.retained_history_bytes();
    core.limits.history_bytes = HistoryByteCount::new(0);
    let refused = core
        .execute(before.revision().expected(), pitch(&core, 64))
        .unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(core.history().len(), 2);
    assert_eq!(core.retained_history_bytes(), retained);
    core.limits.history_bytes = retained;
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
}

#[test]
fn exact_retained_byte_limit_allows_full_history_restoration() {
    use super::super::super::HistoryByteCount;
    let mut core = super::super::super::tests::core();
    for index in 0..core.history.capacity() {
        set_pitch(&mut core, if index % 2 == 0 { 62 } else { 63 });
    }
    assert_eq!(core.history.len(), core.history.capacity());
    core.limits.history_bytes = core.retained_history_bytes();
    for direction in [HistoryDirection::Undo, HistoryDirection::Redo] {
        let before = core.snapshot();
        let prepared = core
            .prepare_history(before.revision().expected(), direction)
            .unwrap();
        let quote = prepared
            .change
            .as_ref()
            .unwrap()
            .history
            .after
            .retained_bytes()
            .as_u64();
        core.limits.restoration_bytes = HistoryByteCount::new(quote - 1);
        let result = core.finish_preparation(prepared).unwrap();
        assert_eq!(result.effect(), OperationEffect::None);
        assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
        assert_eq!(core.snapshot().revision(), before.revision());
        core.limits.restoration_bytes = HistoryByteCount::new(quote);
        assert_eq!(
            travel(&mut core, direction).effect(),
            OperationEffect::Complete
        );
    }
}

#[test]
fn reservation_rechecks_retention_without_publishing_or_losing_redo() {
    use super::super::super::HistoryByteCount;
    let mut core = super::super::super::tests::core();
    set_pitch(&mut core, 62);
    set_pitch(&mut core, 63);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), pitch(&core, 64))
        .unwrap();
    core.limits.history_bytes = HistoryByteCount::new(0);
    let OperationReservation::Refused(result) = core.reserve(prepared) else {
        panic!("byte grant must be rechecked");
    };
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(core.history().len(), 2);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
}

#[test]
fn a_project_larger_than_the_restoration_limit_is_refused() {
    use super::super::super::HistoryByteCount;
    let core = super::super::super::tests::core();
    let mut limits = core.limits;
    limits.restoration_bytes = HistoryByteCount::new(0);
    assert!(matches!(
        ApplicationCore::new(core.owner, limits),
        Err(super::super::super::OperationAdmissionError::InitialHistoryLimit)
    ));
}

#[test]
fn replacement_at_physical_capacity_keeps_the_reserved_array() {
    let mut core = super::super::super::tests::core();
    let capacity = core.history.capacity();
    for index in 0..capacity {
        set_pitch(&mut core, if index % 2 == 0 { 62 } else { 63 });
    }
    assert_eq!(core.history.len(), capacity);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    set_pitch(&mut core, 64);
    assert_eq!(core.history.len(), capacity);
    assert_eq!(core.history.capacity(), capacity);
}

#[test]
fn forward_history_admission_is_exact_and_one_byte_under_refuses() {
    use super::super::super::HistoryByteCount;
    let mut core = super::super::super::tests::core();
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), pitch(&core, 62))
        .unwrap();
    let quote = history_bytes([prepared.change.as_ref().unwrap().history.as_ref()]).as_u64();
    core.limits.history_bytes = HistoryByteCount::new(quote - 1);
    let result = core
        .execute(before.revision().expected(), pitch(&core, 62))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert!(core.history().is_empty());
    core.limits.history_bytes = HistoryByteCount::new(quote);
    let result = core.finish_preparation(prepared).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(core.retained_history_bytes().as_u64(), quote);
}

#[test]
fn an_empty_history_and_exact_restoration_limit_are_accepted() {
    let core = super::super::super::tests::core();
    let mut limits = core.limits;
    limits.history_bytes = core.retained_history_bytes();
    limits.restoration_bytes = core.snapshot().retained_bytes();
    let core = ApplicationCore::new(core.owner, limits).unwrap();
    assert_eq!(core.retained_history_bytes(), limits.history_bytes);
}

#[test]
fn forward_reservation_rechecks_current_capture_grant() {
    use super::super::super::HistoryByteCount;
    let mut core = super::super::super::tests::core();
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), pitch(&core, 62))
        .unwrap();
    core.limits.restoration_bytes = HistoryByteCount::new(0);
    let result = core.finish_preparation(prepared).unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert!(core.history().is_empty());
}

#[test]
fn exact_branch_grant_counts_the_prefix_and_replacement_but_not_redo() {
    use super::super::super::HistoryByteCount;
    let mut core = super::super::super::tests::core();
    for pitch_value in [62, 63, 64] {
        set_pitch(&mut core, pitch_value);
    }
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.history_position().get(), 2);
    let before = core.snapshot();
    let prepared = core
        .prepare(before.revision().expected(), pitch(&core, 65))
        .unwrap();
    let quote = history_bytes(
        core.history
            .iter()
            .take(2)
            .chain([prepared.change.as_ref().unwrap().history.as_ref()]),
    )
    .as_u64();
    core.limits.history_bytes = HistoryByteCount::new(quote - 1);
    let refused = core
        .execute(before.revision().expected(), pitch(&core, 65))
        .unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.history_position().get(), 2);
    assert_eq!(core.history().len(), 3);
    core.limits.history_bytes = HistoryByteCount::new(quote);
    assert_eq!(
        core.finish_preparation(prepared).unwrap().effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.retained_history_bytes().as_u64(), quote);
    assert_eq!(core.history_position().get(), 3);
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::None
    );
}

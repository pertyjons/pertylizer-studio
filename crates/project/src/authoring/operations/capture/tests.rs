use super::*;
use crate::authoring::operations::{AtomicEdit, OperationEffect, ProjectOperation};

#[test]
fn capture_checks_the_expected_revision_without_admitting_an_operation() {
    let mut core = crate::authoring::operations::tests::core();
    let initial = core.snapshot();
    let operation = core.last_operation;
    let captured = core.capture(initial.revision().expected()).unwrap();
    assert_eq!(core.last_operation, operation);
    assert_eq!(captured.history_state(), core.history_state().unwrap());
    assert_eq!(captured.snapshot().document(), initial.document());
    assert_eq!(core.last_operation, operation);
    let pattern = &initial.document().data().patterns[0];
    let edit = AtomicEdit::single(ProjectOperation::SetNotePitch {
        pattern: pattern.id,
        note: pattern.note_order[0],
        pitch: perty_core::MidiNote::new(62).unwrap(),
    });
    let result = core.execute(initial.revision().expected(), edit).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(captured.snapshot().revision(), initial.revision());
    assert_eq!(captured.snapshot().document(), initial.document());
    assert!(matches!(
        core.capture(initial.revision().expected()),
        Err(CaptureError::Revision(RevisionError::StaleRevision { .. }))
    ));
}

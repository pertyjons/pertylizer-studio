use super::*;
use crate::authoring::{
    application::{ApplicationReservation, ApplicationService},
    operations::{
        AutomationEdit, AutomationLaneDraft, CompileImpact, DiagnosticCode, HistoryDirection,
        HistoryUnitCount, OperationEffect, OperationOrdinal, ProjectOperation, RoutingEdit,
    },
};

fn core() -> ApplicationCore {
    crate::authoring::operations::tests::core()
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
    let result = core
        .execute(core.snapshot().revision().expected(), pitch(core, value))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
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
fn a_thousand_note_updates_replace_the_draft_and_commit_one_whole_undo_unit() {
    let mut core = core();
    let initial = core.snapshot();
    let mut draft = core.begin_gesture(initial.revision().expected()).unwrap();
    let mut retained = None;
    for step in 0..1000 {
        let update = core
            .update_gesture(
                &mut draft,
                pitch(&core, if step % 2 == 0 { 62 } else { 63 }),
            )
            .unwrap();
        assert_eq!(update.status(), GestureUpdateStatus::Prepared);
        let bytes = draft.prepared.as_ref().unwrap().retained_bytes().unwrap();
        assert_eq!(*retained.get_or_insert(bytes), bytes);
        assert!(core.history().is_empty());
        assert_eq!(core.snapshot().revision(), initial.revision());
    }
    let result = core.finish_preparation(draft.finish().unwrap()).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(core.history().len(), 1);
    let changed = core.snapshot();
    assert_eq!(
        changed.document().data().patterns[0].notes[0].pitch,
        perty_core::MidiNote::new(63).unwrap()
    );
    travel(&mut core, HistoryDirection::Undo);
    assert_eq!(core.snapshot().document(), initial.document());
    travel(&mut core, HistoryDirection::Redo);
    assert_eq!(core.snapshot().document(), changed.document());
}

#[test]
fn knob_and_automation_drafts_publish_only_their_final_values() {
    use crate::{
        automation::{AbsoluteTarget, AutomationCurve, AutomationPoint, SongTick, TargetOwner},
        sampling::UnitValue,
        values::{LinearGain, ParameterKey},
    };
    let mut core = core();
    let initial = core.snapshot();
    let bus = initial.document().data().master.id;
    let mut knob = core.begin_gesture(initial.revision().expected()).unwrap();
    for value in [0.5, 0.75, 0.25] {
        let _update = core
            .update_gesture(
                &mut knob,
                AtomicEdit::single(ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
                    master: bus,
                    volume: LinearGain::try_from(perty_core::Gain::new(value).unwrap()).unwrap(),
                })),
            )
            .unwrap();
    }
    assert_eq!(
        core.finish_preparation(knob.finish().unwrap())
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        core.snapshot().document().data().master.volume,
        LinearGain::try_from(perty_core::Gain::new(0.25).unwrap()).unwrap()
    );
    let target = AbsoluteTarget {
        owner: TargetOwner::Bus(bus),
        parameter: ParameterKey::try_from("volume".to_owned()).unwrap().into(),
    };
    let points = |value| {
        vec![AutomationPoint {
            at: SongTick::new(0),
            value: UnitValue::try_from(value).unwrap(),
            curve: AutomationCurve::Linear,
        }]
    };
    let creation = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Create(
                AutomationLaneDraft::Project {
                    target: target.clone(),
                    points: points(0.5),
                },
            ))),
        )
        .unwrap();
    assert_eq!(creation.effect(), OperationEffect::Complete);
    let before_drag = core.snapshot();
    let lane = before_drag.document().data().automation[0].id;
    let mut automation = core
        .begin_gesture(before_drag.revision().expected())
        .unwrap();
    for value in [0.1, 0.2, 0.9] {
        let update = core
            .update_gesture(
                &mut automation,
                AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Update {
                    lane,
                    draft: AutomationLaneDraft::Project {
                        target: target.clone(),
                        points: points(value),
                    },
                })),
            )
            .unwrap();
        assert_eq!(update.status(), GestureUpdateStatus::Prepared);
    }
    assert_eq!(
        core.finish_preparation(automation.finish().unwrap())
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.history().len(), 3);
    assert_eq!(
        core.snapshot().document().data().automation[0].points[0].value,
        UnitValue::try_from(0.9).unwrap()
    );
    travel(&mut core, HistoryDirection::Undo);
    assert_eq!(core.snapshot().document(), before_drag.document());
}

#[test]
fn dropping_and_rejected_or_noop_latest_updates_preserve_redo() {
    for latest in [None, Some(false), Some(true)] {
        let mut core = core();
        commit(&mut core, 62);
        commit(&mut core, 63);
        travel(&mut core, HistoryDirection::Undo);
        let before = core.snapshot();
        let mut draft = core.begin_gesture(before.revision().expected()).unwrap();
        let _update = core.update_gesture(&mut draft, pitch(&core, 64)).unwrap();
        if let Some(invalid) = latest {
            let edit = if invalid {
                AtomicEdit::new((0..9).map(|_| pitch(&core, 65).0.remove(0)).collect())
            } else {
                AtomicEdit::new(Vec::new())
            };
            let update = core.update_gesture(&mut draft, edit).unwrap();
            assert_eq!(
                update.status(),
                if invalid {
                    GestureUpdateStatus::Refused
                } else {
                    GestureUpdateStatus::Unchanged
                }
            );
            let result = core.finish_preparation(draft.finish().unwrap()).unwrap();
            assert_eq!(result.effect(), OperationEffect::None);
            if invalid {
                assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
            }
        } else {
            drop(draft);
        }
        assert_eq!(core.snapshot().revision(), before.revision());
        assert_eq!(core.snapshot().document(), before.document());
        assert_eq!(core.history_position().get(), 1);
        assert_eq!(core.history().len(), 2);
        travel(&mut core, HistoryDirection::Redo);
    }
}

#[test]
fn empty_and_initially_stale_gestures_never_refresh_the_expected_revision() {
    let mut core = core();
    let initial = core.snapshot();
    let empty = core.begin_gesture(initial.revision().expected()).unwrap();
    assert_eq!(
        core.finish_preparation(empty.finish().unwrap())
            .unwrap()
            .effect(),
        OperationEffect::None
    );
    commit(&mut core, 62);
    let before = core.snapshot();
    let mut draft = core.begin_gesture(initial.revision().expected()).unwrap();
    let update = core.update_gesture(&mut draft, pitch(&core, 63)).unwrap();
    assert_eq!(update.status(), GestureUpdateStatus::Refused);
    assert_eq!(update.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    let result = core.finish_preparation(draft.finish().unwrap()).unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(core.snapshot().revision(), before.revision());
}

#[test]
fn concurrent_edit_stales_a_finished_draft_without_losing_the_new_edit() {
    let mut core = core();
    let mut draft = core
        .begin_gesture(core.snapshot().revision().expected())
        .unwrap();
    let _update = core.update_gesture(&mut draft, pitch(&core, 62)).unwrap();
    commit(&mut core, 64);
    let changed = core.snapshot();
    let result = core.finish_preparation(draft.finish().unwrap()).unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert_eq!(core.snapshot().document(), changed.document());
    assert_eq!(core.history().len(), 1);
}

#[test]
fn foreign_update_preserves_the_draft_and_receiving_counter() {
    let mut core = core();
    let mut draft = core
        .begin_gesture(core.snapshot().revision().expected())
        .unwrap();
    let _update = core.update_gesture(&mut draft, pitch(&core, 62)).unwrap();
    let mut other = self::core();
    let counter = other.last_operation;
    assert!(matches!(
        other.update_gesture(&mut draft, pitch(&other, 64)),
        Err(GestureError::ForeignOwner)
    ));
    assert_eq!(other.last_operation, counter);
    assert_eq!(
        core.finish_preparation(draft.finish().unwrap())
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
}

#[test]
fn admission_failure_invalidates_the_previous_valid_draft() {
    let mut core = core();
    let mut draft = core
        .begin_gesture(core.snapshot().revision().expected())
        .unwrap();
    let _update = core.update_gesture(&mut draft, pitch(&core, 62)).unwrap();
    core.last_operation = OperationOrdinal(u64::MAX);
    assert!(matches!(
        core.update_gesture(&mut draft, pitch(&core, 64)),
        Err(GestureError::Admission(
            OperationAdmissionError::CounterExhausted
        ))
    ));
    assert!(matches!(
        draft.finish(),
        Err(GestureError::IncompleteUpdate)
    ));
    assert!(core.history().is_empty());
}

#[test]
fn reclamation_stales_gesture_updates_even_when_revision_did_not_change() {
    let mut core = core();
    commit(&mut core, 62);
    commit(&mut core, 63);
    travel(&mut core, HistoryDirection::Undo);
    let before = core.snapshot();
    let mut draft = core.begin_gesture(before.revision().expected()).unwrap();
    let _update = core.update_gesture(&mut draft, pitch(&core, 63)).unwrap();
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    assert_eq!(core.snapshot().revision(), before.revision());
    let update = core.update_gesture(&mut draft, pitch(&core, 64)).unwrap();
    assert_eq!(update.status(), GestureUpdateStatus::Refused);
    assert_eq!(
        update.diagnostics()[0].code,
        DiagnosticCode::StalePreparation
    );
    assert_eq!(
        core.finish_preparation(draft.finish().unwrap())
            .unwrap()
            .effect(),
        OperationEffect::None
    );
    assert_eq!(core.snapshot().document(), before.document());
    assert_eq!(core.history_position().get(), 0);
    assert_eq!(core.history().len(), 1);
    travel(&mut core, HistoryDirection::Redo);
}

#[test]
fn service_schedules_runtime_only_after_the_final_gesture_publication() {
    let mut service = ApplicationService::<()>::new(core());
    let ticket = service.begin_compilation().unwrap().unwrap();
    let _completion = service.finish_compilation(ticket, Ok(())).unwrap();
    let (_plan, token) = service.take_activation().unwrap().unwrap().into_parts();
    service.confirm_activation(token).unwrap();
    assert!(service.begin_compilation().unwrap().is_none());
    let initial = service.read().snapshot().clone();
    let pattern = &initial.document().data().patterns[0];
    let edit = |value| {
        AtomicEdit::single(ProjectOperation::SetNotePitch {
            pattern: pattern.id,
            note: pattern.note_order[0],
            pitch: perty_core::MidiNote::new(value).unwrap(),
        })
    };
    let mut draft = service
        .begin_gesture(initial.revision().expected())
        .unwrap();
    for value in [62, 63, 64] {
        let _update = service.update_gesture(&mut draft, edit(value)).unwrap();
        assert!(service.begin_compilation().unwrap().is_none());
    }
    let ApplicationReservation::Ready(reserved) = service.reserve(draft.finish().unwrap()) else {
        panic!("gesture refused")
    };
    let outcome = reserved.publish().schedule();
    assert_eq!(outcome.operation().compile_impact(), CompileImpact::Plan);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(
        ticket.snapshot().revision(),
        outcome.operation().result_revision()
    );
    assert_eq!(service.history().len(), 1);
}

#[test]
fn stale_gesture_reservation_or_update_preserves_the_entire_redo_suffix() {
    for update_after_undo in [false, true] {
        let mut core = core();
        commit(&mut core, 62);
        commit(&mut core, 63);
        travel(&mut core, HistoryDirection::Undo);
        let mut draft = core
            .begin_gesture(core.snapshot().revision().expected())
            .unwrap();
        let _update = core.update_gesture(&mut draft, pitch(&core, 64)).unwrap();
        travel(&mut core, HistoryDirection::Undo);
        let before = core.snapshot();
        if update_after_undo {
            let update = core.update_gesture(&mut draft, pitch(&core, 65)).unwrap();
            assert_eq!(update.status(), GestureUpdateStatus::Refused);
            assert_eq!(update.diagnostics()[0].code, DiagnosticCode::StaleRevision);
        }
        let result = core.finish_preparation(draft.finish().unwrap()).unwrap();
        assert_eq!(result.effect(), OperationEffect::None);
        assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
        assert_eq!(core.snapshot().revision(), before.revision());
        assert_eq!(core.snapshot().document(), before.document());
        assert_eq!(core.history_position().get(), 0);
        assert_eq!(core.history().len(), 2);
        travel(&mut core, HistoryDirection::Redo);
        travel(&mut core, HistoryDirection::Redo);
    }
}

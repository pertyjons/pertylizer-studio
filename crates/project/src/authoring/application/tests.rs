//! Private counter control through the real staged application path.
use super::*;
use crate::authoring::operations::ProjectOperation;

#[test]
fn scheduling_exhaustion_cannot_rewrite_the_previously_retained_canonical_receipt() {
    let core = crate::authoring::operations::tests::core();
    let mut service = ApplicationService::<()>::new(core);
    service.compilation.exhaust_request_counter_for_test();
    let before = service.read().snapshot().clone();
    let pattern = &before.document().data().patterns[0];
    let prepared = service
        .prepare(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.note_order[0],
                pitch: perty_core::MidiNote::new(61).unwrap(),
            }),
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("runtime counter exhaustion refused canonical preparation");
    };
    let (operation, scheduling) = reserved.publish().into_parts();
    let mut retained_cell = None;
    assert!(retained_cell.replace(operation).is_none());
    let mut outcome = None;
    let allocation = allocation_counter::measure(|| {
        outcome = Some(scheduling.schedule());
    });
    assert_eq!(
        allocation.count_total, 0,
        "counter refusal must not construct unbooked diagnostic storage"
    );
    let outcome = outcome.unwrap();
    assert_eq!(
        outcome.scheduling_failure(),
        Some(&CoordinatorError::CounterExhausted)
    );
    let retained = retained_cell.unwrap();
    assert_eq!(retained.effect(), OperationEffect::Complete);
    assert_eq!(
        retained.result_revision(),
        service.read().snapshot().revision()
    );
    assert_eq!(service.history().len(), 1);
    assert_eq!(service.history()[0].operation(), retained.id());
    assert_eq!(outcome.runtime().editing(), retained.result_revision());
    let failure = outcome.runtime().scheduling_failure().unwrap();
    assert_eq!(failure.error(), CoordinatorError::CounterExhausted);
    assert_eq!(failure.revision(), retained.result_revision());
    assert_eq!(failure.session(), outcome.runtime().session());
    assert!(outcome.runtime().last_failure().is_none());
    drop(outcome);
    assert_eq!(service.read().runtime().scheduling_failure(), Some(failure));
    assert!(service.read().runtime().scheduling_deferred());
    // A later committed edit can leave scheduling deferred without another
    // attempt. The compact stored ordinal must keep the earlier failure label.
    let current = service.read().snapshot().clone();
    let pattern = &current.document().data().patterns[0];
    let prepared = service
        .prepare(
            current.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.note_order[0],
                pitch: perty_core::MidiNote::new(62).unwrap(),
            }),
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("canonical edit must remain admitted");
    };
    let (second, scheduling) = reserved.publish().into_parts();
    drop(scheduling);
    assert_ne!(second.result_revision(), failure.revision());
    assert_eq!(service.read().runtime().editing(), second.result_revision());
    assert_eq!(service.read().runtime().scheduling_failure(), Some(failure));
    assert!(service.begin_compilation().unwrap().is_none());
}

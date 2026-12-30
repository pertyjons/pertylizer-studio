//! Producers and holds.
use super::*;

#[test]
fn a_compiled_note_producer_may_not_declare_a_hold() {
    // ADR-0046 clause 6: "Compiled releases use plan entitlements and need no hold." A
    // compiled source that asked for one would consume `release_hold_capacity` the
    // non-compiled producers are entitled to, which is the partition this refusal keeps
    // disjoint. Refused by name rather than summed, so the caller learns which producer.
    let host = profile(256, ChannelLayout::Mono);
    let ir = declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(4),
            simultaneous_holds: events(1),
        }],
        ..declared()
    });
    match compile(&ir, &RenderConfig::new(host)).into_plan() {
        Err(CompileError::CompiledProducerDeclaresHold { index, holds }) => {
            assert_eq!(index, 0);
            assert_eq!(holds, events(1));
        }
        other => panic!("expected a compiled-hold refusal, got {other:?}"),
    }
}

#[test]
fn a_producer_may_not_hold_more_obligations_than_it_has_notes() {
    // A hold is taken *by* a note-on, so a source cannot hold more obligations than it has
    // notes sounding — ADR-0046 clause 6 gives a hold only to a note-on whose release is not
    // already in the same sealed batch, which makes holds a subset of notes rather than a
    // separate budget.
    let host = profile(256, ChannelLayout::Mono);
    let ir = declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: events(3),
        }],
        ..declared()
    });
    match compile(&ir, &RenderConfig::new(host)).into_plan() {
        Err(CompileError::ProducerHoldsExceedNotes {
            index,
            holds,
            notes,
        }) => {
            assert_eq!(index, 0);
            assert_eq!(holds, events(3));
            assert_eq!(notes, HeldNoteCount::measured(2));
        }
        other => panic!("expected a holds-exceed-notes refusal, got {other:?}"),
    }
}

#[test]
fn the_identity_partition_sums_compiled_producers_too() {
    // ADR-0047 clause 3: the identity partition covers a **superset** of the hold
    // partition, because every note-on needs an occurrence while only some need a hold. A
    // plan whose compiled producers alone outrun `max_held_notes` must be refused, and a
    // sum that filtered compiled sources out would admit it.
    let host = profile(256, ChannelLayout::Mono);
    let over = host
        .limits()
        .voices()
        .max_held_notes()
        .get()
        .saturating_add(1);
    let ir = declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(over),
            simultaneous_holds: EventCount::NONE,
        }],
        ..declared()
    });
    match compile(&ir, &RenderConfig::new(host)).into_plan() {
        Err(CompileError::LimitExceeded { field, .. }) => {
            assert_eq!(field, ResourceField::MaxHeldNotes);
        }
        other => panic!("expected the identity partition to refuse, got {other:?}"),
    }
}

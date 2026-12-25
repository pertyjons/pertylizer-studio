//! Registered live source offers while grouped live compilation remains unavailable.
use super::*;
use crate::{
    identity::Resolution,
    ir::NodeId,
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{ChannelLayout, HeldNoteCount, MidiNote, SampleRate, Velocity},
    stream::StreamControl,
    time::{FrameCount, PlanPosition, StreamAnchor},
};
fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}
fn origin() -> StreamAnchor {
    StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO)
}
fn slot(plan: &CompiledPlan, node: u32) -> NoteSlot {
    plan.resolve_note(NodeId::new(node)).unwrap()
}
fn key() -> MidiNote {
    MidiNote::new(60).unwrap()
}
fn identity_refusal() -> IngressRefused {
    IngressRefused::Dropped {
        resource: ExhaustedResource::Identity,
    }
}
fn queue_state(store: &PerformanceIngress) -> String {
    // Counter changes are observed separately; include every reservation and pending queue.
    format!(
        "{:?}",
        (
            store.head,
            store.tail,
            store.len,
            store.holds_outstanding,
            store.last_accepted,
            &store.entries,
            &store.pending,
            store.pending_len,
            &store.delayed_expressions,
            store.expression_len,
            &store.stolen_with_hold,
            &store.stolen_transferred
        )
    )
}
#[test]
fn registered_live_group_overclaim_preserves_other_group_room_and_release_reservations() {
    let plan = crate::identity::grouped_live_plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), origin()).unwrap();
    let mut store =
        PerformanceIngress::prepare(&profile(), &plan, ProducerId::new(0), &renderer).unwrap();
    let first = control
        .offer_note_on(
            &mut store,
            SampleTime::ZERO,
            slot(&plan, 2),
            key(),
            Velocity::FULL,
        )
        .unwrap();
    let before_table = format!("{:?}", control.minter_mut());
    let before_queue = queue_state(&store);
    for target in [2, 22] {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert_eq!(
                    control.offer_note_on(
                        &mut store,
                        SampleTime::new(1),
                        slot(&plan, target),
                        key(),
                        Velocity::FULL
                    ),
                    Err(identity_refusal())
                );
            }),
            0
        );
        assert_eq!(format!("{:?}", control.minter_mut()), before_table);
        assert_eq!(queue_state(&store), before_queue);
    }
    assert_eq!(store.counters().dropped_identity(), 2);
    assert_eq!(store.counters().dropped_hold(), 0);
    assert_eq!(store.counters().dropped_slot(), 0);
    assert_eq!(control.live_notes_open(), HeldNoteCount::measured(1));
    // Denied stamp 1 did not move accepted stamp 0. Idle B still owns its slot.
    let second = control
        .offer_note_on(
            &mut store,
            SampleTime::ZERO,
            slot(&plan, 12),
            key(),
            Velocity::FULL,
        )
        .unwrap();
    assert_eq!(store.holds_outstanding(), EventCount::measured(2));
    assert_eq!(control.minter_mut().resolve(first), Resolution::Live);
    assert_eq!(control.minter_mut().resolve(second), Resolution::Live);
    control
        .offer_note_off(&mut store, SampleTime::new(2), first)
        .unwrap();
    control
        .offer_note_off(&mut store, SampleTime::new(2), second)
        .unwrap();
    assert_eq!(store.holds_outstanding(), EventCount::NONE);
    assert_eq!(control.live_notes_open(), HeldNoteCount::NONE);
    let _reused = control
        .offer_note_on(
            &mut store,
            SampleTime::new(2),
            slot(&plan, 22),
            key(),
            Velocity::FULL,
        )
        .unwrap();
}
#[test]
fn registered_live_missing_grant_and_foreign_target_never_spend_source_storage() {
    let plan = crate::identity::grouped_live_plan();
    let foreign = crate::identity::grouped_live_plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), origin()).unwrap();
    let mut store =
        PerformanceIngress::prepare(&profile(), &plan, ProducerId::new(1), &renderer).unwrap();
    let before = queue_state(&store);
    let table = format!("{:?}", control.minter_mut());
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert_eq!(
                control.offer_note_on(
                    &mut store,
                    SampleTime::new(1),
                    slot(&plan, 12),
                    key(),
                    Velocity::FULL
                ),
                Err(identity_refusal())
            );
            assert!(matches!(
                control.offer_note_on(
                    &mut store,
                    SampleTime::new(1),
                    slot(&foreign, 2),
                    key(),
                    Velocity::FULL
                ),
                Err(IngressRefused::ForeignSlot { .. })
            ));
        }),
        0
    );
    assert_eq!(queue_state(&store), before);
    assert_eq!(format!("{:?}", control.minter_mut()), table);
    assert_eq!(store.counters().dropped_identity(), 1);
    assert_eq!(store.counters().non_monotone(), 0);
    assert_eq!(control.live_notes_open(), HeldNoteCount::NONE);
    let accepted = control
        .offer_note_on(
            &mut store,
            SampleTime::ZERO,
            slot(&plan, 2),
            key(),
            Velocity::FULL,
        )
        .unwrap();
    control
        .offer_note_off(&mut store, SampleTime::new(1), accepted)
        .unwrap();
    assert_eq!(store.holds_outstanding(), EventCount::NONE);
}
#[test]
fn registered_live_group_erosion_cannot_borrow_a_fresh_other_group_index() {
    let plan = crate::identity::grouped_live_plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), origin()).unwrap();
    control.minter_mut().set_generation_ceiling_for_test(0);
    let mut store =
        PerformanceIngress::prepare(&profile(), &plan, ProducerId::new(0), &renderer).unwrap();
    let first = control
        .offer_note_on(
            &mut store,
            SampleTime::ZERO,
            slot(&plan, 2),
            key(),
            Velocity::FULL,
        )
        .unwrap();
    control
        .offer_note_off(&mut store, SampleTime::ZERO, first)
        .unwrap();
    let before_queue = queue_state(&store);
    let before_table = format!("{:?}", control.minter_mut());
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert_eq!(
                control.offer_note_on(
                    &mut store,
                    SampleTime::new(1),
                    slot(&plan, 22),
                    key(),
                    Velocity::FULL
                ),
                Err(identity_refusal())
            );
        }),
        0
    );
    assert_eq!(queue_state(&store), before_queue);
    assert_eq!(format!("{:?}", control.minter_mut()), before_table);
    assert_eq!(control.minter_mut().retired(), 1);
    let b = control
        .offer_note_on(
            &mut store,
            SampleTime::ZERO,
            slot(&plan, 12),
            key(),
            Velocity::FULL,
        )
        .unwrap();
    control
        .offer_note_off(&mut store, SampleTime::new(1), b)
        .unwrap();
    assert_eq!(store.holds_outstanding(), EventCount::NONE);
    assert_eq!(control.minter_mut().retired(), 2);
}

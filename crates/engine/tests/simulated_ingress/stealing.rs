//! Live stealing and deferred starts.
use super::*;

pub(super) fn stealing(
    declarations: PlanDeclarations,
    policy: perty_engine::ir::StealingPolicy,
) -> PlanDeclarations {
    PlanDeclarations {
        stealing: policy,
        ..declarations
    }
}

pub(super) const FADE: perty_engine::time::FrameCount = perty_engine::time::FrameCount::new(128);

#[test]
fn a_live_note_on_into_a_full_producer_steals_as_the_compiled_one_does() {
    // ADR-0058 clause 6's second site, held to the first: the same three notes on a two-voice
    // plan — the third arriving with both voices held — render the same samples whether a
    // live producer offers them or a compiled stream states them. The compiled path stamps
    // the fade, the reset and the delayed start; the live path queues the fade and defers the
    // start outside the ring until the window reaches it. The taken note's release, offered
    // later, is counted at the boundary and is not an orphan.
    // Two holds for two voices, and every hold is outstanding when the third note arrives: the
    // taken note's hold goes with its voice, because its release is counted here and never
    // queued, so the steal spends no reservation.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        on(4 * Q + 5, 72, 1.0),
        off(20 * Q, 0),
        off(22 * Q, 1),
        off(24 * Q, 2),
    ];
    let compiled = render_compiled_edges(stealing(compiled_only_notes(2), oldest), &edges, 28);
    let (live, counters, renderer) =
        render_live_edges(stealing(live_only(2, 2), oldest), &edges, 28);
    assert_eq!(
        live, compiled,
        "the live steal did not render as the compiled one"
    );
    assert!(live.iter().any(|s| *s != 0.0));
    assert_eq!(
        counters.released_after_steal(),
        1,
        "the taken note's release"
    );
    assert_eq!(counters.orphan_releases(), 0);
    assert_eq!(counters.dropped(), 0);
    assert_eq!(renderer.diagnostics().ingress_released_after_steal(), 1);
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
}

#[test]
fn a_live_release_offered_while_the_start_is_pending_is_displaced_with_it() {
    // The note that takes a voice starts `fade` frames late; a release offered before that —
    // a note shorter than the fade — is displaced with it, as the compiled path displaces
    // its release, so the note keeps its length on both paths and never hangs.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        on(4 * Q + 5, 72, 1.0),
        off(4 * Q + 5 + 50, 2),
        off(20 * Q, 0),
        off(22 * Q, 1),
    ];
    let compiled = render_compiled_edges(stealing(compiled_only_notes(2), oldest), &edges, 28);
    let (live, counters, renderer) =
        render_live_edges(stealing(live_only(2, 2), oldest), &edges, 28);
    assert_same(
        &live,
        &compiled,
        "the live render differs from the compiled one",
    );
    assert_eq!(counters.released_after_steal(), 1);
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
    // The short note ended: nothing of it sounds after its displaced release.
    let alone_b = render_compiled_edges(
        stealing(compiled_only_notes(2), oldest),
        &[on(2 * Q, 67, 1.0), off(22 * Q, 0)],
        28,
    );
    let quiet_from = (4 * Q + 5 + 128 + 50 + Q) as usize;
    let quiet_to = (20 * Q) as usize;
    assert_eq!(&live[quiet_from..quiet_to], &alone_b[quiet_from..quiet_to]);
}

#[test]
fn a_live_same_note_retrigger_matches_the_compiled_one() {
    // `SameNote` at the boundary: a held key struck again takes its own voice at once, with
    // the new velocity and no fade, exactly as the compiled path stamps it.
    let same = perty_engine::ir::StealingPolicy::SameNote { fade: FADE };
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        on(4 * Q + 5, 60, 0.5),
        off(20 * Q, 2),
        off(22 * Q, 1),
        off(24 * Q, 0),
    ];
    let compiled = render_compiled_edges(stealing(compiled_only_notes(2), same), &edges, 28);
    let (live, counters, _) = render_live_edges(stealing(live_only(2, 2), same), &edges, 28);
    assert_eq!(
        live, compiled,
        "the live retrigger did not render as the compiled one"
    );
    assert_eq!(counters.released_after_steal(), 1);
}

#[test]
fn a_voice_taken_twice_before_its_first_victims_release_counts_every_release_and_leaks_no_hold() {
    // An independent read's scenario: on two voices, a fourth and a fifth note each take a
    // voice whose earlier occupant's release has not yet been offered. Every taken note's
    // release, when it comes, is counted and not an orphan; no hold leaks, which the next
    // note-on after every release proves by being admitted; and the live render still equals
    // the compiled one.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        on(4 * Q + 5, 72, 1.0),
        on(6 * Q + 5, 75, 1.0),
        on(8 * Q + 5, 79, 1.0),
        off(20 * Q, 0),
        off(21 * Q, 1),
        off(22 * Q, 2),
        off(23 * Q, 3),
        off(24 * Q, 4),
        on(26 * Q, 84, 1.0),
        off(27 * Q, 5),
    ];
    let compiled = render_compiled_edges(stealing(compiled_only_notes(2), oldest), &edges, 30);
    let (live, counters, renderer) =
        render_live_edges(stealing(live_only(2, 2), oldest), &edges, 30);
    assert_eq!(
        live, compiled,
        "repeated live steals did not render as the compiled ones"
    );
    assert_eq!(counters.released_after_steal(), 3, "A, B and C were taken");
    assert_eq!(counters.orphan_releases(), 0);
    assert_eq!(
        counters.dropped(),
        0,
        "the sixth note found a hold: none leaked"
    );
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
}

#[test]
fn a_live_note_arriving_while_a_taken_voice_waits_to_start_takes_the_other_voice() {
    // C takes A's voice at `p` and waits to start; D arrives before it has. C's voice is
    // committed, so D takes B's — the compiled path's rule, and the render matches it. C's
    // release, offered while it waits, keeps C's index until its displaced position.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let p = 4 * Q + 5;
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        on(p, 72, 1.0),
        off(p + 50, 2),
        on(p + 60, 76, 1.0),
        off(20 * Q, 0),
        off(21 * Q, 1),
        off(22 * Q, 3),
    ];
    let compiled = render_compiled_edges(stealing(compiled_only_notes(2), oldest), &edges, 28);
    let (live, counters, renderer) =
        render_live_edges(stealing(live_only(2, 2), oldest), &edges, 28);
    assert_same(
        &live,
        &compiled,
        "the live render differs from the compiled one",
    );
    assert_eq!(counters.released_after_steal(), 2);
    assert_eq!(counters.orphan_releases(), 0);
    assert_eq!(counters.dropped(), 0);
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
}

#[test]
fn a_live_note_on_finding_every_voice_waiting_to_start_is_dropped_by_name() {
    // The boundary's twin of the compiled over-emission: on one voice, C takes A and waits to
    // start, and D arrives before it has. The only voice is committed, so D is dropped with
    // the identity named — the compiled path refuses the same list at preparation.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let plan = plan_with(stealing(live_only(1, 1), oldest));
    let (mut control, renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    let offer = |control: &mut StreamControl, store: &mut PerformanceIngress, at: u64, key: u8| {
        control.offer_note_on(
            store,
            SampleTime::new(at),
            slot,
            perty_engine::quantities::MidiNote::new(key).expect("key"),
            perty_engine::quantities::Velocity::FULL,
        )
    };
    let p = 4 * Q + 5;
    let _a = offer(&mut control, &mut store, 0, 60).expect("admitted");
    let _c = offer(&mut control, &mut store, p, 72).expect("takes A's voice");
    let refused =
        offer(&mut control, &mut store, p + 60, 76).expect_err("C's voice waits to start");
    assert!(matches!(
        refused,
        IngressRefused::Dropped {
            resource: ExhaustedResource::Identity
        }
    ));
    assert_eq!(store.counters().dropped_identity(), 1);
}

#[test]
fn a_live_producer_declaring_no_stealing_still_drops_the_note_on_by_name() {
    // `None` is today's boundary: the third note-on into a full two-voice producer is dropped
    // with the resource named — the hold, which runs out with the voices since a producer
    // declares no more holds than notes — and nothing else changes.
    let plan = plan_with(live_only(2, 2));
    let (mut control, renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    for (at, key) in [(0_u64, 60_u8), (Q, 67)] {
        let _held = control
            .offer_note_on(
                &mut store,
                SampleTime::new(at),
                slot,
                perty_engine::quantities::MidiNote::new(key).expect("key"),
                perty_engine::quantities::Velocity::FULL,
            )
            .expect("admitted");
    }
    let refused = control
        .offer_note_on(
            &mut store,
            SampleTime::new(2 * Q),
            slot,
            perty_engine::quantities::MidiNote::new(72).expect("key"),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("the producer is full and does not steal");
    assert!(matches!(
        refused,
        IngressRefused::Dropped {
            resource: ExhaustedResource::Hold
        }
    ));
    assert_eq!(store.counters().dropped_hold(), 1);
}

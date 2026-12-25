//! Live bends.
use super::*;

#[test]
fn a_live_bend_moves_the_note_it_names_as_the_compiled_one_does() {
    // `SOUND-INV-021`'s bend through the live boundary, addressed by the occurrence the
    // note-on returned: the same edges bent live and stated compiled render the same samples,
    // and the untouched note is untouched.
    let plain = perty_engine::ir::StealingPolicy::None;
    let edges = [
        on(0, 60, 0.5),
        on(2 * Q, 67, 1.0),
        bend(4 * Q + 5, 0, -350.0),
        bend(8 * Q, 1, 100.0),
        off(20 * Q, 0),
        off(22 * Q, 1),
    ];
    let compiled = render_compiled_edges_on(
        &pitched(stealing(compiled_only_notes(2), plain)),
        &edges,
        26,
    );
    let (live, counters, renderer) =
        render_live_edges_on(&pitched(stealing(live_only(2, 2), plain)), &edges, 26);
    assert_same(
        &live,
        &compiled,
        "the live bend did not render as the compiled one",
    );
    assert_eq!(counters.orphan_expressions(), 0);
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
    // And the bend did something: the unbent render differs from the first bend on.
    let unbent = render_compiled_edges_on(
        &pitched(stealing(compiled_only_notes(2), plain)),
        &[
            on(0, 60, 0.5),
            on(2 * Q, 67, 1.0),
            off(20 * Q, 0),
            off(22 * Q, 1),
        ],
        26,
    );
    let from = (4 * Q + 5 + Q) as usize;
    assert_ne!(
        &compiled[from..from + 64],
        &unbent[from..from + 64],
        "the bend moved nothing"
    );
}

#[test]
fn a_live_bend_of_a_note_whose_start_is_deferred_waits_with_it() {
    // C takes a voice and waits to start; a bend of C offered before the start is displaced
    // with it, as the compiled path displaces its bend, and both render alike.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let p = 4 * Q + 5;
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        on(p, 72, 1.0),
        bend(p + 50, 2, 25.0),
        off(20 * Q, 0),
        off(22 * Q, 1),
        off(24 * Q, 2),
    ];
    let compiled = render_compiled_edges_on(
        &pitched(stealing(compiled_only_notes(2), oldest)),
        &edges,
        28,
    );
    let (live, counters, _) =
        render_live_edges_on(&pitched(stealing(live_only(2, 2), oldest)), &edges, 28);
    assert_same(
        &live,
        &compiled,
        "the deferred live bend did not render as the compiled one",
    );
    assert_eq!(counters.orphan_expressions(), 0);
    let unbent = render_compiled_edges_on(
        &pitched(stealing(compiled_only_notes(2), oldest)),
        &[
            on(0, 60, 1.0),
            on(2 * Q, 67, 1.0),
            on(p, 72, 1.0),
            off(20 * Q, 0),
            off(22 * Q, 1),
            off(24 * Q, 2),
        ],
        28,
    );
    let from = (p + 50 + 128 + Q) as usize;
    assert_ne!(
        &compiled[from..from + 64],
        &unbent[from..from + 64],
        "the bend moved nothing"
    );
}

#[test]
fn a_live_bend_naming_a_note_the_producer_does_not_hold_is_refused_as_an_orphan() {
    // A bend for a released occurrence, or one from another table, is refused at the boundary
    // and counted as an orphan expression — never queued to be refused a pass later.
    let plan = plan_with(live_only(2, 2));
    let (mut control, renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(0),
            slot,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("admitted");
    control
        .offer_note_off(&mut store, SampleTime::new(Q), identity)
        .expect("released");
    let refused = control
        .offer_bend(
            &mut store,
            SampleTime::new(2 * Q),
            identity,
            perty_engine::quantities::Cents::new(10.0).expect("a bend"),
        )
        .expect_err("the note is released");
    assert!(matches!(refused, IngressRefused::OrphanExpression { .. }));
    assert_eq!(store.counters().orphan_expressions(), 1);
    assert_eq!(
        store.len(),
        2,
        "the note's two edges, and no bend queued behind them"
    );
}

#[test]
fn live_offer_bend_on_steal_deferred_note_preserves_monotonicity_displacement_ordering_and_release_guard()
 {
    // Regression for A1.4: covers all four `offer_bend` defects on a steal-deferred note:
    // (1) monotonicity (`last_accepted`) updated while `!pending.started`;
    // (2) multiple bends before `pending.started` retained without silent overwrite;
    // (3) bends after `pending.started` still displaced by `+ fade` (matching compiled path);
    // (4) bends after `offer_note_off` (while in displaced release tail) rejected as orphan.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };

    // Part A: Two distinct bends before `pending.started`, plus one bend after `pending.started`,
    // must render bit-for-bit identically between compiled and live paths.
    let edges = [
        on(0, 60, 1.0),
        on(2 * Q, 67, 1.0),
        // Steals note 0; deferred start at `4*Q + 5 + FADE (= 4*Q + 133)`.
        on(4 * Q + 5, 72, 1.0),
        // Two distinct bends BEFORE `pending.started`:
        bend(4 * Q + 10, 2, 100.0),
        bend(4 * Q + 40, 2, 300.0),
        // One bend AFTER `pending.started` (offered at `8*Q`, displaced to `8*Q + 128`):
        bend(8 * Q, 2, -200.0),
        off(12 * Q, 2),
        off(16 * Q, 0),
        off(18 * Q, 1),
    ];
    let compiled = render_compiled_edges(stealing(compiled_only_notes(2), oldest), &edges, 24);
    let (live, counters, renderer) =
        render_live_edges(stealing(live_only(2, 2), oldest), &edges, 24);
    assert_same(
        &live,
        &compiled,
        "live bends before and after pending.started must match compiled displacement and order",
    );
    assert_eq!(counters.orphan_expressions(), 0);
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);

    // Part B: Direct monotonicity + post-release orphan checks while `!pending.started` and
    // during the displaced release tail.
    let plan = plan_with(stealing(live_only(1, 1), oldest));
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("open");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store =
        PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer).expect("live store");
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    let _first = control
        .offer_note_on(
            &mut store,
            SampleTime::new(0),
            slot,
            perty_engine::quantities::MidiNote::new(60).unwrap(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("first note");
    let stolen_in = control
        .offer_note_on(
            &mut store,
            SampleTime::new(10),
            slot,
            perty_engine::quantities::MidiNote::new(64).unwrap(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("steal-deferred note");
    control
        .offer_bend(
            &mut store,
            SampleTime::new(20),
            stolen_in,
            perty_engine::quantities::Cents::new(50.0).unwrap(),
        )
        .expect("first deferred bend");
    // Monotonicity fence: offering an earlier stamp (15 < 20) must be rejected.
    let non_monotone = control
        .offer_bend(
            &mut store,
            SampleTime::new(15),
            stolen_in,
            perty_engine::quantities::Cents::new(25.0).unwrap(),
        )
        .expect_err("backwards stamp after deferred bend must fail monotonicity");
    assert!(matches!(
        non_monotone,
        IngressRefused::NonMonotoneStamp { .. }
    ));
    // Release into displaced fade tail (ends = 30 + 128 = 158).
    control
        .offer_note_off(&mut store, SampleTime::new(30), stolen_in)
        .expect("displaced release");
    // Bend arriving during displaced release tail (40 < 158) must be rejected as orphan.
    let after_release = control
        .offer_bend(
            &mut store,
            SampleTime::new(40),
            stolen_in,
            perty_engine::quantities::Cents::new(75.0).unwrap(),
        )
        .expect_err("bend after displaced release must be refused as orphan");
    assert!(matches!(
        after_release,
        IngressRefused::OrphanExpression { .. }
    ));
    assert_eq!(store.counters().orphan_expressions(), 1);
}

#[test]
fn restealing_a_started_deferred_note_retires_post_steal_displaced_bends_without_orphans() {
    // Regression for Codex P2: a note that entered via fade steal keeps its `pending` record
    // after `pending.started == true`, so subsequent bends are displaced by `+ fade` into
    // `delayed_expressions`. If that note is then stolen at `cutoff` before a queued bend's
    // displaced stamp `at > cutoff`, `finish_steal` must retire the post-steal bend rather than
    // letting it reach the renderer after `Fade` as an orphan, while preserving any bend with
    // `at <= cutoff`.
    let oldest = perty_engine::ir::StealingPolicy::Oldest { fade: FADE };
    let run = |include_post_steal_bend: bool| {
        let plan = plan_with(stealing(live_only(1, 1), oldest));
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("open");
        let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("empty");
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &empty).expect("sched");
        let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
        let mut store =
            PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer).expect("store");
        let mut publication = arbiter();
        let slot = plan.resolve_note(ENVELOPE).expect("playable");
        let mut pcm = Vec::new();
        let mut render_block = |frames: usize,
                                scheduler: &mut CompiledEventScheduler,
                                renderer: &mut PreparedRenderer,
                                store: &mut PerformanceIngress| {
            let mut block = vec![0.0_f32; frames];
            scheduler
                .render_with_ingress(
                    renderer,
                    &mut publication,
                    Some(store),
                    AudioBlockMut::new(&mut block, frames, ChannelLayout::Mono).unwrap(),
                )
                .expect("render block");
            pcm.extend_from_slice(&block);
        };

        // Note 0 starts at 0; note 1 steals it at 10 (deferred start at 10 + 128 = 138).
        let _note0 = control
            .offer_note_on(
                &mut store,
                SampleTime::new(0),
                slot,
                perty_engine::quantities::MidiNote::new(60).unwrap(),
                perty_engine::quantities::Velocity::FULL,
            )
            .expect("note 0");
        let note1 = control
            .offer_note_on(
                &mut store,
                SampleTime::new(10),
                slot,
                perty_engine::quantities::MidiNote::new(64).unwrap(),
                perty_engine::quantities::Velocity::FULL,
            )
            .expect("note 1");

        // Render 4 quanta (frames 0..256) so note 1 has started (`pending.started == true`).
        render_block(256, &mut scheduler, &mut renderer, &mut store);

        // Offer two displaced bends on note 1 before draining their destination quanta:
        // - boundary bend at 260 -> displaced to 388 (equals steal cutoff 388, must land);
        // - post-steal bend at 300 -> displaced to 428 (strictly after cutoff 388, must retire).
        control
            .offer_bend(
                &mut store,
                SampleTime::new(260),
                note1,
                perty_engine::quantities::Cents::new(200.0).unwrap(),
            )
            .expect("boundary bend");
        if include_post_steal_bend {
            control
                .offer_bend(
                    &mut store,
                    SampleTime::new(300),
                    note1,
                    perty_engine::quantities::Cents::new(-500.0).unwrap(),
                )
                .expect("post-steal bend");
        }

        // Note 2 steals note 1 at cutoff = 388.
        let note2 = control
            .offer_note_on(
                &mut store,
                SampleTime::new(388),
                slot,
                perty_engine::quantities::MidiNote::new(67).unwrap(),
                perty_engine::quantities::Velocity::FULL,
            )
            .expect("note 2 steals note 1");
        control
            .offer_note_off(&mut store, SampleTime::new(600), note2)
            .expect("note 2 release");

        render_block(1024, &mut scheduler, &mut renderer, &mut store);
        let expected_retired = u64::from(include_post_steal_bend);
        assert_eq!(store.counters().orphan_expressions(), 0);
        assert_eq!(store.counters().expressions_after_steal(), expected_retired);
        assert_eq!(
            renderer.diagnostics().ingress_expressions_after_steal(),
            expected_retired
        );
        assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
        pcm
    };

    let with_retired = run(true);
    let without_post = run(false);
    assert_same(
        &with_retired,
        &without_post,
        "retiring a post-steal displaced bend must match omitting it while keeping the boundary bend",
    );
}

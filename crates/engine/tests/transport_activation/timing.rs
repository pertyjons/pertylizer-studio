//! Effective time, partitions and split callbacks.
use super::*;

#[test]
fn the_effective_point_is_the_same_under_every_host_partition() {
    // ADR-0050 clause 1's central property: the boundary is a function of the requested time,
    // `Q` and the clock alone, so it does not depend on how the host chops its callbacks.
    // The falsifier is direct — the same activation landing on a different output frame under
    // a different partition — and it is what rules out "the start of the next render call",
    // which would have been the simplest rule and is exactly the one ADR-0001 forbids.
    //
    // The activation seeks to a plan position where a note is already sounding, so the frame
    // the output changes on **is** the effective point, observed rather than reported.
    let partitions: [usize; 4] = [TOTAL, 256, 64, 37];
    let renders: Vec<Vec<f32>> = partitions
        .iter()
        .map(|block| seek_and_render(*block))
        .collect();
    let reference = renders.first().expect("four renders");
    for (index, rendered) in renders.iter().enumerate().skip(1) {
        assert_eq!(
            rendered, reference,
            "host partition {index} moved the activation"
        );
    }

    // And it landed where clause 1 says: the requested time is not on a boundary, so it
    // snapped forward to one, and the output shows it `Q` frames later than that — the
    // stream's declared latency, which clause 2 leaves alone.
    let sounding = reference
        .iter()
        .position(|sample| *sample > 0.5)
        .expect("the seek reaches a sounding note");
    assert_eq!(
        sounding as u64,
        4 * Q + Q,
        "the boundary at 4Q, heard Q frames later"
    );
}

#[test]
fn a_late_activation_takes_effect_at_the_clock_and_is_counted() {
    // ADR-0050 clause 1's preserving clamp for an activation. Building is off-thread work of
    // unbounded duration, so a candidate can be finished after its requested time has passed;
    // it then activates at the clock, and the counter is what makes that attributable rather
    // than leaving a seek that felt sluggish unexplained.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Render first, so the clock is already past the time the candidate will name.
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );
    let clock = renderer.clock();
    assert!(clock.as_u64() > 2 * Q, "the clock is past the request");

    let activation = control
        .plan_activation(&quiet, request(2 * Q, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        Q as usize,
        64,
        &mut out,
    );

    let retired = scheduler.collect().expect("it was adopted");
    assert_eq!(
        retired.effective(),
        Some(clock),
        "a late activation takes effect at the clock, not at the time it named"
    );
    assert_eq!(
        renderer.diagnostics().late_activations(),
        1,
        "and the displacement is counted rather than silent"
    );
}

#[test]
fn a_refused_call_adopts_nothing_even_when_the_boundary_is_the_clock() {
    // ADR-0050 clause 3: a refusal leaves the stream exactly as it was. The boundary-at-the-
    // clock branch used to adopt **before** the call was validated, so a caller that crossed
    // two streams' halves — or retried after a fault — got the error it deserved *and* a
    // stream that had already seeked. An independent review found it, and this is the shape
    // it found: the epoch check now runs first.
    //
    // The falsifier is the exchange. Before the repair the candidate had been swapped out and
    // `collect` would answer with a retired value; now the slot still holds it, so the same
    // call retried against the right renderer adopts normally.
    let plan = plan();
    let (mut mine, mut my_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let (_theirs, mut their_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");
    let mut arbiter = arbiter();

    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut mine, &quiet).expect("an empty stream prepares");

    // Requested at the clock itself, which is a boundary: `owned` is zero, so this is the
    // branch that adopts before rendering anything.
    let activation = mine
        .plan_activation(&quiet, request(0, 0))
        .expect("the candidate builds");
    let sequence = activation.sequence();
    scheduler
        .offer(&mut my_renderer, activation)
        .expect("the offer is accepted");

    let mut samples = vec![0.0_f32; 64];
    let output = AudioBlockMut::new(&mut samples, 64, ChannelLayout::Mono).expect("a shaped block");
    let refused = scheduler
        .render(&mut their_renderer, &mut arbiter, output)
        .expect_err("a renderer from another stream is refused");
    assert!(matches!(
        refused,
        perty_engine::schedule::ScheduledRenderError::EpochMismatch { .. }
    ));
    assert_eq!(
        scheduler.in_force(),
        ActivationSequence::INITIAL,
        "the refusal moved nothing"
    );
    assert!(
        scheduler.collect().is_none(),
        "and the candidate is still waiting rather than already adopted"
    );

    // Retried against its own renderer, the same call adopts. Two quanta, because a call
    // served entirely from the carry renders none and adoption waits for one — the rule that
    // keeps an adoption's release charge payable in the call that incurs it.
    let mut samples = vec![0.0_f32; 128];
    let output =
        AudioBlockMut::new(&mut samples, 128, ChannelLayout::Mono).expect("a shaped block");
    scheduler
        .render(&mut my_renderer, &mut arbiter, output)
        .expect("the stream renders");
    assert_eq!(scheduler.in_force(), sequence, "and only then");
}

#[test]
fn a_fault_in_either_half_of_a_split_silences_the_whole_callback() {
    // The host-profile specification's terminal contract is silence over the **complete**
    // current callback. ADR-0050 clause 4 renders a crossing block as two calls, and a
    // sub-call can only silence its own span — so a fault in the tail used to leave the
    // already-rendered head audible in the same callback. An independent review found it.
    //
    // The fault is induced with a publication store prepared for a smaller callback than the
    // one the tail asks for. The falsifier is the head: a note is sounding across it, so
    // without the repair those frames come back at full scale.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    // Prepared for a quarter of the block this test renders, which is what the tail overruns.
    let mut arbiter = PublicationArbiter::prepare(&common::profile(256, ChannelLayout::Mono))
        .expect("the smaller store is preparable");

    let held = admitted(&plan, &[note(&plan, 0, true)]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &held).expect("the held note prepares");

    let quiet = admitted(&plan, &[]);
    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    // One callback that crosses the boundary: the head renders four quanta the store can
    // serve, the tail asks for more than it was prepared for.
    let frames = 1_024;
    let mut samples = vec![0.0_f32; frames];
    let output =
        AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).expect("a shaped block");
    let fault = scheduler
        .render(&mut renderer, &mut arbiter, output)
        .expect_err("the tail cannot be published");
    assert!(
        matches!(
            fault,
            perty_engine::schedule::ScheduledRenderError::Publication(_)
        ),
        "the tail failed to publish, which is terminal: {fault}"
    );
    assert!(
        renderer.diagnostics().needs_reprepare(),
        "a publication fault ends the epoch"
    );

    assert!(
        samples.iter().all(|sample| *sample == 0.0),
        "the head was left audible after the tail faulted: {} of {frames} frames are not \
         silent",
        samples.iter().filter(|sample| **sample != 0.0).count()
    );
}

#[test]
fn a_withdrawn_candidate_leaves_the_partition_exactly_as_it_found_it() {
    // ADR-0050 clause 3's withdrawal, and the property that makes "a failed or abandoned
    // build costs nothing" checkable rather than asserted. The candidate is stamped against a
    // **working copy** of the minter; withdrawing drops the copy, and the authoritative table
    // never saw the mints.
    //
    // The falsifier is over-emission, which needs a partition small enough to exhaust: with
    // one simultaneous note declared, a leaked reservation makes the *next* build refuse.
    // Two earlier designs of this failed here — releasing the outstanding set back is not the
    // inverse of stamping, because a note paired inside the list has already spent its
    // generation.
    let plan = single_note_plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let one = admitted(&plan, &[note(&plan, 0, true)]);
    for attempt in 0..4 {
        let candidate = control
            .plan_activation(&one, request(4 * Q, 0))
            .unwrap_or_else(|error| panic!("attempt {attempt} could not build: {error}"));
        assert_eq!(candidate.outstanding(), 1, "the note holds one index");
        control
            .withdraw(candidate)
            .expect("the control withdraws its own candidate");
    }
}

#[test]
fn a_request_with_no_quantum_boundary_after_it_is_refused_at_the_build() {
    // The effective point is the first boundary at or after the requested time, so a request
    // in the final non-boundary frames of engine time has none. Accepting one would put a
    // candidate in the exchange that no boundary can ever adopt — and a permanently occupied
    // slot is indistinguishable from a stream that has simply not reached its boundary yet,
    // so every later offer is refused with nothing to explain it.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let refusal = control
        .plan_activation(
            &quiet,
            ActivationRequest {
                at: SampleTime::new(u64::MAX),
                position: PlanPosition::ZERO,
                loop_interval: None,
            },
        )
        .expect_err("no boundary exists at or after the last frame of engine time");
    assert!(matches!(
        refusal,
        perty_engine::stream::ActivationBuildError::BoundaryUnrepresentable { .. }
    ));

    // The frame one quantum earlier is the last one that does have a boundary, so the refusal
    // is about representability rather than about being near the end.
    let last = u64::MAX - (u64::MAX % u64::from(QUANTUM_FRAMES));
    let candidate = control
        .plan_activation(
            &quiet,
            ActivationRequest {
                at: SampleTime::new(last),
                position: PlanPosition::ZERO,
                loop_interval: None,
            },
        )
        .expect("the last representable boundary is still a legal request");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_fault_in_the_head_of_a_split_silences_the_tail_it_never_rendered() {
    // The other direction of the terminal contract, and the one the first version of this
    // coverage claim did not actually test. When the head faults, the tail is never rendered
    // at all — so it still holds whatever the caller's buffer held, which is as much a
    // violation of "silence over the complete callback" as leaving rendered audio behind.
    //
    // The falsifier is the buffer's prior contents: it is filled with full scale before the
    // call, so anything left unwritten comes back audible.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    // Too small even for the head, which asks for the four quanta the old mapping owns.
    let mut arbiter = PublicationArbiter::prepare(&common::profile(64, ChannelLayout::Mono))
        .expect("the smaller store is preparable");

    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");
    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let frames = 1_024;
    let mut samples = vec![1.0_f32; frames];
    let output =
        AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).expect("a shaped block");
    let fault = scheduler
        .render(&mut renderer, &mut arbiter, output)
        .expect_err("the head cannot be published");
    assert!(
        matches!(
            fault,
            perty_engine::schedule::ScheduledRenderError::Publication(_)
        ),
        "the head failed to publish, which is terminal: {fault}"
    );
    assert!(
        samples.iter().all(|sample| *sample == 0.0),
        "the tail was never rendered and never silenced: {} of {frames} frames are not silent",
        samples.iter().filter(|sample| **sample != 0.0).count()
    );
}

#[test]
fn a_block_the_renderer_cannot_serve_adopts_nothing() {
    // The block's shape is decided inside `PreparedRenderer::render`, which used to run
    // **after** the boundary-at-the-clock branch had already adopted. A layout mismatch is
    // retryable, so a caller that corrected it would find a stream that had silently seeked
    // and charged its release on a call that rendered nothing. An independent review found
    // it in exactly this branch.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Requested at the clock, which is a boundary: the branch that adopts before rendering.
    let activation = control
        .plan_activation(&quiet, request(0, 0))
        .expect("the candidate builds");
    let sequence = activation.sequence();
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    // Stereo against a mono plan: refused, and retryable.
    let mut samples = vec![0.0_f32; 128];
    let output =
        AudioBlockMut::new(&mut samples, 64, ChannelLayout::Stereo).expect("a shaped block");
    let refused = scheduler
        .render(&mut renderer, &mut arbiter, output)
        .expect_err("a layout the plan does not render is refused");
    assert!(
        matches!(
            refused,
            perty_engine::schedule::ScheduledRenderError::Render(
                perty_engine::diagnostics::RenderError::OutputBufferShape { .. }
            )
        ),
        "{refused}"
    );
    assert_eq!(
        scheduler.in_force(),
        ActivationSequence::INITIAL,
        "the refusal moved nothing"
    );
    assert!(
        scheduler.collect().is_none(),
        "and the candidate is still waiting rather than already adopted"
    );

    // Corrected, the same call adopts — and it is the call that charges the release, which
    // a call that had adopted and then failed would have lost. Two quanta, so the call
    // renders one rather than being served entirely from the carry.
    let mut samples = vec![0.0_f32; 128];
    let output =
        AudioBlockMut::new(&mut samples, 128, ChannelLayout::Mono).expect("a shaped block");
    scheduler
        .render(&mut renderer, &mut arbiter, output)
        .expect("the corrected block renders");
    assert_eq!(scheduler.in_force(), sequence);
    assert_eq!(
        arbiter.high_water(ProducerClass::Session),
        session_load(&plan),
        "the retry charged the release and its catch-up, which the refused call must not have charged"
    );
}

#[test]
fn snapping_to_a_boundary_is_not_lateness() {
    // ADR-0050 clause 1 defines a late activation as one whose requested time the clock has
    // already passed — the candidate was finished too slowly, which is the only thing the
    // counter is for. **Activating later than the requested time is not the same thing**:
    // every request that does not fall on a quantum boundary does that by construction.
    //
    // The falsifier is the counter on a perfectly prompt seek. An earlier revision tested
    // `effective > requested` and would have reported this one as delayed off-thread
    // preparation, which an independent review found.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Ahead of the clock, and deliberately off the grid: it snaps forward to 4Q.
    let activation = control
        .plan_activation(&quiet, request(3 * Q + 17, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );
    let retired = scheduler.collect().expect("it was adopted");
    assert_eq!(
        retired.effective(),
        Some(SampleTime::new(4 * Q)),
        "it did activate later than it asked, which is the snap"
    );
    assert_eq!(
        renderer.diagnostics().late_activations(),
        0,
        "but it was not late: the clock had not passed the time it named"
    );
}

#[test]
fn an_adoption_never_happens_in_a_call_that_renders_no_quantum() {
    // An adoption owes its boundary quantum one release charge, published by that call's own
    // publication pass. A call served entirely from the carry opens a window of no quanta,
    // which has no row for it — so adopting there leaves the debt owing, and a second
    // activation adopted at the same clock coalesces two release operations into one charge.
    // An independent review found it, and clause 7's catch-up will owe its quantum the same
    // way.
    //
    // **The rule is that adoption waits for a quantum, not that it waits for the debt.** A
    // first repair skipped the whole activation while any debt was outstanding, which delayed
    // an already-accepted candidate by a whole callback and so made its effective point a
    // function of the host's block size — the one property this slice exists to guarantee. A
    // second review found that. Waiting for a quantum costs nothing observable instead: a call
    // that renders none writes no audio and does not move the clock.
    //
    // The falsifier is the pairing: the call that moves the sequence must be the same call
    // that publishes the batch.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let activation = control
        .plan_activation(&quiet, request(0, 0))
        .expect("the candidate builds");
    let sequence = activation.sequence();
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    // One frame at a time. The stream opens with a whole quantum of carry, so the first
    // sixty-four calls render nothing at all.
    let owed = session_load(&plan);
    let mut adopted_at = None;
    for call in 0..(2 * QUANTUM_FRAMES) {
        let mut samples = [0.0_f32; 1];
        let output =
            AudioBlockMut::new(&mut samples, 1, ChannelLayout::Mono).expect("a shaped block");
        scheduler
            .render(&mut renderer, &mut arbiter, output)
            .expect("the stream renders");

        if scheduler.in_force() == sequence {
            adopted_at = Some(call);
            break;
        }
        assert_eq!(
            arbiter.high_water(ProducerClass::Session),
            EventCount::NONE,
            "nothing may be published before the activation that owes it is adopted"
        );
    }

    let adopted_at = adopted_at.expect("the activation is adopted once a quantum renders");
    assert!(
        adopted_at >= QUANTUM_FRAMES,
        "adoption waited for the carry to drain rather than happening on an empty call"
    );
    assert_eq!(
        arbiter.high_water(ProducerClass::Session),
        owed,
        "and the call that adopted is the call that charged its release"
    );
}

#[test]
fn an_activation_offered_after_its_time_has_passed_is_late() {
    // `SOUND-INV-018`'s rule verbatim: the clock had already passed `T` when the candidate
    // arrived. This is the case a snapping-based test cannot see — the request at 65 and the
    // clock at 128 snap to the same boundary, so the activation is displaced by nothing and
    // is still late, because building it took longer than the time it asked for. An
    // independent review found the implementation reporting it as prompt.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Move the clock, then ask for a time inside the quantum immediately before it — so the
    // request's own snap **is** the clock and the activation is displaced by nothing.
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        4 * Q as usize,
        64,
        &mut out,
    );
    let clock = renderer.clock();
    assert!(clock.as_u64() >= Q, "the clock has left the origin");
    assert_eq!(
        clock.as_u64() % Q,
        0,
        "the clock always stands on a quantum boundary"
    );
    let asked = clock.as_u64() - Q + 1;

    let activation = control
        .plan_activation(&quiet, request(asked, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        2 * Q as usize,
        64,
        &mut out,
    );

    let retired = scheduler.collect().expect("it was adopted");
    assert_eq!(
        retired.effective(),
        Some(clock),
        "it took effect at the clock, which is where its own snap would have put it anyway"
    );
    assert!(
        retired.was_late(),
        "so the displacement is zero — and it is still late, which is the distinction"
    );
    assert_eq!(renderer.diagnostics().late_activations(), 1);
}

#[test]
fn the_minter_stands_still_while_a_candidate_holds_a_snapshot_of_it() {
    // ADR-0050 clause 3 stamps a candidate against a **copy** of the authoritative table and
    // promotes that copy at collection. A stamping committed in between advances generations
    // the copy has never seen, and the promotion would rewind them — after which a later note
    // could be handed an identity that is already live, which is exactly what
    // `SOUND-INV-017`'s never-reused generation forbids. An independent review found the
    // rewind; the price of the copy is that the table stands still while one is outstanding.
    //
    // The falsifier is the refusal, and its converse: stamping is possible again the moment
    // the candidate is accounted for, whether it was withdrawn or collected.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let candidate = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    assert_eq!(control.outstanding_candidates(), 1);

    let refused = perty_engine::schedule::stamp_compiled(&mut control, &[])
        .expect_err("the minter may not move while a snapshot of it is adoptable");
    assert!(matches!(
        refused,
        perty_engine::schedule::SchedulePrepareError::CandidateOutstanding { outstanding: 1 }
    ));

    // Withdrawing accounts for it, and the table is free again.
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
    assert_eq!(control.outstanding_candidates(), 0);
    let _again = perty_engine::schedule::stamp_compiled(&mut control, &[])
        .expect("a withdrawn candidate strands nothing");

    // So does collecting one, which is the other way a candidate is accounted for.
    let adopted = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("a second candidate builds");
    scheduler
        .offer(&mut renderer, adopted)
        .expect("the offer is accepted");
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );
    let retired = scheduler.collect().expect("it was adopted");
    control
        .adopted(retired)
        .expect("the control promotes its own retirement");
    assert_eq!(control.outstanding_candidates(), 0);
    let _after = perty_engine::schedule::stamp_compiled(&mut control, &[])
        .expect("and a collected one strands nothing either");
}

#[test]
fn a_crossing_release_does_not_truncate_an_unrelated_voice_steal_fade() {
    let plan = common::admit(
        &gated_constant_stealing(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let future = vec![
        keyed(&plan, 4 * Q, 64, true),
        keyed(&plan, 5 * Q, 67, true),
        keyed(&plan, 5 * Q + Q / 2, 70, true),
        keyed(&plan, 9 * Q, 64, false),
        keyed(&plan, 10 * Q, 67, false),
        keyed(&plan, 11 * Q, 70, false),
    ];
    let mut crossing = vec![keyed(&plan, 0, 60, true)];
    crossing.extend(future.iter().copied());
    crossing.push(keyed(&plan, 6 * Q, 60, false));
    crossing.sort_by_key(|event| event.position());
    let run = |events: &[PlanEvent]| {
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
        let mut scheduler =
            CompiledEventScheduler::prepare(&mut control, &admitted(&plan, &[])).unwrap();
        let activation = control
            .plan_activation(&admitted(&plan, events), request(0, 3 * Q))
            .unwrap();
        scheduler.offer(&mut renderer, activation).unwrap();
        let mut samples = Vec::new();
        drive(
            &mut scheduler,
            &mut renderer,
            &mut arbiter(),
            TOTAL,
            17,
            &mut samples,
        );
        samples
    };
    let expected = run(&future);
    assert!(expected.iter().any(|sample| *sample > 1.0 && *sample < 2.0));
    assert_eq!(run(&crossing), expected);
}

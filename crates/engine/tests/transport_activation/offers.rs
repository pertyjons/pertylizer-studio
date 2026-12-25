//! Refused, withdrawn and foreign offers.
use super::*;

#[test]
fn an_offer_is_refused_when_it_supersedes_a_state_no_longer_in_force() {
    // ADR-0050 clause 6. Two candidates built against one in-force value are ordered rather
    // than raced: the first adopted moves the value and the second is refused, so a
    // superseded intent can never activate after the intent that replaced it.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // **Both** built against the one value in force, which is what clause 6 deliberately
    // allows: building competing candidates is fine, and it is acceptance that orders them.
    let first = control
        .plan_activation(&quiet, request(Q, 0))
        .expect("the first candidate builds");
    let second = control
        .plan_activation(&quiet, request(8 * Q, 0))
        .expect("and so does a competitor, against the same in-force value");
    assert_eq!(
        first.supersedes(),
        second.supersedes(),
        "two candidates built before either was accepted name one predecessor"
    );

    let adopted = first.sequence();
    scheduler
        .offer(&mut renderer, first)
        .expect("the first offer is accepted");

    // Adopt it by rendering past its boundary, then collect so the control is free again.
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        4 * Q as usize,
        64,
        &mut out,
    );
    let retired = scheduler
        .collect()
        .expect("adoption produced a retired value");
    assert_eq!(retired.sequence(), adopted, "the value in force moved");
    control
        .adopted(retired)
        .expect("the control promotes its own retirement");

    // The competitor named the value that was in force before the first activation, and that
    // value has moved. A superseded intent can therefore never activate after the intent that
    // replaced it, however long the caller held on to it.
    let (returned, refusal) = scheduler
        .offer(&mut renderer, second)
        .expect_err("its predecessor is no longer in force");
    assert_eq!(
        refusal,
        ActivationRefused::Superseded {
            supersedes: ActivationSequence::INITIAL,
            in_force: adopted,
        }
    );
    assert_eq!(
        renderer.diagnostics().refused_activations(),
        1,
        "a refusal is counted: a stream that declines every seek must not look like one that \
         adopts them"
    );

    // The candidate comes back so the control can withdraw it, which restores nothing
    // because nothing was taken — the working copy it carried is dropped with it.
    control
        .withdraw(returned)
        .expect("the control withdraws its own candidate");
}

#[test]
fn an_offer_is_refused_while_a_retired_activation_is_uncollected() {
    // `HOST-INV-022`: the exchange is one slot in both directions, and an offer while it is
    // occupied is backpressure rather than a fault. This is the occupancy that means the
    // off-thread half has fallen behind, and it is reported as itself rather than as a
    // pending candidate.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let first = control
        .plan_activation(&quiet, request(Q, 0))
        .expect("the first candidate builds");
    let adopted = first.sequence();
    scheduler
        .offer(&mut renderer, first)
        .expect("the first offer is accepted");
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        4 * Q as usize,
        64,
        &mut out,
    );

    // Deliberately **not** collected. Building a second candidate is still allowed —
    // ADR-0050 clause 6 says "outstanding" means *accepted at the offer and not yet
    // collected*, and it deliberately permits two candidates to be built against one
    // in-force value. An earlier revision refused the build instead, which removed the very
    // race the sequence exists to resolve; an independent review found it.
    let second = control
        .plan_activation(&quiet, request(8 * Q, 0))
        .expect("a candidate still builds while a retired value is uncollected");

    // It is the **offer** that refuses, and as itself. The candidate is also superseded —
    // adoption moved the value and the control has not collected the proof — but reporting
    // that would name the consequence and hide the cause, which is that this half has not
    // kept up.
    let (returned, refusal) = scheduler
        .offer(&mut renderer, second)
        .expect_err("the slot still holds a retired value");
    assert_eq!(refusal, ActivationRefused::RetiredUncollected);
    control
        .withdraw(returned)
        .expect("the control withdraws its own candidate");

    let retired = scheduler.collect().expect("the retired value is there");
    assert_eq!(retired.sequence(), adopted, "the value in force moved");
    control
        .adopted(retired)
        .expect("the control promotes its own retirement");
    let third = control
        .plan_activation(&quiet, request(8 * Q, 0))
        .expect("and the control builds against the value now in force");
    let fourth = control
        .plan_activation(&quiet, request(16 * Q, 0))
        .expect("as does its competitor");
    scheduler
        .offer(&mut renderer, third)
        .expect("the first of them is accepted");

    // The other occupancy, and the reason the two are separate variants: a pending candidate
    // means the audio thread has not reached the boundary yet, which is a wait rather than a
    // half that has fallen behind.
    let (returned, refusal) = scheduler
        .offer(&mut renderer, fourth)
        .expect_err("a candidate is already waiting to be adopted");
    assert_eq!(refusal, ActivationRefused::AlreadyPending);
    control
        .withdraw(returned)
        .expect("the control withdraws its own candidate");
}

/// Which prepared node the envelope's gate lives on.

#[test]
fn a_candidate_from_another_stream_is_refused_as_stale() {
    // ADR-0032 clause 20's rule, applied to an activation: an epoch that is not this
    // stream's names a stream that has ended, and adopting one would move this stream's
    // anchor to a position another stream chose.
    let plan = plan();
    let (mut mine, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let (mut theirs, _their_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");

    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut mine, &quiet).expect("an empty stream prepares");
    let their_quiet = admitted(&plan, &[]);
    let _their_scheduler = CompiledEventScheduler::prepare(&mut theirs, &their_quiet)
        .expect("their stream prepares too");

    let foreign = theirs
        .plan_activation(&their_quiet, request(4 * Q, 0))
        .expect("their candidate builds");
    let (returned, refusal) = scheduler
        .offer(&mut renderer, foreign)
        .expect_err("a candidate from another stream is stale");
    assert!(matches!(refusal, ActivationRefused::StaleEpoch { .. }));
    theirs
        .withdraw(returned)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_retirement_from_another_stream_is_refused_rather_than_promoted() {
    // Promotion installs an anchor, a **minter** and an outstanding set together, so a value
    // collected from another stream's scheduler would make this control mint from a table its
    // own renderer treats as foreign — every note it then placed would be filtered as someone
    // else's and the stream would go silent with nothing to point at.
    //
    // The falsifier is the identity: after the refusal this control must still mint from its
    // own table, which is what its renderer answers to. An independent review found the first
    // version checking only whether the value had been adopted at all.
    let plan = plan();
    let (mut mine, mut my_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let (mut theirs, mut their_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");
    let mut their_arbiter = arbiter();

    let quiet = admitted(&plan, &[]);
    let mut my_scheduler =
        CompiledEventScheduler::prepare(&mut mine, &quiet).expect("an empty stream prepares");
    let their_quiet = admitted(&plan, &[]);
    let mut their_scheduler = CompiledEventScheduler::prepare(&mut theirs, &their_quiet)
        .expect("their stream prepares too");

    // Their stream adopts an activation and retires it.
    let theirs_candidate = theirs
        .plan_activation(&their_quiet, request(Q, 0))
        .expect("their candidate builds");
    their_scheduler
        .offer(&mut their_renderer, theirs_candidate)
        .expect("their offer is accepted");
    let mut out = Vec::new();
    drive(
        &mut their_scheduler,
        &mut their_renderer,
        &mut their_arbiter,
        4 * Q as usize,
        64,
        &mut out,
    );
    let foreign = their_scheduler
        .collect()
        .expect("their adoption produced a retired value");

    let (returned, refusal) = mine
        .adopted(foreign)
        .expect_err("a retirement from another stream is not this control's to promote");
    assert!(matches!(
        refusal,
        perty_engine::stream::ActivationCollectError::ForeignStream { .. }
    ));

    // **And it comes back.** A retirement is the only proof its own control has that
    // adoption happened; consuming one handed to the wrong control would leave the right one
    // stuck on its previous sequence with every later candidate refused as superseded.
    theirs
        .adopted(returned)
        .expect("the control it belongs to can still promote it");

    // Still minting from its own table: a candidate this control builds is still one its own
    // renderer accepts, which is the property the refusal protects.
    let sounding = admitted(&plan, &[note(&plan, 0, true)]);
    let candidate = mine
        .plan_activation(&sounding, request(0, 0))
        .expect("the control still builds against its own partition");
    my_scheduler
        .offer(&mut my_renderer, candidate)
        .expect("and its own scheduler accepts it");
}

#[test]
fn an_offer_paired_with_another_streams_renderer_counts_nothing() {
    // The refusal counters belong to the stream that was offered to. Attributing this
    // stream's refusal to a renderer that is not its half would put a diagnostic on a stream
    // that was never asked anything, and `render` would later refuse the same pairing as an
    // epoch mismatch — so the offer refuses it one call earlier and touches no counter.
    let plan = plan();
    let (mut mine, my_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let (mut theirs, mut their_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");

    let quiet = admitted(&plan, &[]);
    let mut my_scheduler =
        CompiledEventScheduler::prepare(&mut mine, &quiet).expect("an empty stream prepares");
    let their_quiet = admitted(&plan, &[]);
    let _their_scheduler = CompiledEventScheduler::prepare(&mut theirs, &their_quiet)
        .expect("their stream prepares too");

    let candidate = mine
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    let (returned, refusal) = my_scheduler
        .offer(&mut their_renderer, candidate)
        .expect_err("the renderer is not this schedule's half");
    assert!(matches!(refusal, ActivationRefused::ForeignRenderer { .. }));
    assert_eq!(
        their_renderer.diagnostics().refused_activations(),
        0,
        "a stream that was never offered anything must not carry the refusal"
    );
    assert_eq!(my_renderer.diagnostics().refused_activations(), 0);
    mine.withdraw(returned)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_release_with_no_note_on_at_all_is_refused_rather_than_absorbed() {
    // ADR-0050 clause 5 omits a release whose note-on **precedes the anchor**. A release with
    // no note-on on either side is a malformed timeline, and `AdmittedCompiledStream` does not
    // check pairing — so the history pass has to refuse it. An independent review found a
    // saturating subtraction absorbing it instead, which turned a malformed list into a
    // successful activation the stamper never got to see.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let malformed = admitted(&plan, &[note(&plan, 0, false)]);
    let refusal = control
        .plan_activation(&malformed, request(4 * Q, 8 * Q))
        .expect_err("a release with nothing to pair it with is not a seek");
    assert!(matches!(
        refusal,
        perty_engine::stream::ActivationBuildError::Stamp(
            perty_engine::schedule::SchedulePrepareError::UnmatchedRelease { .. }
        )
    ));
}

#[test]
fn a_retirement_reports_the_cursor_and_anchor_it_replaced() {
    // ADR-0050 clause 3 exchanges an atomic set. The allocations come back by being swapped;
    // the anchor and cursor are values with nowhere to go, and an earlier revision simply
    // overwrote them — so a collected retirement could not describe the state it claimed to
    // return. An independent review found the hole. ADR-0055 prevents a loop from entering
    // active state until runtime wrapping exists, so no active loop belongs in this fixture.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();

    // Advance an outgoing schedule with two edges so its retirement has a cursor to report.
    let two = admitted(&plan, &[note(&plan, 0, true), note(&plan, Q, false)]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &two).expect("the outgoing stream prepares");
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        2 * Q as usize,
        64,
        &mut out,
    );

    // Replace it, and read back what the replacement retired.
    let quiet = admitted(&plan, &[]);
    let replacement = control
        .plan_activation(&quiet, request(8 * Q, 0))
        .expect("the replacement builds");
    scheduler
        .offer(&mut renderer, replacement)
        .expect("the offer is accepted");
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );
    let retired = scheduler.collect().expect("the replacement was adopted");
    let state = retired
        .retired()
        .expect("an adopted activation reports what it replaced");
    assert!(
        state.cursor > 0,
        "and so does how far the replaced schedule had been released"
    );
    assert_eq!(
        state.anchor.time(),
        SampleTime::ZERO,
        "and the mapping it was running under"
    );
}

#[test]
fn a_stamping_refusal_names_the_event_in_the_stream_the_caller_admitted() {
    // The suffix is derived here — history dropped, crossing-note releases omitted — so an
    // index into it names a position in a list the caller has never seen. An independent
    // review found a refusal reporting the fourth event of a stream as its first, which sends
    // whoever has to fix the timeline to the wrong place.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Three well-formed events before the destination, then a release with nothing to pair.
    let malformed = admitted(
        &plan,
        &[
            note(&plan, 0, true),
            note(&plan, Q, false),
            note(&plan, 2 * Q, true),
            note(&plan, 3 * Q, false),
            note(&plan, 12 * Q, false),
        ],
    );
    let refusal = control
        .plan_activation(&malformed, request(4 * Q, 8 * Q))
        .expect_err("the trailing release has no note-on on either side");
    match refusal {
        perty_engine::stream::ActivationBuildError::Stamp(
            perty_engine::schedule::SchedulePrepareError::UnmatchedRelease { event_index },
        ) => assert_eq!(
            event_index, 4,
            "the index names the caller's own list, not the suffix this builder derived"
        ),
        other => panic!("unexpected refusal: {other}"),
    }
}

#[test]
fn a_stream_has_one_schedule_and_a_second_is_refused() {
    // The exchange is what orders activations, and two schedulers are two exchanges: a
    // candidate superseding one sequence could be accepted by each, and since adoption is
    // infallible both would then adopt. `SOUND-INV-018`'s first-adopted-wins rule is a
    // property of **one** exchange. An independent review found a second scheduler creating a
    // second one silently — a repair for it had made a second scheduler inherit the
    // transport state, which made the duplication work rather than removing it.
    //
    // A schedule is replaced by an **activation**, which is what ADR-0050 exists to provide.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("the first one prepares");
    assert!(control.has_scheduler());

    let refused = CompiledEventScheduler::prepare(&mut control, &quiet)
        .expect_err("a stream has one schedule");
    assert!(matches!(
        refused,
        perty_engine::schedule::SchedulePrepareError::SchedulerExists
    ));
}

#[test]
fn withdrawal_refuses_what_is_not_this_controls_to_drop() {
    // Dropping a foreign candidate would free the owning control's snapshot while
    // decrementing a counter that is not its own, leaving that control unable to stamp for
    // the rest of the stream. Dropping a **retirement** would destroy the only proof its
    // owner has that adoption happened. An independent review found both, and they are the
    // same mistake `adopted` already refuses.
    let plan = plan();
    let (mut mine, _my_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let (mut theirs, mut their_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");
    let mut their_arbiter = arbiter();

    let quiet = admitted(&plan, &[]);
    let _mine = CompiledEventScheduler::prepare(&mut mine, &quiet).expect("mine prepares");
    let their_quiet = admitted(&plan, &[]);
    let mut their_scheduler = CompiledEventScheduler::prepare(&mut theirs, &their_quiet)
        .expect("their stream prepares too");

    let theirs_candidate = theirs
        .plan_activation(&their_quiet, request(4 * Q, 0))
        .expect("their candidate builds");
    let (returned, error) = mine
        .withdraw(theirs_candidate)
        .expect_err("a candidate from another stream is not this control's to drop");
    assert!(matches!(
        error,
        perty_engine::stream::ActivationCollectError::ForeignStream { .. }
    ));
    assert_eq!(
        mine.outstanding_candidates(),
        0,
        "and the refusal moved no counter of this control's"
    );

    // It goes back, so its owner can still account for it.
    theirs
        .withdraw(returned)
        .expect("its own control withdraws it");
    assert_eq!(theirs.outstanding_candidates(), 0);

    // A retirement is not a candidate either.
    let adopted = theirs
        .plan_activation(&their_quiet, request(0, 0))
        .expect("a second candidate builds");
    their_scheduler
        .offer(&mut their_renderer, adopted)
        .expect("the offer is accepted");
    let mut out = Vec::new();
    drive(
        &mut their_scheduler,
        &mut their_renderer,
        &mut their_arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );
    let retirement = their_scheduler.collect().expect("it was adopted");
    let (returned, error) = theirs
        .withdraw(retirement)
        .expect_err("a retirement carries the proof its control needs to promote");
    assert!(matches!(
        error,
        perty_engine::stream::ActivationCollectError::AlreadyAdopted
    ));
    theirs
        .adopted(returned)
        .expect("and it still promotes, because withdrawal gave it back");
}

#[test]
fn a_retirement_reports_the_displacement_its_events_were_read_under() {
    // A retired schedule's event list carries the times it was **stamped** at; the schedule
    // added its activation shift at every read. Adoption overwrites the live shift, so a
    // retirement that did not carry its own would describe its events against a displacement
    // that is no longer anywhere. An independent review found the gap.
    //
    // The falsifier is an off-grid first activation: it displaces its stream, and the second
    // activation's retirement has to report that displacement rather than zero.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Off the grid: the boundary snaps forward, so the whole placed stream shifts with it.
    let first = control
        .plan_activation(&quiet, request(2 * Q + 17, 0))
        .expect("the first candidate builds");
    scheduler
        .offer(&mut renderer, first)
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
    let effective = retired.effective().expect("it took effect");
    let displacement = effective.as_u64() - (2 * Q + 17);
    assert!(displacement > 0, "an off-grid request is displaced");
    control
        .adopted(retired)
        .expect("the control promotes its own retirement");

    // The second activation retires that displaced schedule.
    let second = control
        .plan_activation(&quiet, request(16 * Q, 0))
        .expect("the second candidate builds");
    scheduler
        .offer(&mut renderer, second)
        .expect("the offer is accepted");
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        16 * Q as usize,
        64,
        &mut out,
    );
    let retired = scheduler.collect().expect("the second was adopted");
    let state = retired
        .retired()
        .expect("an adopted activation reports what it replaced");
    assert_eq!(
        state.shift,
        perty_engine::time::FrameCount::new(displacement),
        "the retirement carries the displacement its own events were read under"
    );
}

#[test]
fn an_offer_into_a_faulted_stream_is_refused_rather_than_trapped() {
    // After a terminal fault no later call advances toward a boundary, so an accepted
    // candidate would sit in the exchange forever: adoption never comes, `collect` never
    // yields it, and the control cannot withdraw a value it no longer holds. Reporting an
    // impossible state change as accepted is what this refuses. An independent review found
    // it.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    // A store too small for the callback below, which faults the stream terminally.
    let mut arbiter = PublicationArbiter::prepare(&common::profile(64, ChannelLayout::Mono))
        .expect("the smaller store is preparable");
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let mut samples = vec![0.0_f32; 1_024];
    let output =
        AudioBlockMut::new(&mut samples, 1_024, ChannelLayout::Mono).expect("a shaped block");
    let _fault = scheduler
        .render(&mut renderer, &mut arbiter, output)
        .expect_err("the window exceeds the prepared store");
    assert!(renderer.diagnostics().needs_reprepare(), "the stream ended");

    let candidate = control
        .plan_activation(&quiet, request(16 * Q, 0))
        .expect("the candidate still builds — the control does not know the stream ended");
    let (returned, refusal) = scheduler
        .offer(&mut renderer, candidate)
        .expect_err("a faulted stream cannot adopt anything");
    assert_eq!(refusal, ActivationRefused::StreamFaulted);

    // Which is what lets the control account for it rather than losing it.
    control
        .withdraw(returned)
        .expect("the control withdraws its own candidate");
    assert_eq!(control.outstanding_candidates(), 0);
}

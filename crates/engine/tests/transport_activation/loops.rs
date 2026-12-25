//! Loops and their repeating pass.
use super::*;

#[test]
fn ordinary_activation_refuses_loops_despite_the_separate_exclusive_owner() {
    // Off-thread checks admit density and polyphony, but this scheduler cannot wrap.
    // ADR-0065's separate owner does not let an ordinary activation advertise a loop
    // and then play silently past its end.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let interval = LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(4 * Q))
        .expect("a positive interval");
    let scheduler_before = scheduler.in_force();
    let control_before = control.in_force();
    let activation = control
        .plan_activation(
            &quiet,
            ActivationRequest {
                at: SampleTime::new(2 * Q),
                position: PlanPosition::ZERO,
                loop_interval: Some(interval),
            },
        )
        .expect("the candidate passes the off-thread loop bounds");
    let (activation, refusal) = scheduler
        .offer(&mut renderer, activation)
        .expect_err("ordinary activation cannot play a loop");
    assert_eq!(
        refusal,
        ActivationRefused::LoopPlaybackUnsupported {
            start: interval.start(),
            end: interval.end(),
        }
    );
    assert_eq!(
        renderer.diagnostics().refused_activations(),
        1,
        "the unsupported offer is visible"
    );
    assert_eq!(
        scheduler.in_force(),
        scheduler_before,
        "refusal leaves the scheduler's active sequence unchanged"
    );
    assert_eq!(
        control.in_force(),
        control_before,
        "refusal leaves the control's active sequence unchanged"
    );
    assert!(
        scheduler.collect().is_none(),
        "refusal leaves neither a pending candidate nor a retired value"
    );
    control
        .withdraw(activation)
        .expect("a refused candidate still costs the control nothing");
}

#[test]
fn a_loops_repeating_pass_charges_a_steals_expansion_where_it_lands() {
    // ADR-0058 clause 7 in the loop's own admission. Inside the loop a third note takes the
    // first, so its reset and its start land `fade` frames after its note-on — in a quantum
    // that already holds the compiled share's worth of writes. The authored stream admits:
    // no window of it holds more than the share. The pass that repeats holds two more where
    // the expansion lands, and the loop is refused on its density rule. The anchor is past
    // the loop's events so the suffix carries none of them: only the repeating pass can see
    // the collision, which is what makes this its subject. An independent read found the
    // pass charging the authored position alone.
    let plan = common::admit(
        &gated_constant_stealing(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");
    let gate = plan
        .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
        .expect("the envelope declares a gate parameter");
    let share = plan.compiled_event_share().get() as u64;
    let lands = 10 * Q + 128;
    let mut events = vec![
        keyed(&plan, 8 * Q, 60, true),
        keyed(&plan, 9 * Q, 67, true),
        keyed(&plan, 10 * Q, 72, true),
    ];
    events.extend((0..share).map(|_| {
        PlanEvent::new(
            PlanPosition::new(lands),
            CompiledPayload::SetParameter {
                slot: gate,
                value: perty_engine::quantities::ParameterValue::ONE,
            },
        )
    }));
    events.push(keyed(&plan, 14 * Q, 67, false));
    events.push(keyed(&plan, 15 * Q, 72, false));
    let stream = admitted(&plan, &events);
    let interval = LoopInterval::new(PlanPosition::new(8 * Q), PlanPosition::new(16 * Q))
        .expect("a positive interval");
    let refusal = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(16 * Q),
                position: PlanPosition::new(16 * Q),
                loop_interval: Some(interval),
            },
        )
        .expect_err("the expansion puts two more writes into a full quantum");
    assert!(
        matches!(
            refusal,
            ActivationBuildError::Loop {
                source: AdmissionError::LoopWindowOverShare { .. },
                ..
            }
        ),
        "expected the loop's density refusal, got {refusal:?}"
    );
}

#[test]
fn a_loops_crossing_release_closes_its_own_key_and_not_a_note_open_inside() {
    // The repeating pass pairs by key as `stamp_into` does. Key A opens before the loop and
    // is released inside it; keys B, C and D open inside it before any of them closes. The
    // pass holds three at once, one over what the producer admits, so the loop is refused —
    // and it is refused on the loop's own rule, because the history holds two at most and
    // the suffix from the anchor opens one. A pass keyed by node alone would let A's
    // release close B, count a peak of two, and admit a loop whose first real wrap over-emits.
    let plan = common::admit(
        &gated_constant(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let stream = admitted(
        &plan,
        &[
            keyed(&plan, 0, 60, true),
            keyed(&plan, 9 * Q, 67, true),
            keyed(&plan, 10 * Q, 60, false),
            keyed(&plan, 11 * Q, 72, true),
            keyed(&plan, 12 * Q, 74, true),
            keyed(&plan, 13 * Q, 67, false),
            keyed(&plan, 14 * Q, 72, false),
            keyed(&plan, 15 * Q, 74, false),
        ],
    );
    let interval = LoopInterval::new(PlanPosition::new(8 * Q), PlanPosition::new(16 * Q))
        .expect("a positive interval");
    let refusal = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(12 * Q),
                position: PlanPosition::new(12 * Q),
                loop_interval: Some(interval),
            },
        )
        .expect_err("the repeating pass holds three notes against a producer admitted two");
    match refusal {
        ActivationBuildError::Loop {
            source: AdmissionError::LoopPolyphonyOverProducer { requested, .. },
            ..
        } => assert_eq!(
            requested.get(),
            3,
            "B, C and D are open together inside the loop"
        ),
        other => panic!("expected the loop's polyphony refusal, got {other:?}"),
    }
}

#[test]
fn a_loop_whose_extension_does_not_fit_is_refused_at_the_build() {
    // ADR-0046 clause 4 admits a loop by checking the periodic extension of `[start, end)`
    // against a sliding `Q`-frame window, and ADR-0050 clause 3 wants the interval **already
    // admitted** when it joins the atomic set. `LoopInterval::new` proves only that the
    // interval is positive — so without this the first wrap faults at publication, which ends
    // the stream instead of refusing the state change. An independent review found the gap,
    // and this is `admit_loop`'s first caller.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    // A stream that fits its share linearly: four writes inside two frames is nothing
    // against a share of ninety-six.
    let gate = plan
        .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
        .expect("the envelope declares a gate parameter");
    let write = |position: u64| {
        PlanEvent::new(
            PlanPosition::new(position),
            CompiledPayload::SetParameter {
                slot: gate,
                value: perty_engine::quantities::ParameterValue::ZERO,
            },
        )
    };
    let stream = admitted(&plan, &[write(0), write(0), write(1), write(1)]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");

    // Wrapped every two frames, those four events appear thirty-four times in one window —
    // `ceil(Q / 2) + 2` copies — which is well past the share the linear list fitted inside.
    let dense = LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(2)).expect("positive");
    let refusal = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(4 * Q),
                position: PlanPosition::ZERO,
                loop_interval: Some(dense),
            },
        )
        .expect_err("the periodic extension does not fit the compiled share");
    assert!(
        matches!(
            refusal,
            perty_engine::stream::ActivationBuildError::Loop { .. }
        ),
        "{refusal}"
    );

    // The same stream with a loop long enough to hold it is admitted.
    let roomy = LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(16 * Q)).expect("positive");
    let candidate = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(4 * Q),
                position: PlanPosition::ZERO,
                loop_interval: Some(roomy),
            },
        )
        .expect("a loop whose extension fits is admitted");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_loop_is_judged_on_the_pass_that_repeats_not_the_suffix_it_carries() {
    // ADR-0046 clause 4 judges what **repeats**. An activation that enters a loop late carries
    // a suffix beginning at its own position, so the suffix skips everything in
    // `[loop_start, request.position)` -- which every wrap after the first replays. Judging it
    // admits an interval whose second pass overruns. An independent review found the subject.
    //
    // The construction is exact, and it is the wrap that makes the collision: the share is
    // ninety-six, the loop is `[100, 300)` and its length is 200. Ninety-six writes sit at 110
    // and one at 290, and the activation is requested at 260 -- past the ninety-six, so the
    // suffix carries only the write at 290. The repeating pass carries both, and its second
    // copy puts the ninety-six at 310, twenty frames from the single write at 290: ninety-seven
    // in one quantum window, and the interval is refused.
    //
    // The raw stream admits: 110 and 290 are 180 frames apart, so no window of it holds more
    // than the ninety-six writes. Only the loop can bring them together, which is why this is
    // `admit_loop`'s subject and not admission's.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    let gate = plan
        .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
        .expect("the envelope declares a gate parameter");
    let write = |position: u64| {
        PlanEvent::new(
            PlanPosition::new(position),
            CompiledPayload::SetParameter {
                slot: gate,
                value: perty_engine::quantities::ParameterValue::ZERO,
            },
        )
    };
    let mut events: Vec<PlanEvent> = (0..96).map(|_| write(110)).collect();
    events.push(write(290));
    let stream = admitted(&plan, &events);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");

    let interval = LoopInterval::new(PlanPosition::new(100), PlanPosition::new(300))
        .expect("a positive interval");
    let refusal = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(8 * Q),
                position: PlanPosition::new(260),
                loop_interval: Some(interval),
            },
        )
        .expect_err("the pass that repeats overruns the compiled share");
    assert!(
        matches!(
            refusal,
            ActivationBuildError::Loop {
                source: AdmissionError::LoopWindowOverShare { requested, share, .. },
                ..
            } if requested.get() == 97 && share.get() == 96
        ),
        "the writes the suffix skips are the ones that collide at the wrap: {refusal:?}"
    );
}

#[test]
fn a_crossing_release_still_counts_in_the_repeating_pass() {
    // ADR-0051 clause 5 omits a crossing release's **identity** and keeps its gate write: a
    // bare `SetParameter` of `ZERO` at the release's own position. So the position still
    // carries an event, and the repeating pass still has to count it. Treating the omission
    // as removing the event undercounts by one per crossing release and admits an interval
    // whose wrap would overrun the compiled share -- an admitted plan reaching a runtime
    // miss, which ADR-0046 clause 3 exists to remove. An independent review of the merge
    // found exactly that.
    //
    // The construction is exact. The share is ninety-six. A crossing release sits at 105 and
    // ninety-six writes at 250; the loop is `[100, 300)`, so the release's wrapped copy lands
    // at 305 -- fifty-five frames from the writes, inside one quantum window. Counting the
    // release gives ninety-seven against a share of ninety-six and the interval is refused;
    // dropping it gives ninety-six and the interval is wrongly admitted.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    let gate = plan
        .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
        .expect("the envelope declares a gate parameter");
    let mut events = vec![note(&plan, 0, true), note(&plan, 105, false)];
    events.extend((0..96).map(|_| {
        PlanEvent::new(
            PlanPosition::new(250),
            CompiledPayload::SetParameter {
                slot: gate,
                value: perty_engine::quantities::ParameterValue::ZERO,
            },
        )
    }));
    let stream = admitted(&plan, &events);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");

    // Anchored at 100, so the note-on at 0 is history and the release at 105 is the crossing
    // one whose identity the suffix omits and whose gate write it keeps.
    let interval = LoopInterval::new(PlanPosition::new(100), PlanPosition::new(300))
        .expect("a positive interval");
    let refusal = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(4 * Q),
                position: PlanPosition::new(100),
                loop_interval: Some(interval),
            },
        )
        .expect_err("the repeating pass overruns the compiled share");
    assert!(
        matches!(
            refusal,
            ActivationBuildError::Loop {
                source: AdmissionError::LoopWindowOverShare { requested, share, .. },
                ..
            } if requested.get() == 97 && share.get() == 96
        ),
        "the crossing release is the ninety-seventh event: {refusal:?}"
    );
}

#[test]
fn a_loop_is_admitted_against_the_pass_that_repeats_not_the_one_that_starts() {
    // An activation may enter a loop late. The first pass then skips the events between the
    // loop's start and the seek destination — but every wrap after it re-anchors at the
    // loop's start and plays them, so a skipped prefix is part of what repeats. An
    // independent review found the check reading the first pass and letting one through.
    //
    // The construction is exact. The share is ninety-six, the loop is `[0, 300)` and the
    // destination is 200. Ninety-six writes sit at 250 and one at 10; the first pass carries
    // only the ninety-six, but the wrap puts the lone one at 310 — sixty frames from the
    // others, inside one quantum window — so every repeat holds ninety-seven.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let gate = plan
        .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
        .expect("the envelope declares a gate parameter");
    let write = |position: u64| {
        PlanEvent::new(
            PlanPosition::new(position),
            CompiledPayload::SetParameter {
                slot: gate,
                value: perty_engine::quantities::ParameterValue::ZERO,
            },
        )
    };
    let interval = LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(300)).expect("positive");
    let late_entry = |position: u64| ActivationRequest {
        at: SampleTime::new(4 * Q),
        position: PlanPosition::new(position),
        loop_interval: Some(interval),
    };

    let mut events = vec![write(10)];
    events.extend((0..96).map(|_| write(250)));
    let stream = admitted(&plan, &events);
    let refusal = control
        .plan_activation(&stream, late_entry(200))
        .expect_err("every wrap replays the write this first pass skips");
    assert!(
        matches!(
            refusal,
            perty_engine::stream::ActivationBuildError::Loop { .. }
        ),
        "{refusal}"
    );

    // The very same stream, entered at the loop's own start, is refused for the same reason —
    // so the check is about what repeats rather than about entering late.
    assert!(
        control.plan_activation(&stream, late_entry(0)).is_err(),
        "the repeating pass is the subject either way"
    );

    // One fewer at 250 and the wrap fits, which makes the refusal a bound rather than a ban.
    let mut fits = vec![write(10)];
    fits.extend((0..95).map(|_| write(250)));
    let within = admitted(&plan, &fits);
    let candidate = control
        .plan_activation(&within, late_entry(200))
        .expect("ninety-six across the wrap is exactly the share");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_loops_repeating_pass_is_admitted_against_the_producers_simultaneous_notes() {
    // `SOUND-INV-017`'s producer range, applied to the one timeline that had no enforcement
    // point. ADR-0046 clause 4's window scan bounds a pass's **events per quantum** against
    // the compiled share and says nothing about how many notes it holds open at once, so a
    // loop that is sparse everywhere can still need more identity than its producer has. The
    // history walk and `stamp_into` already apply the range rule to their own timelines; the
    // pass a wrap replays is a third. Recorded without this check, such a loop over-emits at
    // its first real wrap. A design consultation for the wrap slice found the gap.
    //
    // **The subject is the pass a wrap replays, and this construction is chosen so that
    // nothing else can see it.** One note opens at `Q`, before the destination, so it is
    // history: the anchored walk counts one open note there, which is exactly what the
    // producer admits. A second opens at `5Q`, after the destination, so the suffix carries
    // one note-on and stamping mints one. Neither check sees two. The pass a wrap replays
    // starts at the loop's own start and plays both, so it holds two at `5Q` against a
    // producer admitted for one.
    let plan = single_note_plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let interval =
        LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(8 * Q)).expect("positive");
    let entering_late = ActivationRequest {
        at: SampleTime::new(16 * Q),
        position: PlanPosition::new(4 * Q),
        loop_interval: Some(interval),
    };

    let over = admitted(
        &plan,
        &[
            note(&plan, Q, true),
            note(&plan, 5 * Q, true),
            note(&plan, 6 * Q, false),
            note(&plan, 7 * Q, false),
        ],
    );
    let refusal = control
        .plan_activation(&over, entering_late)
        .expect_err("every wrap replays both note-ons, and the producer admits one");
    match refusal {
        ActivationBuildError::Loop {
            start,
            end,
            source:
                AdmissionError::LoopPolyphonyOverProducer {
                    requested,
                    admitted: admits,
                    ..
                },
        } => {
            assert_eq!(start, interval.start());
            assert_eq!(end, interval.end());
            assert_eq!(requested.get(), 2, "both note-ons are open at 5Q");
            assert_eq!(admits.get(), 1, "and the compiled producer admits one");
        }
        other => panic!("the loop's polyphony is what refuses this: {other}"),
    }

    // The same stream without a loop is **built**, which is what makes this the loop's
    // refusal rather than the stream's: with no interval there is no pass to repeat, the
    // history holds one note and the suffix mints one.
    let candidate = control
        .plan_activation(&over, request(16 * Q, 4 * Q))
        .expect("neither the history nor the suffix holds more than one");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");

    // And moving the first note-on inside the second's pairing — so the pass never holds two
    // at once — is admitted with the loop in force. The refusal is a bound, not a ban.
    let within = admitted(
        &plan,
        &[
            note(&plan, Q, true),
            note(&plan, 2 * Q, false),
            note(&plan, 5 * Q, true),
            note(&plan, 6 * Q, false),
        ],
    );
    let candidate = control
        .plan_activation(&within, entering_late)
        .expect("one at a time repeats within the producer's range");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_repeating_pass_starts_with_nothing_sounding() {
    // ADR-0050 clause 5's boundary mass release is what makes this true: a wrap ends the
    // notes the previous pass opened, so the pass a wrap replays begins with nothing
    // sounding. Seeding the count from the depth at `loop_start` instead would charge every
    // note twice — once where it opens and once in every later pass — and refuse loops that
    // hold nothing of their own.
    //
    // Eight notes are open where the loop starts, which is exactly what this producer admits,
    // and the loop's own pass opens one more. Under the rule the pass holds one; under the
    // inherited depth it would hold nine and be refused.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let mut events: Vec<PlanEvent> = (0..8).map(|n| note(&plan, 2 * Q * n, true)).collect();
    events.push(note(&plan, 20 * Q, true));
    events.push(note(&plan, 22 * Q, false));
    let stream = admitted(&plan, &events);

    let interval =
        LoopInterval::new(PlanPosition::new(16 * Q), PlanPosition::new(40 * Q)).expect("positive");
    let candidate = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(64 * Q),
                position: PlanPosition::new(16 * Q),
                loop_interval: Some(interval),
            },
        )
        .expect("the pass holds the one note it opens, not the eight it inherits");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_crossing_release_lowers_no_note_in_the_repeating_pass() {
    // ADR-0051 clause 5. A release whose on edge lies before the interval carries a bare
    // gate-down and **no note contract**, so it ends nothing the pass is holding. Letting it
    // decrement would hand the pass a note's worth of headroom it never had.
    //
    // Two note slots, because one cannot show it: a release takes the most recent unclosed on
    // edge for its own slot, so on a single-slot plan the crossing branch is reachable only
    // when that slot holds nothing — and then the count it would lower is already zero.
    //
    // **Two admitted notes, for a sharper reason.** With one, the construction is
    // unbuildable: the crossing note is open where the loop starts, so any pass note opening
    // before the destination is open beside it in the history, and the history's own bound
    // refuses the stream before the loop is ever judged.
    //
    // The first stage's note opens at `Q`, before the loop, and is released at `10Q` inside
    // it. The second stage opens at `6Q`, `14Q` and `16Q`. The history never holds more than
    // two, and the suffix — everything from `12Q` — mints two. The pass holds three at `16Q`
    // only because the crossing release lowered nothing; if it had, the pass would hold two
    // and this stream would be admitted.
    let plan = common::admit(
        &two_gated_stages(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let interval =
        LoopInterval::new(PlanPosition::new(4 * Q), PlanPosition::new(24 * Q)).expect("positive");
    let entering_late = ActivationRequest {
        at: SampleTime::new(64 * Q),
        position: PlanPosition::new(12 * Q),
        loop_interval: Some(interval),
    };
    let stream = admitted(
        &plan,
        &[
            note_on_node(&plan, ENVELOPE, Q, true),
            note_on_node(&plan, SECOND_ENVELOPE, 6 * Q, true),
            note_on_node(&plan, ENVELOPE, 10 * Q, false),
            note_on_node(&plan, SECOND_ENVELOPE, 14 * Q, true),
            note_on_node(&plan, SECOND_ENVELOPE, 16 * Q, true),
            note_on_node(&plan, SECOND_ENVELOPE, 18 * Q, false),
            note_on_node(&plan, SECOND_ENVELOPE, 20 * Q, false),
            note_on_node(&plan, SECOND_ENVELOPE, 22 * Q, false),
        ],
    );

    let refusal = control
        .plan_activation(&stream, entering_late)
        .expect_err("the crossing release ends nothing the pass holds");
    match refusal {
        ActivationBuildError::Loop {
            source: AdmissionError::LoopPolyphonyOverProducer { requested, .. },
            ..
        } => assert_eq!(
            requested.get(),
            3,
            "the first stage's note is still counted where the second opens its third"
        ),
        other => panic!("the crossing release must not buy the pass headroom: {other}"),
    }
}

#[test]
fn a_loop_does_not_reclassify_a_note_that_has_no_producer_at_all() {
    // A plan declaring **no** compiled note producer admits nothing because there is nothing
    // to admit, which is a different fact from a producer whose range is empty. Comparing the
    // repeating pass against a zero admitted count would report the first as the second, and
    // — because the comparison runs before stamping — it would classify one invalid note two
    // ways depending on whether a loop interval was supplied. An independent review found it.
    //
    // The note edges sit **after** the destination, so the history's own refusal cannot be
    // what answers: this is the suffix, and `stamp_into` is what must still refuse it.
    let plan = playable_without_a_producer();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream is admissible");
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable even with no producer declared");
    let edges = AdmittedCompiledStream::admit(
        &plan,
        &[
            PlanEvent::new(PlanPosition::new(2 * Q), common::note_on(slot)),
            PlanEvent::new(
                PlanPosition::new(3 * Q),
                CompiledPayload::NoteOff {
                    slot,
                    key: common::any_key(),
                },
            ),
        ],
    )
    .expect("admission does not check producers");

    let refusal = control
        .plan_activation(
            &edges,
            ActivationRequest {
                at: SampleTime::new(8 * Q),
                position: PlanPosition::ZERO,
                loop_interval: Some(
                    LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(8 * Q))
                        .expect("positive"),
                ),
            },
        )
        .expect_err("a note with no producer is refused whether or not a loop is in force");
    assert!(
        matches!(
            refusal,
            ActivationBuildError::Stamp(
                perty_engine::schedule::SchedulePrepareError::NoCompiledNoteProducer { .. }
            )
        ),
        "the missing producer keeps its own diagnostic: {refusal}"
    );
}

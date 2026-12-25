//! Stores and the producers they claim.
use super::*;

#[test]
fn a_release_discharges_the_hold_when_it_takes_the_slot_that_hold_reserved() {
    // ADR-0046 clause 6's hold is the room the queue keeps free for a release that is not
    // knowable yet. So it is spent the moment the release **occupies** a slot, not when
    // that slot is later published: keeping it until publication would reserve a slot for an
    // event already sitting in one, shrinking the usable queue by one per note in flight.
    //
    // Getting this wrong in the other direction is worse and was the first version's actual
    // bug: decrementing at both points took the count to zero while a note was still open.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let mut publication = arbiter();
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the note-on is admitted");
    assert_eq!(
        store.holds_outstanding(),
        EventCount::measured(1),
        "the note-on took a hold"
    );
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect("the release is admitted");
    assert_eq!(
        store.holds_outstanding(),
        EventCount::NONE,
        "the release took the slot its own hold reserved, so the reservation is spent"
    );

    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output = AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono)
        .expect("the output block is shaped correctly");
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the pass publishes the store");
    assert_eq!(
        store.holds_outstanding(),
        EventCount::NONE,
        "publication does not discharge it a second time"
    );
    assert!(store.is_empty(), "both edges were drained");
}

#[test]
fn a_simulated_producer_stamps_its_own_provenance_and_the_horizon_binds_it() {
    // ADR-0053: `Simulated` says both true things at once — engine-external, so the
    // horizon binds, and exact, so nothing declares an uncertainty.
    assert!(
        TimeSource::Simulated.is_ingress(),
        "a simulated producer is external, so ADR-0032 clause 21's horizon reaches it"
    );
    // The falsifier for that: `Compiled` is exempt, so a fixture stamping one would assert
    // a boundary it never crosses and would stay green with the horizon check removed.
    assert!(!TimeSource::Compiled.is_ingress());
}

#[test]
fn a_stream_is_served_by_one_ingress_store() {
    // Two stores for one producer each hold that producer's whole hold entitlement, so the
    // pair admits twice what ADR-0046 clause 6 partitioned. Worse, a release offered to the
    // store that did not mint the note finds a live occurrence in the shared minter, spends
    // a reservation it never made, and leaves the minting store holding a hold nothing can
    // ever discharge. An independent review found it.
    let plan = plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut first = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let mut second = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("a second store is constructible; using it is what is refused");
    assert_ne!(first.id(), second.id(), "store identities are not reissued");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    let identity = control
        .offer_note_on(
            &mut first,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the first store is latched by first use");
    let refused = control
        .offer_note_off(&mut second, SampleTime::new(OFF), identity)
        .expect_err("the second store may not discharge the first store's hold");
    assert!(matches!(refused, IngressRefused::ForeignStore { .. }));
    assert_eq!(
        first.holds_outstanding(),
        EventCount::measured(1),
        "the hold stays with the store that minted the note"
    );
    assert_eq!(second.holds_outstanding(), EventCount::NONE);
    // The latched store still works.
    control
        .offer_note_off(&mut first, SampleTime::new(OFF), identity)
        .expect("the latched store discharges its own hold");
}

#[test]
fn the_compiled_producer_cannot_own_a_live_store() {
    // ADR-0046 clause 6: a compiled producer declares no hold, because its releases use the
    // plan entitlement clause 4 established. Preparing a live store against it would hand
    // every live note-on an entitlement of zero and drop all of them, reporting a shortage
    // for what is really a plan that never declared a live producer.
    let plan = plan();
    let (_control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let compiled = plan_with(compiled_only());
    let (_c, compiled_renderer) =
        StreamControl::open(compiled.clone(), ORIGIN).expect("preparation");
    assert!(
        PerformanceIngress::prepare(&host, &compiled, ONLY_PRODUCER, &compiled_renderer).is_err()
    );
    assert!(PerformanceIngress::prepare(&host, &plan, ProducerId::new(7), &renderer).is_err());
}

#[test]
fn an_activation_is_refused_once_a_stream_has_adopted_a_live_store() {
    // ADR-0050 clause 8 scopes transport activation to a stream whose note producers are
    // compiled, and two things go wrong without the scope. Clause 5's boundary mass release
    // ends a live note by freeing its index, without passing through the store — so its
    // release hold is never discharged and the queue keeps a reservation for an event that
    // can no longer exist. And ADR-0051 clause 6 leaves a gate reached by two producers with
    // no ownership law, so the catch-up's row can cut a live note the activation does not
    // own.
    //
    // **It refuses on the store, not on the notes currently open**, and that distinction is
    // the whole fixture. An earlier version gated on a count of open notes, which an offered
    // release takes back to zero **while both edges are still queued and neither has
    // rendered** — so an activation built there sits over a live note that is about to
    // sound. An independent review found that sequence, and it is the second half below.
    let plan = plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    // Before any offer the stream has adopted nothing, so an activation builds.
    let request = ActivationRequest {
        at: SampleTime::new(8 * Q),
        position: PlanPosition::ZERO,
        loop_interval: None,
    };
    let candidate = control
        .plan_activation(&empty, request)
        .expect("a stream with no live store activates");
    control
        .withdraw(candidate)
        .expect("the candidate withdraws");

    // One offer adopts the store, and from there the stream is out of clause 8's scope.
    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the note-on is admitted");
    let request = ActivationRequest {
        at: SampleTime::new(8 * Q),
        position: PlanPosition::ZERO,
        loop_interval: None,
    };
    let refused = control
        .plan_activation(&empty, request)
        .expect_err("a stream serving a live store is outside the activation contract");
    assert!(matches!(
        refused,
        ActivationBuildError::LiveIngressAdopted { .. }
    ));

    // **And releasing the note does not reopen it**, which a count of open notes would: both
    // edges are queued and neither has rendered, so the note is still about to sound.
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect("the release is admitted");
    assert_eq!(
        control.live_notes_open(),
        HeldNoteCount::NONE,
        "the count a weaker guard would have consulted is already zero here"
    );
    assert_eq!(store.len(), 2, "while both edges are still queued");
    let request = ActivationRequest {
        at: SampleTime::new(8 * Q),
        position: PlanPosition::ZERO,
        loop_interval: None,
    };
    let refused = control
        .plan_activation(&empty, request)
        .expect_err("an offered release does not put the stream back in scope");
    assert!(matches!(
        refused,
        ActivationBuildError::LiveIngressAdopted { .. }
    ));

    // The store is untouched by the refusals: both edges still render.
    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output =
        AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono).expect("shaped block");
    let mut publication = arbiter();
    let mut renderer = renderer;
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the pass publishes the store");
    assert!(store.is_empty(), "both edges survived the refusals");
}

#[test]
fn a_store_prepared_against_another_plan_is_refused() {
    // The store takes its hold entitlement and identity range from the plan it is given, and
    // mints through the **stream's** table. Two different plans make those halves disagree:
    // an eight-hold entitlement from one plan minting into a two-index range from another
    // spends an entitlement that plan never admitted, and makes an identity shortage
    // reachable although each plan separately satisfies `holds <= notes`. That is what would
    // have falsified this file's claim that identity exhaustion is unreachable, and an
    // independent review found it.
    let generous = plan_with(live_only(8, 8));
    let narrow = plan_with(live_only(2, 2));
    let (_control, renderer) = StreamControl::open(narrow, ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let refused = PerformanceIngress::prepare(&host, &generous, ONLY_PRODUCER, &renderer)
        .expect_err("a store may not serve a plan the renderer does not render");
    assert!(matches!(
        refused,
        perty_engine::ingress::IngressPrepareError::ForeignPlan { .. }
    ));
}

#[test]
fn a_store_this_stream_never_adopted_is_refused_by_the_drain() {
    // **One mark, read by both halves.** The control marks a store when it adopts it, and
    // the drain reads that mark rather than keeping a latch of its own. Two independent
    // latches could disagree: offering into store A while rendering store B latched one on
    // each, and the stream wedged — offers reached only A, drains accepted only B, and
    // neither could ever be undone. An independent review found it.
    //
    // Refusing an unadopted store strands nothing, because every offer goes through the
    // control that sets the mark, so an unadopted store is empty. What it prevents is that
    // empty store's zero counters overwriting the adopted one's totals, since the drain
    // mirrors rather than accumulates.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut adopted = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let mut stranger = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("a second store is constructible; using it is what is refused");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");
    let mut publication = arbiter();

    let identity = control
        .offer_note_on(
            &mut adopted,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the first offer adopts the store");
    assert!(adopted.adopted_by().is_some());
    assert!(stranger.adopted_by().is_none());

    // The drain refuses the store nothing adopted.
    let mut block = vec![0.0_f32; 256];
    let output = AudioBlockMut::new(&mut block, 256, ChannelLayout::Mono).expect("shaped block");
    let refused = scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut stranger), output)
        .expect_err("an unadopted store is refused");
    assert!(matches!(
        refused,
        perty_engine::schedule::ScheduledRenderError::UnadoptedIngressStore { .. }
    ));
    // A caller error, not a contract violation, and **not a wedge**: the adopted store still
    // renders afterwards. That is the property two independent latches did not have.
    assert!(!renderer.diagnostics().needs_reprepare());
    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output =
        AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono).expect("shaped block");
    control
        .offer_note_off(&mut adopted, SampleTime::new(OFF), identity)
        .expect("the release is admitted");
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut adopted), output)
        .expect("the adopted store still renders");
    assert!(adopted.is_empty(), "both edges were drained");
}

#[test]
fn a_store_cannot_be_carried_to_a_second_stream() {
    // `prepare` binds a store to the plan its renderer renders; this binds it to the stream
    // that first used it. Without the second binding a store prepared against an eight-hold
    // plan could be offered through a control whose table holds two indices, which spends an
    // entitlement that stream never admitted — and makes the identity shortage reachable
    // although each plan separately satisfies `holds <= notes`. An independent review found
    // that `prepare`'s check alone did not close it.
    let plan = plan();
    let (mut first, first_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let (mut second, _second_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &first_renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    let _identity = first
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the first stream adopts the store");
    let refused = second
        .offer_note_on(
            &mut store,
            SampleTime::new(OFF),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("a second stream may not use another stream's store");
    assert!(matches!(refused, IngressRefused::ForeignStream { .. }));
}

#[test]
fn a_refused_store_leaves_the_stream_able_to_use_its_own() {
    // A refusal must leave the stream exactly as it found it, which is the rule every
    // activation refusal already follows. Recording the store id before the fallible
    // adoption broke it: a refused foreign store left its id latched, and the control's own
    // store was rejected as foreign for the rest of the stream — a permanent wedge from a
    // caller error. An independent review found the ordering.
    let plan = plan();
    let (mut first, first_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let (mut second, second_renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("a second stream opens");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut owned = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &second_renderer)
        .expect("the second stream's own store");
    let mut foreign = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &first_renderer)
        .expect("a store belonging to the first stream");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    let _held = first
        .offer_note_on(
            &mut foreign,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the first stream adopts its own store");
    second
        .offer_note_on(
            &mut foreign,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("the second stream may not use the first's store");

    // And it can still use its own, which a poisoned latch would refuse.
    let _adopted = second
        .offer_note_on(
            &mut owned,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the refusal left this stream able to adopt its own store");
}

#[test]
fn a_live_store_cannot_join_a_plan_that_also_declares_a_compiled_producer() {
    // ADR-0023's boundary, enforced rather than asserted. ADR-0051 clause 6 leaves a gate
    // reached by more than one producer with no ownership law, and nothing in a declaration
    // says which nodes a producer plays — so a live store beside a compiled producer is the
    // construction the clause forbids, conservatively read.
    //
    // **The check is here because prose was not enough.** Plans declaring both producers
    // already existed in this crate's fixtures, harmless while a non-compiled declaration
    // could not emit; this slice makes one emit, and an independent review found the claim
    // that no such plan existed to be false. Those fixtures never build a store.
    let mixed = common::admit(
        &gated_constant(PlanDeclarations {
            note_producers: vec![
                NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::NONE,
                },
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::measured(2),
                },
            ],
            ..PlanDeclarations::default()
        }),
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
    );
    let (_control, renderer) = StreamControl::open(mixed.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let refused = PerformanceIngress::prepare(&host, &mixed, ProducerId::new(1), &renderer)
        .expect_err("a live store may not join a plan that also declares a compiled producer");
    assert!(matches!(
        refused,
        perty_engine::ingress::IngressPrepareError::MixedProducerPlan { .. }
    ));
}

#[test]
fn a_store_cannot_be_adopted_between_a_candidates_build_and_its_offer() {
    // **The mirror image of the refusal above, and it needs its own fixture.**
    // `plan_activation` refuses once a store is adopted, which keeps a live producer out of
    // ADR-0050 clause 8's scope — but that check runs when the candidate is *built*. Adopting
    // a store afterwards walks straight past it: build the candidate while the stream has no
    // store, adopt one, then offer the candidate, and the activation proceeds over a live
    // producer with its catch-up free to cut a gate the live note holds.
    //
    // A **parameter** offer is what found it, because it mints nothing and so had no reason
    // of its own to refuse while a candidate was outstanding. The check now lives at the one
    // point every offer passes through. An independent review found the ordering.
    let plan = plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let _ = &mut scheduler;
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let param = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_GATE)
        .expect("the envelope's gate is a prepared parameter");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    // No store adopted yet, so the candidate builds.
    let request = ActivationRequest {
        at: SampleTime::new(8 * Q),
        position: PlanPosition::ZERO,
        loop_interval: None,
    };
    let candidate = control
        .plan_activation(&empty, request)
        .expect("a stream with no live store activates");

    // With that candidate outstanding, no offer may adopt a store — a parameter write least
    // of all, since it is the one that mints nothing.
    let refused = control
        .offer_parameter(
            &mut store,
            SampleTime::new(ON),
            param,
            perty_engine::quantities::ParameterValue::ONE,
        )
        .expect_err("a parameter offer may not adopt a store under an outstanding candidate");
    assert!(matches!(refused, IngressRefused::CandidateOutstanding));
    let refused = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("nor may a note offer");
    assert!(matches!(refused, IngressRefused::CandidateOutstanding));
    assert!(
        store.adopted_by().is_none(),
        "a refused offer adopts nothing"
    );

    // Withdrawing the candidate puts the stream back where it was, and the store may then be
    // adopted — after which an activation is refused, which the fixture above covers.
    control
        .withdraw(candidate)
        .expect("the candidate withdraws");
    let _open = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("with no candidate outstanding the store is adopted");
}

#[test]
fn a_live_store_cannot_claim_a_producer_an_authored_source_already_holds() {
    // ADR-0046 clause 6 partitions hold entitlements so that "no producer borrows another's
    // unused holds", and an entitlement belongs to the **producer** rather than to whoever
    // claims it. Plan admission checks that a producer's authored sources fit its
    // entitlement — but admission cannot see the stores prepared afterwards.
    //
    // **What this fixture stops.** The plan reserves four holds on producer 0, an authored
    // source is admitted against all four, and then the live store asks for the same
    // producer. Both claims are individually legal: the producer resolves, it is not
    // compiled, and the authored source fits. Only comparing the two catches it, and an
    // independent review found that the authored link proved the index resolved and was
    // non-compiled — which is not the same as proving it was unclaimed.
    let claimed = common::admit(
        &gated_constant(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(8),
                simultaneous_holds: EventCount::measured(4),
            }],
            authored_sources: vec![perty_engine::ir::AuthoredSourceDeclaration {
                producer: ProducerId::new(0),
                destination_occupancy: EventCount::measured(1),
                retained_future: EventCount::NONE,
                simultaneous_holds: EventCount::measured(4),
            }],
            ..PlanDeclarations::default()
        }),
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
    );
    let (_control, renderer) = StreamControl::open(claimed.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let refused = PerformanceIngress::prepare(&host, &claimed, ProducerId::new(0), &renderer)
        .expect_err("an authored source already holds this producer's entitlement");
    assert!(matches!(
        refused,
        perty_engine::ingress::IngressPrepareError::AuthoredProducer { .. }
    ));
}

#[test]
fn a_live_store_may_claim_a_producer_no_authored_source_holds() {
    // The mirror, and what keeps the refusal above from being a blanket ban on plans that
    // declare an authored source at all: entitlements are disjoint per producer, so a store
    // on the *other* producer is admissible while the first is claimed.
    let claimed = common::admit(
        &gated_constant(PlanDeclarations {
            note_producers: vec![
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(8),
                    simultaneous_holds: EventCount::measured(4),
                },
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(8),
                    simultaneous_holds: EventCount::measured(4),
                },
            ],
            authored_sources: vec![perty_engine::ir::AuthoredSourceDeclaration {
                producer: ProducerId::new(0),
                destination_occupancy: EventCount::measured(1),
                retained_future: EventCount::NONE,
                simultaneous_holds: EventCount::measured(4),
            }],
            ..PlanDeclarations::default()
        }),
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
    );
    let (_control, renderer) = StreamControl::open(claimed.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    assert!(
        PerformanceIngress::prepare(&host, &claimed, ProducerId::new(1), &renderer).is_ok(),
        "a producer no authored source claims is still available to the live store"
    );
}

#[test]
fn a_note_slot_from_another_plan_is_refused_before_it_can_mint() {
    // **The renderer does not re-check the slot's plan.** `NoteSlot` carries the `PlanId` it
    // was resolved against, but `note_target` applies the slot's *index* to whichever plan is
    // rendering — so a slot resolved against plan B and offered to a stream on plan A plays
    // plan A's target at B's numeric index. A different note, silently, with no error
    // anywhere downstream. An independent review found this at the merge gate: nothing on the
    // offer path compared the two ids.
    //
    // Two separately compiled plans give two distinct `PlanId`s, which is what makes the
    // comparison meaningful rather than trivially true.
    let plan_a = plan();
    let plan_b = plan();
    assert_ne!(
        plan_a.id(),
        plan_b.id(),
        "two compilations must not share an identity, or this fixture proves nothing"
    );

    let (mut control, renderer) =
        StreamControl::open(plan_a.clone(), ORIGIN).expect("preparation succeeds");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan_a, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let foreign = plan_b.resolve_note(ENVELOPE).expect("the envelope plays");

    let refused = control
        .offer_note_on(
            &mut store,
            SampleTime::ZERO,
            foreign,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("a slot naming another plan may not mint");
    assert!(matches!(
        refused,
        perty_engine::ingress::IngressRefused::ForeignSlot { .. }
    ));

    // Refused *before* the mint and *before* the hold, so nothing was spent: the store's own
    // slot still admits a legitimate offer afterwards.
    let local = plan_a.resolve_note(ENVELOPE).expect("the envelope plays");
    assert!(
        control
            .offer_note_on(
                &mut store,
                SampleTime::ZERO,
                local,
                common::any_key(),
                perty_engine::quantities::Velocity::FULL
            )
            .is_ok(),
        "a refused foreign slot must leave the entitlement and the queue untouched"
    );
}

//! Producers and the release scope.
use super::*;

#[test]
fn the_boundary_release_reaches_only_the_producers_the_activation_names() {
    // ADR-0046 clause 6's scope, which ADR-0050 clause 5 inherits: a seek moves plan time, it
    // does not lift a performer's finger. The plan here declares one producer, so the scope
    // is that one; the property under test is that the scope is *carried* rather than
    // assumed, which is what a later live producer will depend on.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    assert_eq!(
        activation.producers(),
        plan.note_producer_ranges().len(),
        "the scope is the plan's declared note-on producers"
    );
    let _ = ProducerId::new(0);
    control
        .withdraw(activation)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_plan_of_many_empty_note_producers_still_activates() {
    // Admission charges the identity **span**, so a plan may declare thousands of note
    // producers that admit no indices between them. The boundary release skips those, which
    // is what bounds its work by the span rather than by the declaration count — an
    // independent review found the loop scaling with the count.
    //
    // **This test does not check that bound**, and saying so is the point: it was written as
    // one and the mutation proved it vacuous, because four thousand clears of an empty scope
    // complete as fast as none. The crate has no operation counter on this path, and a timing
    // assertion would be a flake rather than a falsifier. What is checked here is the
    // correctness half — such a plan is admitted and adopts — and the cost bound is carried
    // by the code's own structure with no executable check behind it.
    let plan = many_empty_producers();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter =
        PublicationArbiter::prepare(&common::profile(TOTAL as u64, ChannelLayout::Mono))
            .expect("the publication store is preparable");
    let quiet = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream is admissible");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    assert!(
        plan.note_producer_ranges().len() >= 4_096,
        "the fixture must declare enough producers for the distinction to matter"
    );
    assert_eq!(
        plan.note_producer_ranges()
            .iter()
            .map(|range| range.get())
            .sum::<u32>(),
        0,
        "and none of them may admit an index, which is what makes the span the real bound"
    );

    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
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
    assert!(
        scheduler.in_force() != ActivationSequence::INITIAL,
        "the activation was adopted"
    );
}

/// A plan declaring many note producers that admit no indices between them.
fn many_empty_producers() -> CompiledPlan {
    // Exactly one compiled producer, which is all a plan may declare; the rest are the
    // non-compiled kind, which a plan may declare freely and which still take an identity
    // range each.
    let producers = (0..4_096)
        .map(|index| perty_engine::ir::NoteProducerDeclaration {
            compiled: index == 0,
            simultaneous_notes: perty_engine::quantities::HeldNoteCount::NONE,
            simultaneous_holds: EventCount::NONE,
        })
        .collect();
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(perty_engine::ir::PlanDeclarations {
            note_producers: producers,
            ..perty_engine::ir::PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan");
    common::admit(&ir, common::profile(TOTAL as u64, ChannelLayout::Mono))
}

#[test]
fn the_release_scope_names_only_producers_that_admit_an_index() {
    // ADR-0050 calls the boundary release bounded. Admission charges the identity **span**,
    // so a plan may declare thousands of producers admitting nothing between them — and the
    // scope the audio thread walks has to be bounded by the span rather than by the
    // declaration count. A first repair skipped the *clear* inside the loop and left the
    // iteration per declaration; an independent review caught the comment claiming otherwise.
    // Filtering the list off-thread is what makes the claim true.
    let empty = many_empty_producers();
    let (mut control, _renderer) =
        StreamControl::open(empty.clone(), ORIGIN).expect("the stream opens");
    let quiet = AdmittedCompiledStream::admit(&empty, &[]).expect("an empty stream is admissible");
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");
    assert!(
        empty.note_producer_ranges().len() >= 4_096,
        "the fixture must declare enough producers for the distinction to matter"
    );

    let candidate = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    assert_eq!(
        candidate.producers(),
        0,
        "not one of four thousand declarations admits an index, so the scope is empty"
    );
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");

    // And a plan whose producer does admit indices still names it, so the filter is a bound
    // rather than a silence.
    let sounding = plan();
    let (mut control, _renderer) =
        StreamControl::open(sounding.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&sounding, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");
    let candidate = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    assert_eq!(candidate.producers(), 1);
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn an_empty_producer_before_a_sounding_one_does_not_hide_its_release() {
    // The release scope is compacted off-thread, so a loop counter over it is a **position**
    // and not a `ProducerId`. A defensive range lookup indexed by that counter read the wrong
    // producer's range whenever an empty declaration came first — and skipped the release for
    // the one that was actually sounding, leaving its note held for the rest of the stream.
    // An independent review found it, and it is the repository's own rule: a compacted
    // position may not stand in for a stable identity.
    //
    // **What this test does and does not falsify.** It pins the compaction — the scope names
    // one producer where the plan declares two — and the audible cut. It does **not**
    // falsify the skipped release itself: what the skip leaves behind is a live-note registry
    // entry, and the crate exposes no reader for one. That is stated rather than papered over
    // with an assertion that would pass for the wrong reason.
    let plan = empty_producer_then_sounding();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();

    let slot = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope is playable");
    let held = AdmittedCompiledStream::admit(
        &plan,
        &[PlanEvent::new(PlanPosition::ZERO, common::note_on(slot))],
    )
    .expect("the stream fits its share");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &held).expect("the held note prepares");

    let quiet = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream is admissible");
    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    assert_eq!(
        activation.producers(),
        1,
        "the empty declaration is compacted out, which is what made the counter lie"
    );
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::with_capacity(TOTAL);
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );

    let on = Q as usize;
    let off = (4 * Q + Q) as usize;
    for (frame, sample) in out.iter().copied().enumerate() {
        let expected = if (on..off).contains(&frame) { 1.0 } else { 0.0 };
        assert_eq!(
            sample, expected,
            "frame {frame} is on the wrong side of the boundary release"
        );
    }
}

/// A plan whose first note-producer declaration admits nothing and whose second sounds.
fn empty_producer_then_sounding() -> CompiledPlan {
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(perty_engine::ir::PlanDeclarations {
            note_producers: vec![
                // Declared first and admits nothing: the entry the counter used to read.
                perty_engine::ir::NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: perty_engine::quantities::HeldNoteCount::NONE,
                    simultaneous_holds: EventCount::NONE,
                },
                perty_engine::ir::NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(8),
                    simultaneous_holds: EventCount::NONE,
                },
            ],
            held_notes: perty_engine::quantities::HeldNoteCount::measured(8),
            ..perty_engine::ir::PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan");
    common::admit(&ir, common::profile(TOTAL as u64, ChannelLayout::Mono))
}

/// A plan declaring one compiled note producer and one that is not, both admitting indices.
fn compiled_and_live_producers() -> CompiledPlan {
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(perty_engine::ir::PlanDeclarations {
            note_producers: vec![
                perty_engine::ir::NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(4),
                    simultaneous_holds: EventCount::NONE,
                },
                perty_engine::ir::NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(4),
                    simultaneous_holds: EventCount::measured(4),
                },
            ],
            held_notes: perty_engine::quantities::HeldNoteCount::measured(8),
            ..perty_engine::ir::PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan");
    common::admit(&ir, common::profile(TOTAL as u64, ChannelLayout::Mono))
}

#[test]
fn the_release_scope_is_the_compiled_producer_alone() {
    // ADR-0050 clause 5 ends the notes of "a producer whose schedule the activation
    // replaces", and an activation replaces an `AdmittedCompiledStream` — nothing else. A
    // scope naming every declared producer would, once a non-compiled one can sound a note,
    // cut a performer's note on a seek: a seek moves plan time, it does not lift a finger. An
    // independent review found the over-wide scope, and clause 8 already puts a non-compiled
    // producer out of this record's reach.
    let plan = compiled_and_live_producers();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream is admissible");
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    assert_eq!(
        plan.note_producer_ranges().len(),
        2,
        "the plan declares two producers, both admitting indices"
    );
    assert!(
        plan.note_producer_ranges()
            .iter()
            .all(|range| range.get() > 0),
        "so the filter cannot be what narrows the scope"
    );

    let candidate = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    assert_eq!(
        candidate.producers(),
        1,
        "only the producer whose schedule this activation replaces"
    );
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_history_note_edge_needs_a_producer_to_have_come_from() {
    // The suffix's edges are checked by stamping, but a history edge never reaches it — so a
    // plan with a playable node and no compiled note producer could build an activation whose
    // suffix was derived from edges nothing was entitled to emit, while preparing the very
    // same stream refused it. An independent review found the asymmetry.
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
            PlanEvent::new(PlanPosition::ZERO, common::note_on(slot)),
            PlanEvent::new(
                PlanPosition::new(Q),
                CompiledPayload::NoteOff {
                    slot,
                    key: common::any_key(),
                },
            ),
        ],
    )
    .expect("admission does not check producers");

    // Wholly before the destination, so nothing of this reaches stamping.
    let refusal = control
        .plan_activation(&edges, request(8 * Q, 8 * Q))
        .expect_err("a history edge is refused by the same rule stamping applies");
    assert!(
        matches!(
            refusal,
            perty_engine::stream::ActivationBuildError::Stamp(
                perty_engine::schedule::SchedulePrepareError::NoCompiledNoteProducer { .. }
            )
        ),
        "{refusal}"
    );
}

/// A plan whose envelope is playable but which declares no note producer at all.
pub(super) fn playable_without_a_producer() -> CompiledPlan {
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a readable plan");
    common::admit(&ir, common::profile(TOTAL as u64, ChannelLayout::Mono))
}

#[test]
fn a_history_holding_more_notes_than_the_producer_admits_is_refused() {
    // The history never reaches stamping, so without a bound of its own a timeline the
    // producer was never entitled to emit would still decide which crossing releases the
    // suffix omits — and `plan_activation` would accept a stream that preparing refuses. An
    // independent review found the asymmetry.
    //
    // The falsifier needs a partition small enough to exceed: one simultaneous note, and two
    // note-ons open at once before the destination.
    let plan = single_note_plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // Two notes open at once, both wholly before the destination.
    let over = admitted(
        &plan,
        &[
            note(&plan, 0, true),
            note(&plan, Q, true),
            note(&plan, 2 * Q, false),
            note(&plan, 3 * Q, false),
        ],
    );
    let refusal = control
        .plan_activation(&over, request(8 * Q, 8 * Q))
        .expect_err("the history holds more notes than the producer admits");
    assert!(
        matches!(
            refusal,
            perty_engine::stream::ActivationBuildError::Stamp(
                perty_engine::schedule::SchedulePrepareError::Identity { .. }
            )
        ),
        "{refusal}"
    );

    // One at a time is fine, which is what makes the refusal a bound rather than a ban.
    let within = admitted(
        &plan,
        &[
            note(&plan, 0, true),
            note(&plan, Q, false),
            note(&plan, 2 * Q, true),
            note(&plan, 3 * Q, false),
        ],
    );
    let candidate = control
        .plan_activation(&within, request(8 * Q, 8 * Q))
        .expect("a history that never exceeds the range builds");
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

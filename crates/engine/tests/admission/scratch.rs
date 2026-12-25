//! Scratch budgets and contributors.
use super::*;

#[test]
fn every_row_names_a_contributor() {
    // The third of `HOST-INV-006`'s three columns. `IrObject::Plan` is a real answer
    // where no single object dominates — an aggregate count has no peak — and what the
    // invariant forbids is a row with nothing at all.
    let host = profile(256, ChannelLayout::Mono);
    let sine = source_plan(IrNodeKind::Sine {
        frequency: Hertz::new(440.0).expect("finite"),
        amplitude: Amplitude::new(0.5).expect("finite"),
    });
    let outcome = compile(&sine, &RenderConfig::new(host));
    check_contributors(outcome.report());

    // Including on the failing path.
    let mut groups = Groups::of(&host);
    groups.graph = GraphLimits::new(
        count(1),
        EdgeCount::limit(64).expect("positive"),
        FanOut::limit(64).expect("positive"),
        count(32),
        count(32),
    )
    .expect("the overridden capacities are above zero");
    let refused = compile(&sine, &RenderConfig::new(groups.build(&host)));
    assert!(refused.plan().is_err());
    check_contributors(refused.report());
}

fn check_contributors(report: &ResourceReport) {
    for row in report.rows() {
        // Every row has all three columns filled; `Display` is what a reader sees.
        assert!(!row.requested().to_string().is_empty());
        assert!(!row.available().to_string().is_empty());
        assert!(!row.contributor().to_string().is_empty());
    }
    assert_eq!(report.rows().len(), ResourceField::COUNT);
}

#[test]
fn the_scratch_budget_counts_what_preparation_actually_allocates() {
    // The defect this covers: the request counted the audio buffers and the two carries
    // and not the event scratch, so a raised event capacity was reported as fitting and
    // then allocated past the budget at preparation.
    let host = profile(256, ChannelLayout::Mono);
    let plan = source_plan(IrNodeKind::Silence);

    let scratch_request = |capacity: u32| {
        let mut groups = Groups::of(&host);
        let horizon = groups.events.forward_event_horizon();
        groups.events = EventLimits::new(
            events(capacity),
            groups.events.max_note_expansion_per_tick(),
            groups.events.max_scheduled_events_in_flight(),
            horizon,
            QueueCapacities::new(
                events(1),
                groups.events.queues().command_queue_capacity(),
                groups.events.queues().event_egress_capacity(),
            )
            .expect("the overridden capacities are above zero"),
            minimal_shares(),
        )
        .expect("the overridden capacities are above zero");
        compile(&plan, &RenderConfig::new(groups.build(&host)))
            .report()
            .row(ResourceField::BufferScratchBytes)
            .map(|row| row.requested().to_string())
            .expect("the row exists")
    };

    assert_ne!(
        scratch_request(6),
        scratch_request(4_096),
        "raising max_events_per_quantum must raise the scratch request, because it raises \
         what preparation allocates"
    );
}

#[test]
fn the_scratch_budget_counts_the_identity_halves_a_declared_polyphony_allocates() {
    // The same defect as the test above, one allocation later, and found by an independent
    // review of the slice that added it. Preparation allocates a minter slot **and** a
    // live-note entry per admitted index, both sized by the plan's declared producer
    // ranges — so a plan declaring a large polyphony against a profile near its scratch
    // ceiling would be reported as fitting and then allocate past it.
    let host = profile(256, ChannelLayout::Mono);

    let scratch_request = |simultaneous: u32| {
        let plan = GraphIr::builder()
            .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(PlanDeclarations {
                note_producers: vec![NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(simultaneous),
                    simultaneous_holds: EventCount::NONE,
                }],
                held_notes: HeldNoteCount::measured(simultaneous),
                ..PlanDeclarations::default()
            })
            .build()
            .expect("a source into an output is a readable plan");
        compile(&plan, &RenderConfig::new(host))
            .report()
            .row(ResourceField::BufferScratchBytes)
            .map(|row| row.requested().to_string())
            .expect("the row exists")
    };

    assert_ne!(
        scratch_request(1),
        scratch_request(4_096),
        "raising a producer's declared polyphony must raise the scratch request, because it \
         raises what preparation allocates for the identity halves"
    );
}

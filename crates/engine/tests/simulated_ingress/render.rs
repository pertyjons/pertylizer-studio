//! Render the same edges compiled and live.
use super::*;

/// Render the note through the compiled path.
pub(super) fn render_compiled(partition: &[usize]) -> Vec<f32> {
    let plan = plan_with(compiled_only());
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let events = [
        compiled_note(&plan, ON, true),
        compiled_note(&plan, OFF, false),
    ];
    let admitted =
        AdmittedCompiledStream::admit(&plan, &events).expect("the compiled stream fits its share");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &admitted).expect("the schedule is valid");
    let mut publication = arbiter();
    let mut rendered = Vec::with_capacity(TOTAL_FRAMES);

    for &frames in partition {
        let mut block = vec![0.0_f32; frames];
        let output = AudioBlockMut::new(&mut block, frames, ChannelLayout::Mono)
            .expect("the output block is shaped correctly");
        scheduler
            .render(&mut renderer, &mut publication, output)
            .expect("the scheduler releases only events for this call");
        rendered.extend_from_slice(&block);
    }
    assert!(scheduler.is_complete(), "both compiled edges were released");
    rendered
}

/// Render the same note through the simulated ingress producer.
///
/// The compiled stream is empty, so the scheduler contributes nothing and every edge in the
/// output came through the live boundary. That is what makes the comparison a comparison of
/// two producers rather than of one producer against itself.
pub(super) fn render_ingress(
    partition: &[usize],
) -> (Vec<f32>, PreparedRenderer, PublicationArbiter) {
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
    let note = plan
        .resolve_note(ENVELOPE)
        .expect("the envelope accepts note edges");
    // Through the control, because the off-thread half owns the minter: an identity from
    // any other table is one this renderer refuses as foreign.
    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the note-on takes a slot, a hold and an identity");
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect("the release spends the hold its note-on reserved");

    let mut rendered = Vec::with_capacity(TOTAL_FRAMES);
    for &frames in partition {
        let mut block = vec![0.0_f32; frames];
        let output = AudioBlockMut::new(&mut block, frames, ChannelLayout::Mono)
            .expect("the output block is shaped correctly");
        scheduler
            .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
            .expect("the pass publishes both producers");
        rendered.extend_from_slice(&block);
    }
    assert!(store.is_empty(), "every offered edge was drained");
    assert_eq!(
        store.counters().dropped(),
        0,
        "nothing was dropped at the live boundary"
    );
    (rendered, renderer, publication)
}

/// The compiled path's render of `edges` under `declarations`, `quanta` quanta long.
pub(super) fn render_compiled_edges(
    declarations: PlanDeclarations,
    edges: &[Edge],
    quanta: u64,
) -> Vec<f32> {
    render_compiled_edges_on(&plan_with(declarations), edges, quanta)
}

/// [`render_compiled_edges`] on a given plan.
pub(super) fn render_compiled_edges_on(
    plan: &CompiledPlan,
    edges: &[Edge],
    quanta: u64,
) -> Vec<f32> {
    let plan = plan.clone();
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    let mut keys: Vec<u8> = Vec::new();
    let mut events: Vec<PlanEvent> = Vec::new();
    for edge in edges {
        let payload = match edge.releases {
            None => {
                keys.push(edge.key);
                CompiledPayload::NoteOn {
                    slot,
                    key: perty_engine::quantities::MidiNote::new(edge.key).expect("key"),
                    velocity: perty_engine::quantities::Velocity::saturating(edge.velocity),
                }
            }
            Some(of) => match edge.cents {
                Some(cents) => CompiledPayload::Bend {
                    slot,
                    key: perty_engine::quantities::MidiNote::new(keys[of]).expect("key"),
                    cents: perty_engine::quantities::Cents::new(cents).expect("a bend"),
                },
                None => CompiledPayload::NoteOff {
                    slot,
                    key: perty_engine::quantities::MidiNote::new(keys[of]).expect("key"),
                },
            },
        };
        events.push(PlanEvent::new(PlanPosition::new(edge.at), payload));
    }
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let admitted = AdmittedCompiledStream::admit(&plan, &events).expect("the stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &admitted).expect("the schedule is valid");
    let mut publication = arbiter();
    let mut rendered = Vec::new();
    let mut done = 0_u64;
    while done < quanta * Q {
        let frames = 256.min((quanta * Q - done) as usize);
        let mut block = vec![0.0_f32; frames];
        let output = AudioBlockMut::new(&mut block, frames, ChannelLayout::Mono).expect("shaped");
        scheduler
            .render(&mut renderer, &mut publication, output)
            .expect("renders");
        rendered.extend_from_slice(&block);
        done += frames as u64;
    }
    rendered
}

/// The live path's render of the same edges, each offered once the render clock has reached
/// its quantum — as a live producer's offers arrive — plus the store's counters and the
/// renderer's report.
///
/// Offered live rather than all in advance because the boundary's steal is asynchronous in
/// one respect the compiled path is not: a voice a steal took becomes takeable again once the
/// drain has published its deferred start, and the drain runs with the render. Offering
/// everything before any render would find every taken voice still waiting.
pub(super) fn render_live_edges(
    declarations: PlanDeclarations,
    edges: &[Edge],
    quanta: u64,
) -> (Vec<f32>, IngressCounters, PreparedRenderer) {
    render_live_edges_on(&plan_with(declarations), edges, quanta)
}

/// [`render_live_edges`] on a given plan.
pub(super) fn render_live_edges_on(
    plan: &CompiledPlan,
    edges: &[Edge],
    quanta: u64,
) -> (Vec<f32>, IngressCounters, PreparedRenderer) {
    let plan = plan.clone();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let mut publication = arbiter();
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    let mut identities = Vec::new();
    let mut rendered = Vec::new();
    let mut done = 0_u64;
    let total = quanta * Q;
    let mut render_block = |scheduler: &mut CompiledEventScheduler,
                            renderer: &mut PreparedRenderer,
                            store: &mut PerformanceIngress,
                            rendered: &mut Vec<f32>,
                            done: &mut u64| {
        let frames = (Q as usize).min((total - *done) as usize);
        let mut block = vec![0.0_f32; frames];
        let output = AudioBlockMut::new(&mut block, frames, ChannelLayout::Mono).expect("shaped");
        scheduler
            .render_with_ingress(renderer, &mut publication, Some(store), output)
            .expect("the pass publishes");
        rendered.extend_from_slice(&block);
        *done += frames as u64;
    };
    for edge in edges {
        // The render clock reaches the edge's quantum before the edge is offered.
        while done < total && done + Q <= edge.at {
            render_block(
                &mut scheduler,
                &mut renderer,
                &mut store,
                &mut rendered,
                &mut done,
            );
        }
        match edge.releases {
            None => {
                let identity = control
                    .offer_note_on(
                        &mut store,
                        SampleTime::new(edge.at),
                        slot,
                        perty_engine::quantities::MidiNote::new(edge.key).expect("key"),
                        perty_engine::quantities::Velocity::saturating(edge.velocity),
                    )
                    .expect("the note-on is admitted, stealing if it must");
                identities.push(identity);
            }
            Some(of) => match edge.cents {
                Some(cents) => control
                    .offer_bend(
                        &mut store,
                        SampleTime::new(edge.at),
                        identities[of],
                        perty_engine::quantities::Cents::new(cents).expect("a bend"),
                    )
                    .expect("the bend is admitted"),
                None => control
                    .offer_note_off(&mut store, SampleTime::new(edge.at), identities[of])
                    .expect("the release is admitted"),
            },
        }
    }
    while done < total {
        render_block(
            &mut scheduler,
            &mut renderer,
            &mut store,
            &mut rendered,
            &mut done,
        );
    }
    (rendered, store.counters(), renderer)
}

/// Sample-for-sample equality, reported at the first frame that differs.
pub(super) fn assert_same(live: &[f32], compiled: &[f32], what: &str) {
    assert_eq!(live.len(), compiled.len(), "{what}: lengths differ");
    if let Some(frame) = live.iter().zip(compiled).position(|(l, c)| l != c) {
        panic!(
            "{what}: frame {frame} (quantum {}, offset {}): live {} against compiled {}",
            frame / Q as usize,
            frame % Q as usize,
            live[frame],
            compiled[frame]
        );
    }
}

/// Render a live-only plan, offering into the store through `offer`, one block at a time.
pub(super) fn drive(
    offers: impl FnOnce(&mut StreamControl, &mut PerformanceIngress, perty_engine::plan::NoteSlot),
    partition: &[usize],
) -> (Vec<f32>, PerformanceIngress) {
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");
    offers(&mut control, &mut store, note);

    let mut publication = arbiter();
    let mut rendered = Vec::with_capacity(TOTAL_FRAMES);
    for &frames in partition {
        let mut block = vec![0.0_f32; frames];
        let output = AudioBlockMut::new(&mut block, frames, ChannelLayout::Mono)
            .expect("the output block is shaped correctly");
        scheduler
            .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
            .expect("the pass publishes the store");
        rendered.extend_from_slice(&block);
    }
    (rendered, store)
}

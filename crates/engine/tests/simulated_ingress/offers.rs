//! Admitted offers, stamps and releases.
use super::*;

#[test]
fn a_live_note_under_nineteen_tet_reaches_the_same_samples_as_the_compiled_one() {
    // `P06-S006`: the live boundary offers a key and never a frequency, so the tuning the
    // plan states is the one both paths resolve through. Under nineteen-tone equal
    // temperament the live and the compiled renders of one key are the same samples, and
    // both differ from the twelve-tone render of that key — the second assertion is what
    // makes the first say something, since two paths ignoring the tuning would also agree.
    let plain = perty_engine::ir::StealingPolicy::None;
    let edges = [on(0, 72, 1.0), off(20 * Q, 0)];
    let compiled = render_compiled_edges_on(
        &pitched_with(
            stealing(compiled_only_notes(2), plain),
            common::nineteen_tet(),
        ),
        &edges,
        24,
    );
    let (live, counters, renderer) = render_live_edges_on(
        &pitched_with(stealing(live_only(2, 2), plain), common::nineteen_tet()),
        &edges,
        24,
    );
    assert_same(
        &live,
        &compiled,
        "the live note under nineteen-tone did not render as the compiled one",
    );
    assert_eq!(counters.orphan_releases(), 0);
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
    let twelve = render_compiled_edges_on(
        &pitched(stealing(compiled_only_notes(2), plain)),
        &edges,
        24,
    );
    assert!(
        live.iter().zip(&twelve).any(|(a, b)| a != b),
        "nineteen-tone rendered the twelve-tone samples, so the tuning reached neither path"
    );
}

#[test]
fn a_simulated_ingress_note_reaches_the_same_samples_as_the_compiled_one() {
    let partitions: [&[usize]; 4] = [&WHOLE, &BLOCKS_256, &BLOCKS_64, &IRREGULAR];

    for (index, partition) in partitions.iter().enumerate() {
        let compiled = render_compiled(partition);
        let (ingress, renderer, _spent) = render_ingress(partition);
        assert_eq!(
            ingress, compiled,
            "partition {index}: the ingress producer and the compiled path must reach the same \
             samples"
        );
        assert_eq!(
            renderer.diagnostics().late_events(),
            0,
            "partition {index}: an on-time offer must not reach the preserving late clamp"
        );
    }

    // And the samples are the declared ones rather than merely equal to each other: two
    // paths that both rounded to a quantum boundary would agree with each other and be
    // wrong. `Q` is the renderer's declared constant live-output carry.
    let compiled = render_compiled(&WHOLE);
    let sounding = ON + Q..OFF + Q;
    for (frame, sample) in compiled.iter().copied().enumerate() {
        let expected = if sounding.contains(&(frame as u64)) {
            1.0
        } else {
            0.0
        };
        assert_eq!(
            sample, expected,
            "frame {frame} must reflect the exact edge plus the declared carry"
        );
    }
}

#[test]
fn a_live_note_on_spends_the_live_share_and_its_release_the_guaranteed_one() {
    // ADR-0046 clause 6: a live note-on is charged to the live share, and "when an
    // individual release becomes publishable it redeems one hold into the guaranteed-release
    // share". One producer, one queue, **two** classes.
    //
    // Without this the equivalence test above is blind to attribution — charging both edges
    // to the live share renders exactly the same audio, so the whole point of the partition
    // would be unchecked. That was a real gap: the mutation passed every other test in this
    // file.
    let (_rendered, _renderer, arbiter) = render_ingress(&WHOLE);
    assert_eq!(
        arbiter.high_water(ProducerClass::Live),
        EventCount::measured(1),
        "the note-on spends the live share"
    );
    assert_eq!(
        arbiter.high_water(ProducerClass::Release),
        EventCount::measured(1),
        "the release redeems its hold into the guaranteed-release share"
    );
    assert_eq!(
        arbiter.high_water(ProducerClass::Compiled),
        EventCount::NONE,
        "the compiled stream is empty, so nothing may be charged to it"
    );
}

#[test]
fn a_note_on_that_cannot_take_all_three_resources_is_dropped_with_the_resource_named() {
    let plan = plan_with(live_only(8, 2));
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    // **Each resource is exhausted on its own**, which is the whole point of naming it.
    // An earlier version declared four notes and four holds, so the fifth offer exhausted
    // both at once and the test proved only which branch runs first — an independent review
    // found that it established branch priority rather than classification.
    // Eight identities, two holds: the third note-on exhausts the **hold** while six
    // identities are still free, so nothing but the hold can explain the refusal.
    for frame in 0..2 {
        let _open = control
            .offer_note_on(
                &mut store,
                SampleTime::new(frame),
                note,
                common::any_key(),
                perty_engine::quantities::Velocity::FULL,
            )
            .expect("the entitlement covers two");
    }
    let refused = control
        .offer_note_on(
            &mut store,
            SampleTime::new(2),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("the third exceeds the hold entitlement");
    assert_eq!(
        refused,
        IngressRefused::Dropped {
            resource: ExhaustedResource::Hold
        }
    );
    assert_eq!(store.counters().dropped_hold(), 1);
    assert_eq!(store.counters().dropped_identity(), 0);

    // **The mirror image cannot be built, and finding that out is the useful half.** An
    // identity-only exhaustion needs a plan whose identity range is smaller than its hold
    // entitlement, and admission refuses one: `ProducerHoldsExceedNotes` rejects
    // `live_only(2, 8)` at compile time, because a producer cannot owe more releases than
    // it can sound notes. With `holds <= notes` the hold is always reached first or at the
    // same moment, so the identity branch is reachable in this phase only through
    // `ProducerRangeEroded` — an index whose `u32` generation space is spent, which no test
    // can walk to.
    //
    // The branch is kept because `HOST-INV-009` names finite identity exhaustion as one of
    // the three causes. Continuation retains this table, including any eroded indices;
    // resetting to a separate owner never reissues identities from it. Rebuilding with
    // outstanding obligations stays refused. This fixture does not walk the u32 ceiling;
    // the dedicated reduced-generation controls exercise the finite boundary separately.
    assert!(
        std::panic::catch_unwind(|| plan_with(live_only(2, 8))).is_err(),
        "a plan owing more releases than it can sound notes is refused at admission"
    );
}

#[test]
fn a_note_on_is_refused_when_the_queue_has_no_room_for_the_release_it_would_owe() {
    // **The boundary case, and the one an easier test cannot see.** ADR-0046 clause 6
    // promises that an accepted note-on's release "cannot be dropped by queue pressure", so
    // the queue reserves a slot for every outstanding hold. A note-on therefore needs *two*
    // units of room: its own entry and that reservation.
    //
    // Filling to a single free slot is what separates the two arithmetics. Charging a
    // note-on one unit admits it here and leaves its release nowhere to go — which either
    // overwrites an undrained entry or breaks the promise. The fixture asserts the refusal
    // at one free slot and the acceptance at two, so an off-by-one in either direction
    // fails it.
    let plan = plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let depth = host
        .limits()
        .events()
        .queues()
        .performance_ingress_capacity()
        .get() as usize;
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");
    let param = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_GATE)
        .expect("the envelope's gate is a prepared parameter");

    // Two free slots left: a note-on fits, with room kept for its release.
    for index in 0..depth - 2 {
        control
            .offer_parameter(
                &mut store,
                SampleTime::new(index as u64),
                param,
                perty_engine::quantities::ParameterValue::ZERO,
            )
            .expect("a parameter write needs one slot and reserves nothing");
    }
    let mut probe = store;
    // Stamps stay non-decreasing: the store refuses a past it has already left, so the
    // fixture's filler decides where the note has to sit.
    let identity = control
        .offer_note_on(
            &mut probe,
            SampleTime::new(depth as u64),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("two free slots hold a note-on and its reservation");
    control
        .offer_note_off(&mut probe, SampleTime::new(depth as u64 + Q), identity)
        .expect("the release takes the slot its hold reserved");

    // One free slot left: the note-on is refused, naming the slot. A fresh stream, because
    // a stream serves one store and the probe above latched the other one.
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    for index in 0..depth - 1 {
        control
            .offer_parameter(
                &mut store,
                SampleTime::new(index as u64),
                param,
                perty_engine::quantities::ParameterValue::ZERO,
            )
            .expect("a parameter write needs one slot");
    }
    let refused = control
        .offer_note_on(
            &mut store,
            SampleTime::new(depth as u64),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect_err("one free slot cannot hold a note-on and its release");
    assert_eq!(
        refused,
        IngressRefused::Dropped {
            resource: ExhaustedResource::Slot
        }
    );
}

#[test]
fn a_release_naming_no_open_note_is_refused_at_the_boundary_rather_than_queued() {
    let plan = plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(0),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the note-on is admitted");
    control
        .offer_note_off(&mut store, SampleTime::new(Q), identity)
        .expect("the first release resolves");
    // Replaying it names a spent occurrence. Refusing here rather than queuing it is what
    // keeps a producer's mistake from spending a slot to reach a renderer that refuses it
    // one pass later.
    let refused = control
        .offer_note_off(&mut store, SampleTime::new(2 * Q), identity)
        .expect_err("a spent occurrence releases nothing");
    assert!(matches!(refused, IngressRefused::OrphanRelease { .. }));
    assert_eq!(store.counters().orphan_releases(), 1);
    assert_eq!(store.counters().dropped(), 0, "an orphan is not a drop");
}
#[test]
fn the_live_boundary_s_drops_reach_the_structured_report_with_the_cause_kept() {
    // `HOST-INV-009` requires two things of a registered live store, and they are separate:
    // the drop is counted with the exhausted resource named, and the count **reaches the
    // structured diagnostics report**. The drop happens on the producing half before
    // acceptance, where the report cannot be reached, so the drain is the only point at
    // which the two halves meet — and without that step the second requirement is unmet
    // however carefully the first one is.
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

    // Four is the declared entitlement, so the fifth and sixth are dropped on the hold.
    let mut open = Vec::new();
    for frame in 0..4 {
        open.push(
            control
                .offer_note_on(
                    &mut store,
                    SampleTime::new(frame),
                    note,
                    common::any_key(),
                    perty_engine::quantities::Velocity::FULL,
                )
                .expect("the entitlement covers four"),
        );
    }
    for frame in 4..6 {
        assert!(
            control
                .offer_note_on(
                    &mut store,
                    SampleTime::new(frame),
                    note,
                    common::any_key(),
                    perty_engine::quantities::Velocity::FULL
                )
                .is_err()
        );
    }
    assert_eq!(store.counters().dropped_hold(), 2);
    assert_eq!(
        renderer.diagnostics().ingress_dropped(),
        0,
        "nothing has reached the report before a pass has run"
    );

    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output = AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono)
        .expect("the output block is shaped correctly");
    let mut publication = arbiter();
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the pass publishes the store");

    assert_eq!(renderer.diagnostics().ingress_dropped_hold(), 2);
    assert_eq!(renderer.diagnostics().ingress_dropped_slot(), 0);
    assert_eq!(renderer.diagnostics().ingress_dropped_identity(), 0);
    assert_eq!(renderer.diagnostics().ingress_dropped(), 2);

    // A second pass must not count the same two again. The store's counters are cumulative
    // over the stream, so the report mirrors them rather than accumulating them — adding
    // each pass would report every earlier drop again on every callback.
    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output = AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono)
        .expect("the output block is shaped correctly");
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the second pass runs");
    assert_eq!(
        renderer.diagnostics().ingress_dropped(),
        2,
        "a cumulative total mirrored each pass must not be added to itself"
    );
    let _ = open;
}

#[test]
fn a_note_and_its_release_at_one_render_position_apply_in_the_order_they_were_offered() {
    // **`SOUND-INV-020`'s decisive case, and the one the equivalence render cannot see.**
    // There the two edges sit at different samples, so position sorting restores their order
    // whatever the drain did with them — an independent review found the fixture proving
    // nothing about ordering. Here they share a render position, and only the order they
    // were presented in decides.
    //
    // The falsifier is loud rather than subtle. Applied on-then-off, the gate rises and
    // falls at one sample and nothing sounds. Applied off-then-on — which is what any order
    // derived from ADR-0046's capacity classes produces, since the release is charged to the
    // guaranteed-release share and the note-on to the live one — the release finds no live
    // note, is refused as an orphan, and the note-on that follows sounds to the end of the
    // render with nothing left to end it.
    let (rendered, store) = drive(
        |control, store, note| {
            let identity = control
                .offer_note_on(
                    store,
                    SampleTime::new(ON),
                    note,
                    common::any_key(),
                    perty_engine::quantities::Velocity::FULL,
                )
                .expect("the note-on is admitted");
            control
                .offer_note_off(store, SampleTime::new(ON), identity)
                .expect("its release at the same sample is admitted");
        },
        &WHOLE,
    );
    assert!(store.is_empty(), "both edges were drained");
    assert!(
        rendered.iter().all(|sample| *sample == 0.0),
        "a note released at the sample it starts sounds for no frames; a non-silent render \
         means the release was applied before the note-on it discharges"
    );
}

#[test]
fn an_entry_whose_destination_is_past_the_window_waits_for_the_call_that_reaches_it() {
    // ADR-0046 clause 3: "an accepted queue entry waits only for its destination to enter
    // the horizon". A drain that charged everything it held would place a later note in this
    // call's window; one that charged nothing would strand it. The fixture renders one 64-
    // frame block and asserts the entry is still queued, then renders the rest and asserts
    // it arrived at its own sample.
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
    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the note-on is admitted");
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect("the release is admitted");

    let mut publication = arbiter();
    let mut block = vec![0.0_f32; 64];
    let output = AudioBlockMut::new(&mut block, 64, ChannelLayout::Mono).expect("shaped block");
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the first call renders one quantum");
    assert_eq!(
        store.len(),
        2,
        "both destinations are past a window of one quantum, so neither is charged yet"
    );
    assert!(
        block.iter().all(|sample| *sample == 0.0),
        "nothing sounds before the note's own sample"
    );

    let mut block = vec![0.0_f32; TOTAL_FRAMES - 64];
    let output = AudioBlockMut::new(&mut block, TOTAL_FRAMES - 64, ChannelLayout::Mono)
        .expect("shaped block");
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the rest of the render reaches both destinations");
    assert!(store.is_empty(), "both entries were charged once reachable");
    // The first block covered frames 0..64 and the note starts at ON plus the declared
    // carry, so the step falls inside this second block at that offset.
    let first = block.iter().position(|sample| *sample != 0.0);
    assert_eq!(
        first,
        Some((ON + Q - 64) as usize),
        "the waiting entry landed on its own sample, not on the window it first missed"
    );
}

#[test]
fn the_ring_wraps_and_delivers_every_entry_exactly_once() {
    // The queue is a ring, so `tail` passes the end and starts again. A drain that assumed a
    // linear span would lose or repeat entries after the first wrap.
    //
    // **Every entry has to be distinguishable for loss to be observable**, and a first
    // version's were not: it wrote the same zero value from every slot and asserted only
    // emptiness and a charge count. Here each write lands in its **own** quantum and
    // alternates the gate, so the render is a square wave whose edges are the quantum
    // boundaries, and a lost entry merges two cells.
    //
    // **Duplication is invisible in that wave and is checked separately.** Charging one
    // write twice into its own quantum is idempotent — the same value wins either way — so
    // the audio cannot see it; what it consumes is the share, and the peak below is where
    // that shows. Loss and duplication need different instruments, and an earlier version of
    // this comment claimed one fixture covered both.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("preparation succeeds");
    let empty = AdmittedCompiledStream::admit(&plan, &[]).expect("an empty stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &empty).expect("the schedule is valid");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let depth = host
        .limits()
        .events()
        .queues()
        .performance_ingress_capacity()
        .get() as usize;
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let param = plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_GATE)
        .expect("the envelope's gate is a prepared parameter");

    // One 1 024-frame block is 16 quanta, and the ring holds 32 entries, so three blocks of
    // 16 writes offer 48 — the ring wraps during the second block and again in the third.
    const PER_BLOCK: usize = 1_024 / QUANTUM_FRAMES as usize;
    let mut publication = arbiter();
    let mut rendered = Vec::new();
    let mut quantum = 0_u64;
    for _ in 0..3 {
        for _ in 0..PER_BLOCK {
            // Alternate the gate, one write per quantum boundary.
            let value = if quantum.is_multiple_of(2) {
                perty_engine::quantities::ParameterValue::ONE
            } else {
                perty_engine::quantities::ParameterValue::ZERO
            };
            control
                .offer_parameter(&mut store, SampleTime::new(quantum * Q), param, value)
                .expect("each block's writes fit the ring");
            quantum += 1;
        }
        let mut block = vec![0.0_f32; 1_024];
        let output =
            AudioBlockMut::new(&mut block, 1_024, ChannelLayout::Mono).expect("shaped block");
        scheduler
            .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
            .expect("the pass drains the ring");
        rendered.extend_from_slice(&block);
    }
    // A fourth block with nothing offered, to flush what the renderer's declared `Q`-frame
    // live-output carry still holds. Asserting emptiness per block would be asserting that
    // the carry does not exist.
    let mut block = vec![0.0_f32; 1_024];
    let output = AudioBlockMut::new(&mut block, 1_024, ChannelLayout::Mono).expect("shaped block");
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the flush pass renders");
    rendered.extend_from_slice(&block);
    assert!(store.is_empty(), "every entry was drained");
    assert!(
        quantum as usize > depth,
        "the fixture offered more entries than the ring holds"
    );

    // **The output is the evidence.** The gate is a sample-positioned control, so each write
    // takes effect at its own quantum boundary and the amplifier holds that level until the
    // next one. Live output carries the renderer's declared `Q` frames, so the write for
    // quantum `k` appears in output cell `k + 1`; cell zero is the gate before any write.
    // A lost entry merges two cells and breaks this comparison. A duplicate does not reach
    // it at all: see the share peak below.
    // The envelope is a voice-scope node with four instances, and a parameter write fans out
    // over every instance of its control (`P06-S001`), so an open gate sounds on all four
    // and the voice sum carries their total: the high cell is `instances`, not one.
    let instances = plan.voice_instances().get() as f32;
    for (frame, sample) in rendered.iter().copied().enumerate() {
        let cell = frame as u64 / Q;
        // Past the last write the gate holds what that write left, so the source cell is
        // clamped rather than special-cased.
        let written = cell.saturating_sub(1).min(quantum.saturating_sub(1));
        let expected = if cell == 0 {
            0.0
        } else if written.is_multiple_of(2) {
            instances
        } else {
            0.0
        };
        assert_eq!(
            sample, expected,
            "output frame {frame} is cell {cell}, which carries the write for quantum \
             {cell} minus one and no other"
        );
    }
    assert_eq!(
        renderer.diagnostics().ingress_dropped(),
        0,
        "wrapping is not a shortage"
    );

    // **Loss and duplication need different instruments, and the audio only sees one.**
    // Charging one write twice into its own quantum is idempotent — the same value wins
    // either way — so the pattern above cannot see it. What a duplicate does consume is the
    // share, and with exactly one write per quantum the live class's peak is one. A
    // mutation charging an entry twice moves it to two and fails here; the same mutation
    // leaves the render untouched.
    assert_eq!(
        publication.high_water(ProducerClass::Live),
        EventCount::measured(1),
        "one write per quantum means the live share never peaks above one"
    );
}

#[test]
fn an_orphan_release_reaches_the_structured_report_and_not_the_drop_count() {
    // `HOST-INV-009` requires the boundary's counts to reach the structured report, and the
    // one that is **not** a drop is the easy one to leave store-local. Removing that
    // argument from the mirror passed every earlier fixture, because they asserted
    // `IngressCounters` and never rendered afterwards — an independent review found it.
    //
    // The fixture also pins the classification: an orphan release is a refusal and not a
    // shortage, so it may not reach the drop count. **The store's other non-drop refusals
    // are the non-monotone stamp and the two store-identity refusals**; the out-of-horizon
    // one this fixture once also covered is gone with the check, which this slice cut.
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

    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("the note-on is admitted");
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect("the release is admitted");
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect_err("a spent occurrence releases nothing");

    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output = AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono)
        .expect("the output block is shaped correctly");
    let mut publication = arbiter();
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the pass publishes the store");

    // The boundary's own field. The condition has two sites — this one refused before
    // acceptance, the renderer's refused an event it was handed — so merging them would
    // report a defect at the wrong point.
    let report = renderer.diagnostics();
    assert_eq!(report.ingress_orphan_releases(), 1);
    assert_eq!(
        report.ingress_dropped(),
        0,
        "a refusal is not a shortage, so it does not consume HOST-INV-009's drop licence"
    );
    // And it is the boundary's own field, not the renderer's: nothing reached the renderer
    // to be refused there, so merging the two would report a defect at the wrong point and
    // send someone to fix the wrong half.
    assert_eq!(report.orphan_note_events(), 0);
}

#[test]
fn simulated_has_one_literal_construction_site_in_this_crate_s_source() {
    // A guard toward ADR-0053's fourth owed check, and **not that check**. The record asks
    // for a standing scan finding exactly one construction site "in this repository"; this
    // reads one crate and one spelling, so it is a weaker statement wearing a narrower name.
    // Closing the obligation needs a method that can carry the wider claim.
    //
    // **Its limits are wider than the record implies, and are stated rather than glossed.**
    // It establishes that one place in this crate's `src` writes the literal path
    // `TimeSource::Simulated` — the crate-wide factory in `ingress/offers.rs`. It would **not** see an aliased
    // import, a wildcard `use`, a `Self::Simulated` inside the enum's own module, or a
    // construction in another crate, and it says nothing about whether a release build calls
    // the store or about a downstream consumer of a public enum. An independent review
    // pointed out that "this repository" and "one construction site" both claim more than a
    // scan of this shape can carry.
    //
    // What bounds release reachability is not this scan and not the crate's dependency
    // edges either — a first answer claimed the latter and it was false, since the three
    // permitted measurement examples link this crate in `--release`. It is the default-on
    // `simulated-ingress` feature, which gates the store's constructor and the three offers
    // that fill it. Clause 5's prohibition on a live adapter stamping one stays contractual
    // on top of that, because no boundary here can constrain a downstream consumer of a
    // public enum. Test source is excluded because a fixture asserting the variant's
    // behaviour is not an adapter.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sites = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(path) = stack.pop() {
        for entry in std::fs::read_dir(&path).expect("the crate source is readable") {
            let entry = entry.expect("a readable directory entry");
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
                continue;
            }
            // Unit tests live in `tests` and `*_tests` files and directories, which
            // `scripts/check_test_placement.py` keeps separate from production source. The
            // scan covers what a release build compiles into the library. Only the path below
            // `src` counts, so the checkout's own location cannot exclude anything.
            let relative = path
                .strip_prefix(&root)
                .expect("a path below the source root");
            if relative.with_extension("").components().any(|component| {
                let name = component.as_os_str().to_string_lossy();
                name == "tests" || name.ends_with("_tests")
            }) {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("a readable source file");
            for (number, line) in source.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                if code.contains("TimeSource::Simulated") {
                    sites.push(format!("{}:{}", path.display(), number + 1));
                }
            }
        }
    }
    assert_eq!(
        sites.len(),
        1,
        "this crate's production source must write the literal path exactly once; found \
         {sites:?}"
    );
    assert!(
        sites[0].contains("ingress/offers.rs"),
        "the one site must be the simulated provenance factory in ingress/offers.rs, not {}",
        sites[0]
    );
}

#[test]
fn a_simulated_stamp_inside_the_horizon_is_admitted_and_moves_no_arrival_counter() {
    // ADR-0053's arrival-counter check: `Simulated` declares no arrival uncertainty, because
    // it is exact by construction, and folding it into the arrival counter would put a
    // fallback measurement in the report for a fallback that does not exist. Falsified by a
    // mutation that folds it in.
    //
    // **The record's horizon pair is owed, not covered here.** It needs the store to check
    // the forward horizon, which this slice cut: taking that check would be a second
    // evaluation site `HOST-INV-013` forbids, and which site the invariant means is the
    // decision `NOW.md` records. The check and the pair arrive together in the slice after
    // it.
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

    let identity = control
        .offer_note_on(
            &mut store,
            SampleTime::new(ON),
            note,
            common::any_key(),
            perty_engine::quantities::Velocity::FULL,
        )
        .expect("a stamp inside the horizon is admitted");
    control
        .offer_note_off(&mut store, SampleTime::new(OFF), identity)
        .expect("and so is its release");

    let mut block = vec![0.0_f32; TOTAL_FRAMES];
    let output =
        AudioBlockMut::new(&mut block, TOTAL_FRAMES, ChannelLayout::Mono).expect("shaped block");
    let mut publication = arbiter();
    scheduler
        .render_with_ingress(&mut renderer, &mut publication, Some(&mut store), output)
        .expect("the pass publishes both edges");
    assert!(store.is_empty(), "both edges reached the renderer");
    assert_eq!(
        renderer.diagnostics().arrival_stamped_events(),
        0,
        "a simulated stamp is exact by construction and declares no arrival fallback"
    );
}

#[test]
fn the_horizon_pair_a_simulated_stamp_beyond_it_is_refused_and_one_inside_admitted() {
    // **ADR-0053's owed obligation, and it is owed as a pair.** Either half alone passes with
    // the predicate inverted: a fixture that only refuses would pass an implementation that
    // refuses everything, and one that only admits would pass an implementation that checks
    // nothing. The record asked for both, and until `HOST-INV-013`'s evaluation site was
    // settled there was no check to test — the maintainer settled it on 2026-09-01 on the
    // reading that the boundary admitting into bounded source storage is the one site.
    //
    // Measured from the clock the **drain** last recorded. A store whose drain has not run
    // measures from its origin, which is why both offers here are made against a fresh store.
    let plan = plan();
    let (mut control, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("preparation");
    let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
    let mut store = PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer)
        .expect("the live producer has a store");
    let horizon = plan.forward_event_horizon().as_u64();
    let note = plan.resolve_note(ENVELOPE).expect("the envelope plays");

    // One sample past the horizon: refused, and the refusal names both times.
    let beyond = SampleTime::new(horizon + 1);
    match control.offer_note_on(
        &mut store,
        beyond,
        note,
        common::any_key(),
        perty_engine::quantities::Velocity::FULL,
    ) {
        Err(perty_engine::ingress::IngressRefused::BeyondHorizon { time, horizon_end }) => {
            assert_eq!(time, beyond);
            assert_eq!(horizon_end, SampleTime::new(horizon));
        }
        other => panic!("expected a horizon refusal, got {other:?}"),
    }
    assert_eq!(
        store.counters().beyond_horizon(),
        1,
        "HOST-INV-009 requires the refusal to be counted at the boundary"
    );

    // The last stamp inside it: admitted. This is the half that fails if the check is
    // off by one in the closing direction, or if it refuses everything.
    assert!(
        control
            .offer_note_on(
                &mut store,
                SampleTime::new(horizon),
                note,
                common::any_key(),
                perty_engine::quantities::Velocity::FULL
            )
            .is_ok(),
        "the horizon's own sample is inside it"
    );
}

#[test]
fn release_group_is_atomic_sample_exact_and_preserves_reused_identity_order() {
    use perty_engine::ingress::ReleaseCause;
    let mut reference = None;
    for partitions in [&WHOLE[..], &BLOCKS_64, &IRREGULAR] {
        let plan = plan();
        let note = plan.resolve_note(ENVELOPE).unwrap();
        let host = common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono);
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
        let empty = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &empty).unwrap();
        let mut publication = arbiter();
        let mut store =
            PerformanceIngress::prepare(&host, &plan, ONLY_PRODUCER, &renderer).unwrap();
        let mut ids = Vec::new();
        for _ in 0..4 {
            ids.push(
                control
                    .offer_note_on(
                        &mut store,
                        SampleTime::new(17),
                        note,
                        common::any_key(),
                        perty_engine::quantities::Velocity::FULL,
                    )
                    .unwrap(),
            );
        }
        let prior = (
            store.len(),
            store.holds_outstanding(),
            control.live_notes_open(),
        );
        assert!(
            control
                .offer_release_group(
                    &mut store,
                    SampleTime::new(51),
                    &[ids[0], ids[0]],
                    ReleaseCause::Panic
                )
                .is_err()
        );
        assert_eq!(
            (
                store.len(),
                store.holds_outstanding(),
                control.live_notes_open()
            ),
            prior
        );
        {
            control
                .offer_release_group(&mut store, SampleTime::new(51), &ids, ReleaseCause::Panic)
                .unwrap();
        }
        assert_eq!(store.holds_outstanding(), EventCount::NONE);
        let fresh = control
            .offer_note_on(
                &mut store,
                SampleTime::new(52),
                note,
                common::any_key(),
                perty_engine::quantities::Velocity::FULL,
            )
            .unwrap();
        assert!(!ids.contains(&fresh));
        control
            .offer_note_off(&mut store, SampleTime::new(83), fresh)
            .unwrap();
        let mut pcm = Vec::new();
        for frames in partitions {
            let mut output = vec![0.0; *frames];
            {
                scheduler
                    .render_with_ingress(
                        &mut renderer,
                        &mut publication,
                        Some(&mut store),
                        AudioBlockMut::new(&mut output, *frames, ChannelLayout::Mono).unwrap(),
                    )
                    .unwrap();
            }
            pcm.extend(output);
        }
        assert_eq!(pcm[64 + 50], 4.0);
        assert_eq!(pcm[64 + 51], 0.0);
        assert_eq!(pcm[64 + 52], 1.0);
        assert!(pcm[64 + 83..].iter().all(|value| *value == 0.0));
        if let Some(reference) = &reference {
            assert_eq!(&pcm, reference);
        } else {
            reference = Some(pcm);
        }
    }
}

#[test]
fn finite_live_owner_sustains_by_source_and_stops_without_partition_effects() {
    use perty_engine::{
        host::{
            EndpointId,
            input::{InputCapacity, InputLimits, SimulatedNoteInput},
            live::{AuditionId, AuditionOutcome, LiveInputStream},
        },
        ingress::ReleaseCause,
        quantities::PreparedBytes,
        recording::notes::Midi1Input,
    };
    let mut inputs: Vec<_> = ["live-one", "live-two"]
        .into_iter()
        .map(|name| {
            SimulatedNoteInput::new(
                EndpointId::new(name.to_string()).unwrap(),
                InputLimits {
                    cells: InputCapacity::new(4).unwrap(),
                    bytes: PreparedBytes::measured(65536),
                },
            )
            .unwrap()
        })
        .collect();
    let sources = [inputs[0].begin().unwrap(), inputs[1].begin().unwrap()];
    let mut reference = None;
    for partition in [64, 37, 4096] {
        let plan = plan();
        let note = plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            plan,
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        // Pre-roll works with no initial note and no separately held control owner.
        let mut prefix = [0.0; 64];
        live.render(AudioBlockMut::new(&mut prefix, 64, ChannelLayout::Mono).unwrap())
            .unwrap();
        for (serial, (source, at, bytes)) in [
            (0, 17, [0x90, 60, 100]),
            (0, 25, [0xb0, 64, 127]),
            (1, 30, [0x90, 64, 100]),
            (0, 31, [0x80, 60, 0]),
            (1, 60, [0x80, 64, 0]),
            (0, 91, [0xb0, 64, 0]),
            (0, 100, [0x90, 67, 100]),
        ]
        .into_iter()
        .enumerate()
        {
            live.queue(
                AuditionId::new(sources[source], serial as u64 + 1).unwrap(),
                SampleTime::new(at),
                Midi1Input::from_bytes(bytes).unwrap(),
            )
            .unwrap();
        }
        live.end_at(SampleTime::new(128), ReleaseCause::Stop)
            .unwrap();
        let mut pcm = vec![0.0; 320];
        for block in pcm.chunks_mut(partition) {
            let frames = block.len();
            {
                live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                    .unwrap();
            }
        }
        assert!(pcm[17] > 0.0);
        assert!(pcm[30] > pcm[17]);
        assert_eq!(pcm[31], pcm[30], "pedal holds only its own source");
        assert_eq!(pcm[60], pcm[17], "other source releases normally");
        assert_eq!(pcm[91], 0.0);
        assert!(pcm[100] > 0.0);
        assert!(pcm[128..].iter().all(|sample| *sample == 0.0));
        assert_eq!(live.holds(), EventCount::NONE);
        assert_eq!(live.outcomes().count(), 7);
        let late = AuditionId::new(sources[0], 99).unwrap();
        live.queue(
            late,
            SampleTime::new(1),
            Midi1Input::from_bytes([0x90, 60, 100]).unwrap(),
        )
        .unwrap();
        assert_eq!(
            live.outcomes().find(|(id, _)| *id == late).unwrap().1,
            AuditionOutcome::Cancelled
        );
        if let Some(reference) = &reference {
            assert_eq!(&pcm, reference);
        } else {
            reference = Some(pcm);
        }
    }
}

#[test]
fn late_live_input_keeps_actual_time_and_refused_on_tombstones_do_not_release_another_note() {
    use perty_engine::{
        host::{
            EndpointId,
            input::{InputCapacity, InputLimits, SimulatedNoteInput},
            live::{AuditionId, AuditionOutcome, LiveInputStream},
        },
        quantities::PreparedBytes,
        recording::notes::Midi1Input,
    };
    let mut source = SimulatedNoteInput::new(
        EndpointId::new("late-live".into()).unwrap(),
        InputLimits {
            cells: InputCapacity::new(4).unwrap(),
            bytes: PreparedBytes::measured(65536),
        },
    )
    .unwrap();
    let source = source.begin().unwrap();
    let plan = plan_with(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::measured(1),
        }],
        ..PlanDeclarations::default()
    });
    let note = plan.resolve_note(ENVELOPE).unwrap();
    let mut live = LiveInputStream::prepare(
        plan,
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
        note,
        &[source],
        EventCount::measured(8),
        PreparedBytes::measured(1_000_000),
    )
    .unwrap();
    let mut pre = [0.0; 192];
    live.render(AudioBlockMut::new(&mut pre, 192, ChannelLayout::Mono).unwrap())
        .unwrap();
    for (serial, at, bytes) in [
        (1, 10, [0x90, 60, 100]),
        (2, 11, [0x90, 60, 100]),
        (3, 12, [0x80, 60, 0]),
        (4, 13, [0x90, 60, 100]),
        (5, 14, [0x80, 60, 0]),
    ] {
        live.queue(
            AuditionId::new(source, serial).unwrap(),
            SampleTime::new(at),
            Midi1Input::from_bytes(bytes).unwrap(),
        )
        .unwrap();
    }
    let mut pcm = [0.0; 128];
    live.render(AudioBlockMut::new(&mut pcm, 128, ChannelLayout::Mono).unwrap())
        .unwrap();
    let outcomes: Vec<_> = live.outcomes().map(|(_, o)| o).collect();
    assert_eq!(
        outcomes[0],
        AuditionOutcome::Executed {
            epoch: live.epoch(),
            at: SampleTime::new(128)
        }
    );
    assert!(matches!(outcomes[1], AuditionOutcome::Refused(_)));
    assert_eq!(
        outcomes[4],
        AuditionOutcome::NotSounded,
        "the second release consumes the refused second onset"
    );
    assert_eq!(
        live.holds(),
        EventCount::measured(1),
        "the third occurrence remains sounding"
    );
    assert!(pcm.iter().any(|value| *value > 0.0));
}

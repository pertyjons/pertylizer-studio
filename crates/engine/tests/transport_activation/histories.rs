//! Histories, pitch and restored notes.
use super::*;

#[test]
fn a_history_that_steals_builds_and_counts_the_taken_notes_release() {
    // ADR-0058 in the anchored walk. Three notes on a two-voice plan before the destination:
    // the third takes the first, as it would have when played through, so the history is not
    // an over-emission and the seek builds. After the anchor come the three releases: the
    // taken note's names a note the steal ended and is dropped and counted; the other two
    // cross the anchor and are omitted with their bare gate-downs, as any crossing release.
    let plan = common::admit(
        &gated_constant_stealing(2),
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
            keyed(&plan, Q, 67, true),
            keyed(&plan, 2 * Q, 72, true),
            keyed(&plan, 6 * Q, 60, false),
            keyed(&plan, 8 * Q, 67, false),
            keyed(&plan, 10 * Q, 72, false),
        ],
    );
    let activation = control
        .plan_activation(&stream, request(4 * Q, 4 * Q))
        .expect("a history that steals is not an over-emission");
    assert_eq!(
        activation.released_after_steal(),
        1,
        "the taken note's release"
    );
    assert_eq!(
        activation.omitted_releases(),
        2,
        "the two crossing releases"
    );
    assert_eq!(
        activation.events(),
        2,
        "their two bare gate-downs, and nothing else"
    );
}

#[test]
fn a_seek_between_a_notes_edges_builds_and_counts_the_release_it_omits() {
    // ADR-0050 clause 5. The commonest seek there is: land between a compiled note's on and
    // off edges. The suffix then begins with a release whose note-on the new stream never
    // plays, and stamping refuses a list like that — so without the omission this seek could
    // not produce a schedule at all. An independent review found the builder refusing it.
    //
    // The falsifier is the build itself, and it is sharp: an earlier revision returned
    // `BeforeAnchor` for the note-on and `UnmatchedRelease` for the release, so *neither*
    // way of handing the list over worked. The count is what keeps the omission a named
    // transformation rather than a silent drop, which ADR-0001 clause 16 forbids.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    // One note, open across the destination.
    let crossing = admitted(&plan, &[note(&plan, 0, true), note(&plan, 16 * Q, false)]);
    let activation = control
        .plan_activation(&crossing, request(4 * Q, 8 * Q))
        .expect("a seek through a held note builds");
    assert_eq!(
        activation.omitted_releases(),
        1,
        "the release whose note-on precedes the anchor is omitted and counted"
    );
    assert_eq!(
        activation.events(),
        1,
        "ADR-0051 clause 5: the omission drops the note contract, not the gate write the plan \
         authored — a bare gate-down takes the release's place, so automation raising that gate \
         after the destination still has something able to lower it"
    );

    // A release the suffix can pair for itself is **not** omitted: the rule is about which
    // side of the anchor a release's own note-on falls on, not about releases in general.
    let inside = admitted(
        &plan,
        &[
            note(&plan, 0, true),
            note(&plan, 16 * Q, false),
            note(&plan, 20 * Q, true),
            note(&plan, 24 * Q, false),
        ],
    );
    let activation = control
        .plan_activation(&inside, request(4 * Q, 8 * Q))
        .expect("the seek builds");
    assert_eq!(activation.omitted_releases(), 1, "only the crossing one");
    assert_eq!(
        activation.events(),
        3,
        "the pair that lies wholly after the destination is placed untouched, and the crossing \
         release contributes its gate-down beside them rather than vanishing"
    );
    control
        .withdraw(activation)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_seek_between_a_notes_edges_does_not_reopen_the_gate() {
    // The commonest seek there is, and the one a repair broke. The suffix omits the crossing
    // release, and the pairing counter was decremented to do it — which erased the only
    // record that the note had been open at the anchor. The final pass then saw a depth of
    // zero. The defect it caused belongs to clause 7's catch-up, which is not in this slice —
    // but the counter itself is, and a seek through a held note must still end that note.
    //
    // The falsifier is audible: silence after the boundary, not full scale.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();

    // One note, open across the destination.
    let crossing = admitted(&plan, &[note(&plan, 0, true), note(&plan, 16 * Q, false)]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &crossing).expect("the stream prepares");

    let activation = control
        .plan_activation(&crossing, request(4 * Q, 8 * Q))
        .expect("a seek through a held note builds");
    assert_eq!(activation.omitted_releases(), 1);
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::with_capacity(TOTAL);
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        16 * Q as usize,
        64,
        &mut out,
    );

    let after = (4 * Q + Q) as usize;
    let loudest = out
        .get(after..)
        .expect("the render covers the boundary")
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    assert!(
        loudest < 0.01,
        "the seek re-opened the crossing note's gate with nothing left to release it: {loudest}"
    );
}

#[test]
fn a_locate_restores_the_pitch_the_last_note_before_it_carried() {
    // ADR-0051 clause 1 over `SOUND-INV-021`'s magnitudes. A target with a write before the
    // destination carries it, and since a note-on writes more than its gate, its **key** is
    // one of those writes. Without that, seeking past a note restores the frequency the
    // oscillator was *prepared* with — a value no event in the stream ever wrote.
    //
    // It is not audible through the note itself: ADR-0050 clause 5 cuts every crossing note's
    // gate at the boundary, so nothing this restores is sounding. It becomes audible the
    // moment anything else opens the gate, which is what this drives — automation raising the
    // gate at the destination, with no note behind it.
    //
    // The falsifier is the pair: two identical seeks differing only in the **key** of the note
    // that ended before the destination. If the catch-up restored the prepared frequency, both
    // would render the same pitch.
    let render_after_seek = |key: u8| -> Vec<f32> {
        let plan = common::admit(
            &gated_sine(8),
            common::profile(TOTAL as u64, ChannelLayout::Mono),
        );
        let (mut control, mut renderer) =
            StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
        let mut arbiter = arbiter();
        let quiet = admitted(&plan, &[]);
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &quiet)
            .expect("an empty stream prepares");

        let slot = plan
            .resolve_note(ENVELOPE)
            .expect("the envelope is playable");
        let gate = plan
            .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
            .expect("the envelope declares a gate parameter");
        let events = vec![
            // A note that begins and **ends** before the destination, so its pitch is the last
            // write the oscillator's frequency saw.
            PlanEvent::new(
                PlanPosition::new(0),
                CompiledPayload::NoteOn {
                    slot,
                    key: perty_engine::quantities::MidiNote::new(key).expect("a keyboard position"),
                    velocity: perty_engine::quantities::Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(2 * Q),
                CompiledPayload::NoteOff {
                    slot,
                    key: perty_engine::quantities::MidiNote::new(key).expect("a keyboard position"),
                },
            ),
            // And automation opening the gate at the destination, with no note contract behind
            // it — which is the one thing that can make the restored frequency audible.
            PlanEvent::new(
                PlanPosition::new(8 * Q),
                CompiledPayload::SetParameter {
                    slot: gate,
                    value: perty_engine::quantities::ParameterValue::ONE,
                },
            ),
        ];
        let stream = admitted(&plan, &events);

        let activation = control
            .plan_activation(&stream, request(4 * Q, 8 * Q))
            .expect("the seek builds");
        scheduler
            .offer(&mut renderer, activation)
            .expect("the offer is accepted");

        let mut out = Vec::new();
        drive(
            &mut scheduler,
            &mut renderer,
            &mut arbiter,
            32 * Q as usize,
            64,
            &mut out,
        );
        out
    };

    let low = render_after_seek(48);
    let high = render_after_seek(72);
    let crossings = |samples: &[f32]| {
        samples
            .windows(2)
            .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
            .count()
    };
    assert!(
        crossings(&low) > 0,
        "the automation has to open the gate at all, or neither render says anything"
    );
    assert_ne!(
        crossings(&low),
        crossings(&high),
        "two seeks past two different notes restored one pitch, so the catch-up carried the \
         prepared frequency rather than the last write before the destination"
    );
}

#[test]
fn shared_feedback_survives_voice_stealing_release_and_transport_relocation() {
    use perty_engine::latency::CompensationPolicy;
    const CLICK: NodeId = NodeId::new(90);
    const MEMORY: NodeId = NodeId::new(91);
    const SUM: NodeId = NodeId::new(92);
    const GAIN: NodeId = NodeId::new(93);
    let base = gated_constant_stealing(1);
    let mut builder = GraphIr::builder().declaring(perty_engine::ir::PlanDeclarations {
        compensation: CompensationPolicy::Decline,
        ..base.declarations().clone()
    });
    for node in base.nodes() {
        builder = builder.node(node.id(), node.kind(), node.scope());
    }
    for edge in base.edges() {
        if edge.to().0 != OUTPUT {
            builder = builder.connect(edge.from(), edge.to(), edge.domain());
        }
    }
    // The voice still runs and steals, but its audio is disconnected. Only shared
    // feedback reaches the output, making any accidental voice/reset ownership audible.
    for (id, kind) in [
        (
            CLICK,
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
        ),
        (MEMORY, IrNodeKind::FeedbackDelay),
        (SUM, IrNodeKind::Mix),
        (
            GAIN,
            IrNodeKind::Trim {
                level: Amplitude::new(0.5).expect("gain"),
            },
        ),
    ] {
        builder = builder.node(id, kind, ExecutionScope::Global);
    }
    for (from, to) in [
        (CLICK, SUM),
        (MEMORY, SUM),
        (SUM, GAIN),
        (GAIN, MEMORY),
        (SUM, OUTPUT),
    ] {
        builder = builder.connect(
            (from, PortId::FIRST),
            (to, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    let profile = common::profile(TOTAL as u64, ChannelLayout::Stereo);
    let plan = common::admit(&builder.build().expect("graph"), profile);
    let run = |intervene: bool, block: usize| {
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("open");
        let events = if intervene {
            vec![
                keyed(&plan, 0, 60, true),
                keyed(&plan, 83, 62, true),
                keyed(&plan, 151, 62, false),
            ]
        } else {
            vec![]
        };
        let stream = admitted(&plan, &events);
        let quiet = admitted(&plan, &[]);
        let mut scheduler =
            CompiledEventScheduler::prepare(&mut control, &stream).expect("schedule");
        if intervene {
            let activation = control
                .plan_activation(&quiet, request(209, 512))
                .expect("activation");
            scheduler.offer(&mut renderer, activation).expect("offer");
        }
        let mut arbiter = PublicationArbiter::prepare(&profile).expect("arbiter");
        let mut samples = vec![0.0; 2048];
        for chunk in samples.chunks_mut(block * 2) {
            let frames = chunk.len() / 2;
            scheduler
                .render(
                    &mut renderer,
                    &mut arbiter,
                    AudioBlockMut::new(chunk, frames, ChannelLayout::Stereo).expect("shape"),
                )
                .expect("render");
        }
        samples
    };
    let reference = run(false, 1024);
    assert!(reference[1024..].iter().any(|v| *v > 0.0));
    for block in [1024, 256, 64, 37] {
        assert_eq!(run(true, block), reference, "block {block}");
    }
}

#[test]
fn a_crossing_release_does_not_cut_another_voice_that_starts_after_the_seek() {
    let plan = common::admit(
        &gated_constant(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    assert_eq!(plan.voice_instances().get(), 2);
    let stream = admitted(
        &plan,
        &[
            keyed(&plan, 0, 60, true),
            keyed(&plan, 4 * Q, 64, true),
            keyed(&plan, 6 * Q, 60, false),
            keyed(&plan, 10 * Q, 64, false),
        ],
    );
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let quiet = admitted(&plan, &[]);
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &quiet).unwrap();
    let activation = control.plan_activation(&stream, request(0, 3 * Q)).unwrap();
    scheduler.offer(&mut renderer, activation).unwrap();
    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter(),
        12 * Q as usize,
        17,
        &mut out,
    );
    // C starts one quantum after the destination and releases seven later;
    // one additional quantum is the ordinary output latency. A never starts
    // here, so its original release must not lower C's separate instance gate.
    assert!(
        out[2 * Q as usize..8 * Q as usize]
            .iter()
            .all(|sample| *sample == 1.0)
    );
    assert!(out[8 * Q as usize..].iter().all(|sample| *sample == 0.0));
}

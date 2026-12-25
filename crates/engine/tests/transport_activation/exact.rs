//! Exact activation and crossing references.
use super::*;

#[test]
fn exact_activation_keeps_a_future_same_key_note_independent_of_a_crossing_release() {
    use perty_engine::schedule::exact::{
        AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
    };
    let plan = common::admit(
        &gated_constant(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = common::any_key();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let a = issuer.issue().unwrap();
    let b = issuer.issue().unwrap();
    let on = |time, note| {
        ExactPlanEvent::new(
            PlanPosition::new(time),
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
                note,
                articulation: perty_engine::articulation::PreparedVoiceArticulation::NONE,
            },
        )
    };
    let off = |time, note| {
        ExactPlanEvent::new(
            PlanPosition::new(time),
            ExactCompiledPayload::NoteOff { slot, key, note },
        )
    };
    let stream = AdmittedExactCompiledStream::admit(
        &plan,
        &issuer,
        &[on(0, a), on(4 * Q, b), off(6 * Q, a), off(10 * Q, b)],
    )
    .unwrap();
    for block in [1, 17, 64, 127, 256] {
        let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
        let mut scheduler =
            CompiledEventScheduler::prepare(&mut control, &admitted(&plan, &[])).unwrap();
        let activation = control
            .plan_exact_activation(&stream, request(0, 3 * Q))
            .unwrap();
        assert_eq!(activation.omitted_releases(), 1);
        scheduler.offer(&mut renderer, activation).unwrap();
        let mut out = Vec::new();
        drive(
            &mut scheduler,
            &mut renderer,
            &mut arbiter(),
            12 * Q as usize,
            block,
            &mut out,
        );
        for (index, sample) in out.iter().copied().enumerate() {
            let expected = if (2 * Q as usize..8 * Q as usize).contains(&index) {
                1.0
            } else {
                0.0
            };
            assert_eq!(sample, expected, "block={block}, frame={index}");
        }
        control.adopted(scheduler.collect().unwrap()).unwrap();
        let next = control
            .plan_exact_activation(&stream, request(12 * Q, 3 * Q))
            .unwrap();
        control.withdraw(next).unwrap();
    }
}

#[test]
fn exact_activation_omits_only_the_crossing_references_expression_and_bend() {
    use perty_engine::{
        controller::NoteExpression,
        quantities::Cents,
        schedule::exact::{
            AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
        },
    };
    let plan = common::admit(
        &gated_constant(2),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = common::any_key();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let a = issuer.issue().unwrap();
    let b = issuer.issue().unwrap();
    let event = |time, payload| ExactPlanEvent::new(PlanPosition::new(time), payload);
    let mut events = vec![
        event(
            0,
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                note: a,
                velocity: Velocity::FULL,
                articulation: perty_engine::articulation::PreparedVoiceArticulation::NONE,
            },
        ),
        event(
            4 * Q,
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                note: b,
                velocity: Velocity::FULL,
                articulation: perty_engine::articulation::PreparedVoiceArticulation::NONE,
            },
        ),
    ];
    for note in [a, b] {
        events.push(event(
            5 * Q,
            ExactCompiledPayload::Expression {
                slot,
                key,
                note,
                expression: NoteExpression::Pressure(NormalizedValue::new(0.75).unwrap()),
            },
        ));
        events.push(event(
            5 * Q,
            ExactCompiledPayload::Bend {
                slot,
                key,
                note,
                cents: Cents::new(50.0).unwrap(),
            },
        ));
    }
    events.push(event(
        6 * Q,
        ExactCompiledPayload::NoteOff { slot, key, note: a },
    ));
    events.push(event(
        10 * Q,
        ExactCompiledPayload::NoteOff { slot, key, note: b },
    ));
    let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &admitted(&plan, &[])).unwrap();
    let activation = control
        .plan_exact_activation(&stream, request(0, 3 * Q))
        .unwrap();
    assert_eq!(activation.omitted_releases(), 1);
    assert_eq!(
        activation.omitted_expressions(),
        2,
        "only A's pressure and bend belong to history"
    );
    assert_eq!(
        activation.events(),
        5,
        "B keeps both updates beside its on/off and A's scoped gate"
    );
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
    assert!(
        samples[2 * Q as usize..8 * Q as usize]
            .iter()
            .all(|sample| *sample == 1.0)
    );
    assert_eq!(renderer.diagnostics().orphan_note_events(), 0);
    control.adopted(scheduler.collect().unwrap()).unwrap();
}

#[test]
fn exact_crossing_expansion_admits_the_final_share_and_refuses_one_over_without_a_candidate() {
    use perty_engine::{
        ir::parameters::ENVELOPE_GATE,
        quantities::ParameterValue,
        schedule::exact::{
            AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
        },
    };
    let plan = common::admit(
        &gated_constant(6),
        common::profile(TOTAL as u64, ChannelLayout::Mono),
    );
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let gate = plan.resolve_parameter(ENVELOPE, ENVELOPE_GATE).unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let notes: Vec<_> = (0..6).map(|_| issuer.issue().unwrap()).collect();
    let edge = |time, index: usize, on| {
        let key = MidiNote::new(60 + u8::try_from(index).unwrap()).unwrap();
        ExactPlanEvent::new(
            PlanPosition::new(time),
            if on {
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note: notes[index],
                    velocity: Velocity::FULL,
                    articulation: perty_engine::articulation::PreparedVoiceArticulation::NONE,
                }
            } else {
                ExactCompiledPayload::NoteOff {
                    slot,
                    key,
                    note: notes[index],
                }
            },
        )
    };
    let build = |controls| {
        let mut events = vec![edge(0, 0, true)];
        for index in 1..6 {
            events.push(edge(4 * Q, index, true));
        }
        for index in [1, 3, 5] {
            events.push(edge(5 * Q, index, false));
        }
        events.push(edge(6 * Q, 0, false));
        for _ in 0..controls {
            events.push(ExactPlanEvent::new(
                PlanPosition::new(6 * Q),
                ExactCompiledPayload::SetParameter {
                    slot: gate,
                    value: ParameterValue::ONE,
                },
            ));
        }
        for index in [2, 4] {
            events.push(edge(8 * Q, index, false));
        }
        AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap()
    };
    let share = plan.compiled_event_share().get();
    // Suffix allocation holds rows1/3 and frees0/2/4/5, so the crossing
    // release expands into three spans, two more events than source admission saw.
    let over = build(share - 2);
    let exact = build(share - 3);
    let (mut control, _renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let _scheduler = CompiledEventScheduler::prepare(&mut control, &admitted(&plan, &[])).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            control.plan_exact_activation(&over, request(0, 3 * Q)),
            Err(ActivationBuildError::CrossingGateShare {
                source: AdmissionError::WindowOverShare { requested, share: admitted, .. }
            }) if requested.get() == share + 1 && admitted.get() == share
        ));
        assert_eq!(control.outstanding_candidates(), 0);
    }
    let candidate = control
        .plan_exact_activation(&exact, request(0, 3 * Q))
        .unwrap();
    assert_eq!(
        candidate.sequence(),
        ActivationSequence::INITIAL.next().unwrap()
    );
    control.withdraw(candidate).unwrap();
    assert_eq!(control.outstanding_candidates(), 0);
}

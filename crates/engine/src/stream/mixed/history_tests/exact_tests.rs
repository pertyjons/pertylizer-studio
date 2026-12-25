//! Exact compiled occurrence custody on the existing mixed runtime.
use super::*;
use crate::{
    host::mixed_targets::MixedTargetError,
    schedule::exact::{
        AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
    },
};
fn plan(compiled_first: bool) -> CompiledPlan {
    let compiled = NoteProducerDeclaration {
        compiled: true,
        simultaneous_notes: HeldNoteCount::measured(2),
        simultaneous_holds: EventCount::NONE,
    };
    let live = NoteProducerDeclaration {
        compiled: false,
        simultaneous_notes: HeldNoteCount::measured(2),
        simultaneous_holds: EventCount::measured(2),
    };
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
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
            (AMPLIFIER, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(PlanDeclarations {
            note_producers: if compiled_first {
                vec![compiled, live]
            } else {
                vec![live, compiled]
            },
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    compile(&ir, &RenderConfig::new(mixed_profile()))
        .into_plan()
        .unwrap()
}
fn source(plan: &CompiledPlan, reverse_labels: bool) -> AdmittedExactCompiledStream {
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let one = issuer.issue().unwrap();
    let two = issuer.issue().unwrap();
    let (a, b) = if reverse_labels {
        (two, one)
    } else {
        (one, two)
    };
    let key = key(60);
    AdmittedExactCompiledStream::admit(
        plan,
        &issuer,
        &[
            ExactPlanEvent::new(
                PlanPosition::ZERO,
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note: a,
                    velocity: Velocity::new(0.25).unwrap(),
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(160),
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note: b,
                    velocity: Velocity::new(0.75).unwrap(),
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(224),
                ExactCompiledPayload::NoteOff { slot, key, note: a },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(320),
                ExactCompiledPayload::NoteOff { slot, key, note: b },
            ),
        ],
    )
    .unwrap()
}
fn prepared(compiled_first: bool, reverse_labels: bool) -> MixedJoinedPrepared {
    let plan = plan(compiled_first);
    let stream = source(&plan, reverse_labels);
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let binding = MixedTargetAdmission::admit_exact(plan, stream, slot).unwrap();
    MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap()
}
#[test]
fn exact_initial_tokens_keep_same_key_crossing_lifetimes_and_source_custody() {
    for reverse in [false, true] {
        let prepared = prepared(true, reverse);
        let payloads: Vec<_> = prepared
            .events
            .iter()
            .map(|event| event.payload())
            .collect();
        assert!(matches!(
            payloads.as_slice(),
            [
                MixedCompiledPayload::On {
                    token: MixedNoteToken(0),
                    ..
                },
                MixedCompiledPayload::On {
                    token: MixedNoteToken(1),
                    ..
                },
                MixedCompiledPayload::Off(MixedNoteToken(0)),
                MixedCompiledPayload::Off(MixedNoteToken(1))
            ]
        ));
        assert!(prepared.owner.audio.compiled_minter.untouched_for_test());
        assert!(matches!(
            prepared.owner.control.stream(),
            MixedCompiledInput::Exact(_)
        ));
    }
}
#[test]
fn exact_seek_keeps_future_same_key_occurrence_and_live_audio_in_both_partitions() {
    for compiled_first in [false, true] {
        for reverse in [false, true] {
            for partition in [1, 17, 64, 127, 256] {
                let prepared = prepared(compiled_first, reverse);
                let history = prepared
                    .prepare_history(SampleTime::new(64), PlanPosition::new(96))
                    .unwrap();
                let suffix = prepared.prepare_suffix(history).unwrap();
                assert_eq!(suffix.omitted_release_count(), EventCount::measured(1));
                let candidate = prepared.stamp_suffix(suffix).unwrap();
                let (control, mut audio) =
                    prepared.arm_one_shot(candidate, &mixed_profile()).unwrap();
                let live = audio
                    .arm_test_live_on(SampleTime::ZERO, key(60), Velocity::new(0.5).unwrap())
                    .unwrap();
                let mut samples = [9.0; 512];
                for chunk in samples.chunks_mut(partition) {
                    let frames = chunk.len();
                    assert_eq!(
                        crate::tests::render_allocation::count_allocs(|| audio
                            .render_private(
                                AudioBlockMut::new(chunk, frames, ChannelLayout::Mono).unwrap()
                            )
                            .unwrap()),
                        0
                    );
                }
                for (frame, sample) in samples.iter().copied().enumerate() {
                    let expected = if frame < 64 {
                        0.0
                    } else {
                        let engine = frame - 64;
                        0.5 + if engine < 64 { 0.25 } else { 0.0 }
                            + if (128..288).contains(&engine) {
                                0.75
                            } else {
                                0.0
                            }
                    };
                    assert_eq!(
                        sample, expected,
                        "compiled_first={compiled_first}, reverse={reverse}, partition={partition}, frame={frame}"
                    );
                }
                assert_eq!(audio.audio.live_minter.resolve(live), Resolution::Live);
                assert_eq!(audio.audio.renderer.diagnostics().orphan_note_events(), 0);
                let MixedCollection::Resumed {
                    control,
                    audio,
                    retired,
                    offer,
                } = control.collect(audio).unwrap()
                else {
                    panic!("exact mixed owner must resume");
                };
                drop((control, audio, retired, offer));
            }
        }
    }
}
#[test]
fn exact_recovery_preserves_the_input_family_and_rejects_unowned_writers() {
    let original_plan = plan(true);
    let slot = original_plan.resolve_note(ENVELOPE).unwrap();
    let stream = source(&original_plan, false);
    let expected = stream.clone();
    let foreign = plan(true);
    let foreign_slot = foreign.resolve_note(ENVELOPE).unwrap();
    let failure = MixedTargetAdmission::admit_exact(foreign, stream, foreign_slot).unwrap_err();
    assert_eq!(failure.reason(), MixedTargetError::ForeignPlan);
    let (_foreign, recovered, returned_slot) = failure.into_inputs();
    assert_eq!(returned_slot, foreign_slot);
    assert_eq!(recovered, MixedCompiledInput::Exact(expected.clone()));
    let MixedCompiledInput::Exact(recovered) = recovered else {
        panic!("exact input must not become keyed");
    };
    assert!(MixedTargetAdmission::admit_exact(original_plan.clone(), recovered, slot).is_ok());
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let _unused = issuer.issue().unwrap();
    let gate = original_plan
        .resolve_parameter(ENVELOPE, parameters::ENVELOPE_GATE)
        .unwrap();
    let writers = AdmittedExactCompiledStream::admit(
        &original_plan,
        &issuer,
        &[ExactPlanEvent::new(
            PlanPosition::ZERO,
            ExactCompiledPayload::SetParameter {
                slot: gate,
                value: ParameterValue::ZERO,
            },
        )],
    )
    .unwrap();
    let failure = MixedTargetAdmission::admit_exact(original_plan, writers, slot).unwrap_err();
    assert_eq!(
        failure.reason(),
        MixedTargetError::UnsupportedCompiledWriter { event_index: 0 }
    );
}
#[test]
fn same_key_exact_updates_are_classified_by_their_own_reference() {
    let plan = plan(true);
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let a = issuer.issue().unwrap();
    let b = issuer.issue().unwrap();
    let key = key(60);
    let mut events = vec![
        ExactPlanEvent::new(
            PlanPosition::ZERO,
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                note: a,
                velocity: Velocity::FULL,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        ),
        ExactPlanEvent::new(
            PlanPosition::new(160),
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                note: b,
                velocity: Velocity::FULL,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        ),
    ];
    for note in [a, b] {
        events.push(ExactPlanEvent::new(
            PlanPosition::new(192),
            ExactCompiledPayload::Expression {
                slot,
                key,
                note,
                expression: crate::controller::NoteExpression::Pressure(
                    NormalizedValue::new(0.5).unwrap(),
                ),
            },
        ));
        events.push(ExactPlanEvent::new(
            PlanPosition::new(192),
            ExactCompiledPayload::Bend {
                slot,
                key,
                note,
                cents: Cents::new(30.0).unwrap(),
            },
        ));
    }
    events.push(ExactPlanEvent::new(
        PlanPosition::new(224),
        ExactCompiledPayload::NoteOff { slot, key, note: a },
    ));
    events.push(ExactPlanEvent::new(
        PlanPosition::new(320),
        ExactCompiledPayload::NoteOff { slot, key, note: b },
    ));
    let source = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
    let binding = MixedTargetAdmission::admit_exact(plan, source, slot).unwrap();
    let prepared = MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap();
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(96))
        .unwrap();
    let suffix = prepared.prepare_suffix(history).unwrap();
    assert_eq!(suffix.omitted_expression_count(), EventCount::measured(2));
    assert_eq!(suffix.included_event_count(), EventCount::measured(4));
    let candidate = prepared.stamp_suffix(suffix).unwrap();
    assert!(candidate.events.iter().any(|event| matches!(
        event.payload(),
        MixedCompiledPayload::Expression(MixedNoteToken(0), _)
    )));
    assert!(candidate.events.iter().any(|event| matches!(
        event.payload(),
        MixedCompiledPayload::Bend(MixedNoteToken(0), _)
    )));
}
#[cfg(feature = "mixed-transfer-rehearsal")]
#[test]
fn exact_source_metadata_uses_its_actual_event_size_without_a_second_vector() {
    let plan = plan(true);
    let exact = source(&plan, false);
    let exact_bytes = exact.owned_heap_bytes().unwrap();
    assert_eq!(
        exact_bytes.get(),
        u64::try_from(std::mem::size_of_val(exact.events())).unwrap()
    );
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let keyed = AdmittedCompiledStream::admit(
        &plan,
        &[
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(160),
                CompiledPayload::NoteOn {
                    slot,
                    key: key(64),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(224),
                CompiledPayload::NoteOff { slot, key: key(60) },
            ),
            PlanEvent::new(
                PlanPosition::new(320),
                CompiledPayload::NoteOff { slot, key: key(64) },
            ),
        ],
    )
    .unwrap();
    let keyed_bytes = keyed.owned_heap_bytes().unwrap();
    let keyed = MixedTargetAdmission::admit(plan.clone(), keyed, slot).unwrap();
    let exact = MixedTargetAdmission::admit_exact(plan, exact, slot).unwrap();
    assert_eq!(
        exact.owned_heap_bytes().unwrap().get() - keyed.owned_heap_bytes().unwrap().get(),
        exact_bytes.get() - keyed_bytes.get()
    );
}

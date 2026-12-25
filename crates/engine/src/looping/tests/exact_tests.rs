//! Exact occurrence pairing survives template normalization and runtime reminting.
use super::*;
use crate::plan::CompiledPlan;
use crate::schedule::exact::{
    AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
};

fn fixture() -> (CompiledPlan, AdmittedExactCompiledStream, HostProfile) {
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .unwrap();
    let graph = gated_constant_declaring(crate::ir::PlanDeclarations {
        note_producers: vec![crate::ir::NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(8),
            simultaneous_holds: EventCount::NONE,
        }],
        ..crate::ir::PlanDeclarations::default()
    });
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = MidiNote::new(60).unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    // Deliberately different transient ordinals from the transport fixtures.
    for _ in 0..7 {
        let _unused = issuer.issue().unwrap();
    }
    let a = issuer.issue().unwrap();
    let b = issuer.issue().unwrap();
    let events = [
        ExactPlanEvent::new(
            PlanPosition::new(3),
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                note: a,
                velocity: Velocity::new(0.25).unwrap(),
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        ),
        ExactPlanEvent::new(
            PlanPosition::new(50),
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                note: b,
                velocity: Velocity::new(0.75).unwrap(),
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        ),
        ExactPlanEvent::new(
            PlanPosition::new(70),
            ExactCompiledPayload::NoteOff { slot, key, note: a },
        ),
        ExactPlanEvent::new(
            PlanPosition::new(100),
            ExactCompiledPayload::NoteOff { slot, key, note: b },
        ),
    ];
    let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
    (plan, stream, profile)
}
fn settings(start: u64, entry: u64, budget: PreparedBytes) -> LoopSettings {
    LoopSettings::new(
        LoopInterval::new(PlanPosition::new(start), PlanPosition::new(127)).unwrap(),
        PlanPosition::new(entry),
        budget,
    )
    .unwrap()
}
fn render_no_alloc(owner: &mut CompiledLoopStream, samples: &mut [f32]) {
    let count = samples.len();
    let mut result = Ok(());
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            result = owner.render(AudioBlockMut::new(samples, count, ChannelLayout::Mono).unwrap());
        }),
        0
    );
    result.unwrap();
}

#[test]
fn same_key_unequal_velocities_pair_exactly_in_entry_and_repeating_passes() {
    let (plan, stream, profile) = fixture();
    let original = stream.clone();
    for partition in [1, 17, 64, 127, 256, 512] {
        let mut owner = CompiledLoopStream::prepare_exact(
            plan.clone(),
            stream.clone(),
            profile,
            settings(0, 40, PreparedBytes::limit(1_000_000).unwrap()),
        )
        .unwrap();
        let mut samples = [9.0; 2112];
        for chunk in samples.chunks_mut(partition) {
            render_no_alloc(&mut owner, chunk);
        }
        for (frame, sample) in samples.iter().copied().enumerate() {
            let expected = if frame < 64 {
                0.0
            } else {
                let elapsed = frame - 64;
                if elapsed < 87 {
                    if (10..60).contains(&elapsed) {
                        0.75
                    } else {
                        0.0
                    }
                } else {
                    let position = (elapsed - 87) % 127;
                    (if (3..70).contains(&position) {
                        0.25
                    } else {
                        0.0
                    }) + if (50..100).contains(&position) {
                        0.75
                    } else {
                        0.0
                    }
                }
            };
            assert_eq!(sample, expected, "partition={partition}, frame={frame}");
        }
        assert_eq!(owner.renderer.diagnostics().orphan_note_events(), 0);
        assert_eq!(owner.fault(), None);
    }
    assert_eq!(stream, original);
}

#[test]
fn same_key_crossing_release_follows_current_indices_after_generation_retirement() {
    let (plan, stream, profile) = fixture();
    let mut owner = CompiledLoopStream::prepare_exact(
        plan,
        stream,
        profile,
        settings(40, 40, PreparedBytes::limit(1_000_000).unwrap()),
    )
    .unwrap();
    owner.source.control.minter_mut().generation_ceiling = 0;
    let mut samples = [9.0; 412];
    let mut indices = std::collections::BTreeSet::new();
    for chunk in samples.chunks_mut(17) {
        render_no_alloc(&mut owner, chunk);
        for identity in owner.source.tokens.iter().flatten() {
            indices.insert(identity.index());
        }
    }
    assert!(indices.len() >= 3, "actual physical indices must change");
    assert!(owner.source.control.minter_mut().retired() >= 3);
    for (frame, sample) in samples.iter().copied().enumerate() {
        let expected = if frame >= 64 && (10..60).contains(&((frame - 64) % 87)) {
            0.75
        } else {
            0.0
        };
        assert_eq!(sample, expected, "frame={frame}");
    }
    assert_eq!(owner.renderer.diagnostics().orphan_note_events(), 0);
}

#[test]
fn exact_prefix_and_storage_refusals_preserve_the_full_source() {
    let (plan, stream, profile) = fixture();
    let original = stream.clone();
    let prefix = stream.clone().prefix_before(PlanPosition::new(80));
    assert_eq!(prefix.plan(), stream.plan());
    assert_eq!(prefix.issuer(), stream.issuer());
    assert_eq!(prefix.events(), &stream.events()[..3]);
    let build = |budget| {
        CompiledLoopStream::prepare_exact(
            plan.clone(),
            stream.clone(),
            profile,
            settings(40, 40, budget),
        )
    };
    let required = match build(PreparedBytes::NONE) {
        Err(LoopPrepareError::Storage { required, .. }) => required,
        _ => panic!("exact templates, held identities and scratch require retained storage"),
    };
    assert!(matches!(
        build(PreparedBytes::measured(required.get() - 1)),
        Err(LoopPrepareError::Storage { .. })
    ));
    let mut owner = build(required).unwrap();
    assert_eq!(owner.storage_bytes(), required);
    let mut samples = [9.0; 512];
    render_no_alloc(&mut owner, &mut samples);
    assert!(samples.contains(&0.75));
    assert_eq!(stream, original);
    let other_profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap();
    assert!(matches!(
        CompiledLoopStream::prepare_exact(
            plan,
            stream.clone(),
            other_profile,
            settings(40, 40, required)
        ),
        Err(LoopPrepareError::Profile)
    ));
    assert_eq!(stream, original);
}

#[test]
fn logical_exact_crossing_charges_the_worst_case_spans_at_the_loop_share_boundary() {
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .unwrap();
    let graph = gated_constant_declaring(crate::ir::PlanDeclarations {
        note_producers: vec![crate::ir::NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(6),
            simultaneous_holds: EventCount::NONE,
        }],
        ..crate::ir::PlanDeclarations::default()
    });
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let gate = plan
        .resolve_parameter(ENVELOPE, crate::ir::parameters::ENVELOPE_GATE)
        .unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let notes: Vec<_> = (0..6).map(|_| issuer.issue().unwrap()).collect();
    let edge = |at, index: usize, on| {
        let key = MidiNote::new(60 + u8::try_from(index).unwrap()).unwrap();
        ExactPlanEvent::new(
            PlanPosition::new(at),
            if on {
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note: notes[index],
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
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
    let share = plan.compiled_event_share().get();
    for (controls, accepts) in [(share - 3, true), (share - 2, false)] {
        let mut events = vec![edge(0, 0, true)];
        for index in 1..6 {
            events.push(edge(256, index, true));
        }
        for index in [1, 3, 5] {
            events.push(edge(320, index, false));
        }
        events.push(edge(384, 0, false));
        for _ in 0..controls {
            events.push(ExactPlanEvent::new(
                PlanPosition::new(384),
                ExactCompiledPayload::SetParameter {
                    slot: gate,
                    value: crate::quantities::ParameterValue::ONE,
                },
            ));
        }
        for index in [2, 4] {
            events.push(edge(512, index, false));
        }
        let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
        let settings = LoopSettings::new(
            LoopInterval::new(PlanPosition::new(192), PlanPosition::new(576)).unwrap(),
            PlanPosition::new(192),
            PreparedBytes::limit(1_000_000).unwrap(),
        )
        .unwrap();
        let result = CompiledLoopStream::prepare_exact(plan.clone(), stream, profile, settings);
        assert_eq!(result.is_ok(), accepts, "controls={controls}");
        if let Err(error) = result {
            assert!(
                matches!(error, LoopPrepareError::Admission {
                class: crate::publish::ProducerClass::Compiled,
                source: crate::admit::AdmissionError::LoopWindowOverShare { requested, share: admitted, .. },
            } if requested.get() == share + 1 && admitted.get() == share),
                "{error:?}"
            );
        }
    }
}

#[test]
fn exact_loop_reissues_the_stolen_lane_and_cuts_a_fade_at_wrap() {
    let (_, _, profile) = fixture();
    let graph = gated_constant_declaring(crate::ir::PlanDeclarations {
        stealing: crate::ir::StealingPolicy::Oldest {
            fade: FrameCount::new(32),
        },
        note_producers: vec![crate::ir::NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        }],
        ..crate::ir::PlanDeclarations::default()
    });
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let note = issuer.issue().unwrap();
    let second = issuer.issue().unwrap();
    let third = issuer.issue().unwrap();
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = MidiNote::new(60).unwrap();
    let stream = AdmittedExactCompiledStream::admit(
        &plan,
        &issuer,
        &[
            ExactPlanEvent::new(
                PlanPosition::new(3),
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note,
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(24),
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note: second,
                    velocity: Velocity::new(0.5).unwrap(),
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(70),
                ExactCompiledPayload::NoteOff { slot, key, note },
            ),
            ExactPlanEvent::new(
                PlanPosition::new(110),
                ExactCompiledPayload::NoteOn {
                    slot,
                    key,
                    note: third,
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
        ],
    )
    .unwrap();
    for partition in [17, 64, 512] {
        let mut owner = CompiledLoopStream::prepare_exact(
            plan.clone(),
            stream.clone(),
            profile,
            settings(0, 0, PreparedBytes::limit(1_000_000).unwrap()),
        )
        .unwrap();
        let mut samples = [0.0; 1024];
        for chunk in samples.chunks_mut(partition) {
            render_no_alloc(&mut owner, chunk);
        }
        for pass in 0..7 {
            let frame = 64 + 127 * pass;
            assert_eq!(samples[frame], 0.0);
            assert_eq!(samples[frame + 10], 1.0);
            assert!(samples[frame + 40] < samples[frame + 30]);
            assert_eq!(samples[frame + 80], 0.5);
            assert!(samples[frame + 125] < samples[frame + 115]);
        }
        assert_eq!(owner.renderer.diagnostics().orphan_note_events(), 0);
    }
}

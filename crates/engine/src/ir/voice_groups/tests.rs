use super::*;
use crate::{
    compile::{RenderConfig, compile},
    diagnostics::CompileError,
    ir::{IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId, SignalDomain},
    logical::ProjectNamespace,
    profile::{HostProfile, RenderLimits, VoiceLimits},
    quantities::{Amplitude, ChannelLayout, EventCount, SampleRate},
    report::{Fit, ResourceAmount, ResourceField},
    time::FrameCount,
};
fn instrument(ordinal: u64) -> LogicalInstrumentIdentity {
    LogicalInstrumentIdentity::new(ProjectNamespace::from_bytes([23; 16]), ordinal).unwrap()
}
fn declarations(first: u32, second: u32) -> PlanDeclarations {
    let group = |id, voices| VoiceGroup::new(instrument(id), VoiceCount::measured(voices)).unwrap();
    let grant = |id, notes| {
        VoiceGroupGrant::new(
            instrument(id),
            ProducerId::new(0),
            HeldNoteCount::measured(notes),
        )
        .unwrap()
    };
    PlanDeclarations {
        voice_groups: vec![group(1, first), group(2, second)],
        voice_group_grants: vec![grant(1, first), grant(2, second)],
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(first + second),
            simultaneous_holds: EventCount::NONE,
        }],
        voices_per_instrument: VoiceCount::measured(first.max(second)),
        held_notes: HeldNoteCount::measured(first + second),
        ..PlanDeclarations::default()
    }
}
fn graph(declarations: PlanDeclarations) -> GraphIr {
    GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::InstrumentVoice(instrument(1)),
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::InstrumentVoice(instrument(2)),
        )
        .node(NodeId::new(3), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(declarations)
        .build()
        .unwrap()
}
fn profile(minimum: u32, maximum: u32) -> HostProfile {
    let base = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let limits = base.limits();
    let voices = limits.voices();
    let voices = VoiceLimits::new(
        VoiceCount::measured(minimum),
        VoiceCount::measured(maximum),
        voices.max_active_voices(),
        voices.max_held_notes(),
        voices.retirement_crossfade(),
    )
    .unwrap();
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        voices,
        limits.events(),
        limits.observation(),
        limits.mixing(),
        limits.memory(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .unwrap();
    HostProfile::new(base.capabilities(), limits).unwrap()
}
#[test]
fn zero_group_and_grant_refuse_before_allocating_or_entering_an_ir() {
    let count = crate::tests::render_allocation::count_allocs(|| {
        assert_eq!(
            VoiceGroup::new(instrument(1), VoiceCount::NONE),
            Err(VoiceGroupError::ZeroMaximum {
                instrument: instrument(1)
            })
        );
        assert_eq!(
            VoiceGroupGrant::new(instrument(1), ProducerId::new(0), HeldNoteCount::NONE),
            Err(VoiceGroupError::ZeroGrant {
                instrument: instrument(1),
                producer: ProducerId::new(0)
            })
        );
        assert!(
            VoiceGroupStorageQuote::for_shape(
                IrStorageEntries::new(usize::MAX),
                IrStorageEntries::new(1)
            )
            .is_err()
        );
    });
    assert_eq!(count, 0);
}
#[test]
fn profile_minimum_is_checked_for_each_group_and_refusal_names_the_real_instrument() {
    for reverse in [false, true] {
        let mut declarations = declarations(8, 2);
        if reverse {
            declarations.voice_groups.reverse();
            declarations.voice_group_grants.reverse();
        }
        let ir = graph(declarations);
        let outcome = compile(&ir, &RenderConfig::new(profile(4, 16)));
        let row = outcome
            .report()
            .row(ResourceField::VoicesPerInstrument)
            .unwrap();
        assert_eq!(
            row.requested(),
            ResourceAmount::Voices(VoiceCount::measured(2))
        );
        assert_eq!(row.contributor(), IrObject::Instrument(instrument(2)));
        assert_eq!(row.fit(), Fit::Exceeds);
        assert!(matches!(
            outcome.into_plan(),
            Err(CompileError::LimitExceeded {
                field: ResourceField::VoicesPerInstrument,
                ..
            })
        ));
    }
}
#[test]
fn grouped_live_only_and_mixed_sources_remain_explicitly_unavailable() {
    let mut live = declarations(1, 1);
    live.note_producers[0].compiled = false;
    live.note_producers[0].simultaneous_holds = EventCount::measured(2);
    let mut mixed = declarations(1, 1);
    mixed.note_producers[0].simultaneous_notes = HeldNoteCount::measured(1);
    mixed.note_producers.push(NoteProducerDeclaration {
        compiled: false,
        simultaneous_notes: HeldNoteCount::measured(1),
        simultaneous_holds: EventCount::measured(1),
    });
    mixed.voice_group_grants[1] = VoiceGroupGrant::new(
        instrument(2),
        ProducerId::new(1),
        HeldNoteCount::measured(1),
    )
    .unwrap();
    for declarations in [live, mixed] {
        assert!(matches!(
            compile(&graph(declarations), &RenderConfig::new(profile(1, 2))).into_plan(),
            Err(CompileError::VoiceGroupExecutionUnavailable)
        ));
    }
}

#[test]
fn exclusive_compiled_groups_admit_at_the_exact_instrument_limit() {
    for (first, second) in [(4, 8), (8, 4)] {
        let ir = graph(declarations(first, second));
        let outcome = compile(&ir, &RenderConfig::new(profile(4, 8)));
        let row = outcome
            .report()
            .row(ResourceField::VoicesPerInstrument)
            .unwrap();
        assert_eq!(row.fit(), Fit::Within);
        assert_eq!(
            row.requested(),
            ResourceAmount::Voices(VoiceCount::measured(8))
        );
        let plan = outcome.into_plan().unwrap();
        assert!(plan.has_voice_group_policy());
        assert_eq!(plan.voice_group_grants().len(), 2);
        assert_eq!(plan.note_producer_ranges().len(), 1);
    }
    let outcome = compile(
        &graph(declarations(9, 4)),
        &RenderConfig::new(profile(4, 8)),
    );
    assert_eq!(
        outcome
            .report()
            .row(ResourceField::VoicesPerInstrument)
            .unwrap()
            .requested(),
        ResourceAmount::Voices(VoiceCount::measured(9))
    );
    assert_eq!(
        outcome
            .report()
            .row(ResourceField::VoicesPerInstrument)
            .unwrap()
            .contributor(),
        IrObject::Instrument(instrument(1))
    );
    assert!(matches!(
        outcome.into_plan(),
        Err(CompileError::LimitExceeded {
            field: ResourceField::VoicesPerInstrument,
            ..
        })
    ));
}
#[test]
fn malformed_groups_and_producer_partitions_never_validate() {
    for case in 0..8 {
        let mut d = declarations(8, 2);
        let expected = match case {
            0 => {
                d.voice_groups.push(d.voice_groups[0]);
                VoiceGroupError::DuplicateGroup {
                    instrument: instrument(1),
                }
            }
            1 => {
                d.voice_groups[0] =
                    VoiceGroup::new(instrument(3), VoiceCount::measured(8)).unwrap();
                VoiceGroupError::ForeignGroup {
                    instrument: instrument(3),
                }
            }
            2 => {
                assert_eq!(d.voice_groups.remove(0).instrument(), instrument(1));
                VoiceGroupError::MissingGroup {
                    node: NodeId::new(1),
                }
            }
            3 => {
                d.voice_group_grants.push(d.voice_group_grants[0]);
                VoiceGroupError::DuplicateGrant {
                    instrument: instrument(1),
                    producer: ProducerId::new(0),
                }
            }
            4 => {
                d.voice_group_grants[0] = VoiceGroupGrant::new(
                    instrument(1),
                    ProducerId::new(1),
                    HeldNoteCount::measured(8),
                )
                .unwrap();
                VoiceGroupError::ForeignGrant {
                    instrument: instrument(1),
                    producer: ProducerId::new(1),
                }
            }
            5 => {
                d.voice_group_grants[1] = VoiceGroupGrant::new(
                    instrument(2),
                    ProducerId::new(0),
                    HeldNoteCount::measured(3),
                )
                .unwrap();
                VoiceGroupError::GroupCapacity {
                    instrument: instrument(2),
                }
            }
            6 => {
                d.note_producers[0].simultaneous_notes = HeldNoteCount::measured(11);
                VoiceGroupError::ProducerCapacity {
                    producer: ProducerId::new(0),
                }
            }
            _ => {
                d.voices_per_instrument = VoiceCount::measured(7);
                VoiceGroupError::MaximumMismatch {
                    declared: VoiceCount::measured(7),
                    maximum: VoiceCount::measured(8),
                }
            }
        };
        let ir = graph(d);
        let mut observed = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| observed = Some(validate(&ir))),
            0
        );
        assert_eq!(observed.unwrap(), Err(expected));
    }
}

#[test]
fn compiled_and_live_grants_partition_one_group_instead_of_each_claiming_its_maximum() {
    let mut d = declarations(8, 2);
    d.note_producers[0].simultaneous_notes = HeldNoteCount::measured(6);
    d.note_producers.push(NoteProducerDeclaration {
        compiled: false,
        simultaneous_notes: HeldNoteCount::measured(4),
        simultaneous_holds: EventCount::measured(4),
    });
    d.voice_group_grants = vec![
        VoiceGroupGrant::new(
            instrument(1),
            ProducerId::new(0),
            HeldNoteCount::measured(6),
        )
        .unwrap(),
        VoiceGroupGrant::new(
            instrument(1),
            ProducerId::new(1),
            HeldNoteCount::measured(2),
        )
        .unwrap(),
        VoiceGroupGrant::new(
            instrument(2),
            ProducerId::new(1),
            HeldNoteCount::measured(2),
        )
        .unwrap(),
    ];
    assert_eq!(validate(&graph(d.clone())), Ok(()));
    d.voice_group_grants[1] = VoiceGroupGrant::new(
        instrument(1),
        ProducerId::new(1),
        HeldNoteCount::measured(3),
    )
    .unwrap();
    d.note_producers[1].simultaneous_notes = HeldNoteCount::measured(5);
    d.held_notes = HeldNoteCount::measured(11);
    assert_eq!(
        validate(&graph(d)),
        Err(VoiceGroupError::GroupCapacity {
            instrument: instrument(1)
        })
    );
}

#[test]
fn declaration_quote_covers_actual_reserved_array_construction_and_retention() {
    for (group_count, grant_count) in [(0, 0), (1, 1), (2, 3), (17, 29)] {
        let quote = VoiceGroupStorageQuote::for_shape(
            IrStorageEntries::new(group_count),
            IrStorageEntries::new(grant_count),
        )
        .unwrap();
        let (mut groups, mut grants) = (Vec::new(), Vec::new());
        let info = crate::tests::render_allocation::measure_allocations(|| {
            groups.try_reserve_exact(group_count).unwrap();
            grants.try_reserve_exact(grant_count).unwrap();
            assert_eq!(groups.capacity(), group_count);
            assert_eq!(grants.capacity(), grant_count);
            for index in 0..group_count {
                groups.push(
                    VoiceGroup::new(
                        instrument(u64::try_from(index).unwrap() + 1),
                        VoiceCount::measured(1),
                    )
                    .unwrap(),
                );
            }
            for index in 0..grant_count {
                grants.push(
                    VoiceGroupGrant::new(
                        instrument(u64::try_from(index).unwrap() + 1),
                        ProducerId::new(0),
                        HeldNoteCount::measured(1),
                    )
                    .unwrap(),
                );
            }
        });
        assert!(info.bytes_max <= quote.backing_bound().get());
        assert!(u64::try_from(info.bytes_current).unwrap() <= quote.backing_bound().get());
        assert_eq!(groups.len(), group_count);
        assert_eq!(grants.len(), grant_count);
    }
}

#[test]
fn multiple_offenders_and_valid_ties_select_stable_identity_in_both_declaration_orders() {
    for (first, second, minimum, maximum, expected, fit) in [
        (2, 3, 4, 8, 2, Fit::Exceeds),
        (9, 10, 4, 8, 9, Fit::Exceeds),
        (8, 8, 4, 8, 8, Fit::Within),
    ] {
        for reverse in [false, true] {
            let mut d = declarations(first, second);
            if reverse {
                d.voice_groups.reverse();
                d.voice_group_grants.reverse();
            }
            let outcome = compile(&graph(d), &RenderConfig::new(profile(minimum, maximum)));
            let row = outcome
                .report()
                .row(ResourceField::VoicesPerInstrument)
                .unwrap();
            assert_eq!(
                row.requested(),
                ResourceAmount::Voices(VoiceCount::measured(expected))
            );
            assert_eq!(row.contributor(), IrObject::Instrument(instrument(1)));
            assert_eq!(row.fit(), fit);
        }
    }
}

#[test]
fn real_compilation_checks_malformed_groups_and_grants_without_any_groups() {
    let mut d = declarations(8, 4);
    d.voice_groups.push(d.voice_groups[0]);
    let outcome = compile(&graph(d), &RenderConfig::new(profile(4, 8)));
    assert!(
        matches!(outcome.into_plan(),Err(CompileError::VoiceGroup(VoiceGroupError::DuplicateGroup {instrument:actual})) if actual==instrument(1))
    );
    let d = PlanDeclarations {
        voice_group_grants: vec![
            VoiceGroupGrant::new(
                instrument(1),
                ProducerId::new(0),
                HeldNoteCount::measured(1),
            )
            .unwrap(),
        ],
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        }],
        ..PlanDeclarations::default()
    };
    let ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(d)
        .build()
        .unwrap();
    let outcome = compile(&ir, &RenderConfig::new(profile(4, 8)));
    assert!(
        matches!(outcome.into_plan(),Err(CompileError::VoiceGroup(VoiceGroupError::ForeignGrant {instrument:actual,producer})) if actual==instrument(1) && producer==ProducerId::new(0))
    );
}

#[test]
fn fenced_group_compilation_preserves_actual_structural_warnings() {
    let ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::InstrumentVoice(instrument(1)),
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::InstrumentVoice(instrument(2)),
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .declaring(declarations(4, 8))
        .build()
        .unwrap();
    let outcome = compile(&ir, &RenderConfig::new(profile(4, 8)));
    assert!(
        outcome
            .warnings()
            .contains(&crate::diagnostics::CompileWarning::OutputNotReached {
                output: NodeId::new(3)
            })
    );
    let plan = outcome.into_plan().unwrap();
    assert!(plan.has_voice_group_policy());
}

#[test]
fn grouped_local_voice_expansion_sizes_each_instrument_and_isolates_steals_and_foreign_identities()
{
    use crate::{
        ir::{StealingPolicy, VoiceAllocation},
        looping::{CompiledLoopStream, LoopSettings},
        node::AMPLIFIER_CONTROL,
        oversampling::InstrumentRate,
        quantities::{Hertz, MidiNote, NormalizedValue, PitchCents, Seconds, Velocity},
        render::AudioBlockMut,
        schedule::{AdmittedCompiledStream, CompiledPayload as PlanPayload, PlanEvent},
        time::PlanPosition,
        transport::LoopInterval,
        tuning::PreparedTuning,
    };

    let build_pair = |stealing: StealingPolicy, unison_second: bool| {
        let mut decl = declarations(2, 3);
        decl.stealing = stealing;
        for grant in &mut decl.voice_group_grants {
            *grant = grant.with_stealing(stealing);
        }
        let s1 = ExecutionScope::InstrumentVoice(instrument(1));
        let s2 = ExecutionScope::InstrumentVoice(instrument(2));
        let mut builder = GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Sine {
                    frequency: Hertz::new(220.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                s1,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: crate::voice::EnvelopeShaping::LINEAR,
                },
                s1,
            )
            .node(NodeId::new(3), IrNodeKind::Amplifier, s1)
            .node(
                NodeId::new(11),
                IrNodeKind::Sine {
                    frequency: Hertz::new(440.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                s2,
            )
            .node(
                NodeId::new(12),
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: crate::voice::EnvelopeShaping::LINEAR,
                },
                s2,
            )
            .node(NodeId::new(13), IrNodeKind::Amplifier, s2)
            .node(NodeId::new(20), IrNodeKind::Mix, ExecutionScope::Global)
            .node(NodeId::new(21), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(2), PortId::FIRST),
                (NodeId::new(3), AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (NodeId::new(3), PortId::FIRST),
                (NodeId::new(20), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(11), PortId::FIRST),
                (NodeId::new(13), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(12), PortId::FIRST),
                (NodeId::new(13), AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (NodeId::new(13), PortId::FIRST),
                (NodeId::new(20), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(20), PortId::FIRST),
                (NodeId::new(21), PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(s1, PreparedTuning::equal_temperament().unwrap())
            .declaring(decl);
        if unison_second {
            builder = builder.instrument_performance(
                s2,
                PreparedTuning::equal_temperament().unwrap(),
                Seconds::ZERO,
                InstrumentRate::Base,
                VoiceAllocation::Unison(crate::ir::UnisonSettings::new(
                    PitchCents::new(12.0).unwrap(),
                    NormalizedValue::new(0.5).unwrap(),
                )),
            );
        } else {
            builder = builder.tuning(s2, PreparedTuning::equal_temperament().unwrap());
        }
        builder.build().unwrap()
    };

    // 1. Asymmetric instrument capacities compile to exact local instance counts and match
    //    `ir.steal_expansion() == plan.steal_expansion()`.
    let stealing = StealingPolicy::Oldest {
        fade: FrameCount::new(16),
    };
    let ir = build_pair(stealing, false);
    let host = profile(1, 8);
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    assert_eq!(plan.voice_instances().get(), 5);
    assert_eq!(ir.steal_expansion(), plan.steal_expansion());

    let p1 = plan
        .resolve_parameter(NodeId::new(1), crate::ir::parameters::SINE_FREQUENCY)
        .unwrap();
    let p2 = plan
        .resolve_parameter(NodeId::new(11), crate::ir::parameters::SINE_FREQUENCY)
        .unwrap();
    assert_eq!(plan.parameter_targets()[p1.index()].instances.get(), 2);
    assert_eq!(plan.parameter_targets()[p2.index()].instances.get(), 3);
    // Foreign identities are rejected by `parameter_row_for_identity`.
    assert!(plan.parameter_row_for_identity(p1, 0).is_some());
    assert!(plan.parameter_row_for_identity(p1, 1).is_some());
    assert!(plan.parameter_row_for_identity(p1, 2).is_none());
    assert!(plan.parameter_row_for_identity(p2, 1).is_none());
    assert!(plan.parameter_row_for_identity(p2, 2).is_some());
    assert!(plan.parameter_row_for_identity(p2, 4).is_some());

    // 2. Stealing on Instrument 1 (3 notes on a 2-voice grant) renders with zero audio-thread
    //    allocations and never resets or fades a held note on Instrument 2.
    let slot1 = plan.resolve_note(NodeId::new(2)).unwrap();
    let slot2 = plan.resolve_note(NodeId::new(12)).unwrap();
    let render_with_events = |target_plan: &crate::plan::CompiledPlan,
                              events: &[PlanEvent],
                              frames: usize|
     -> Vec<f32> {
        let admitted = AdmittedCompiledStream::admit(target_plan, events).unwrap();
        let mut owner = CompiledLoopStream::prepare(
            target_plan.clone(),
            admitted,
            host,
            LoopSettings::new(
                LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(1024)).unwrap(),
                PlanPosition::ZERO,
                PreparedBytes::limit(1_000_000).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let mut out = vec![0.0_f32; frames * 2];
        for chunk in out.chunks_mut(128 * 2) {
            let chunk_frames = chunk.len() / 2;
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    owner
                        .render(
                            AudioBlockMut::new(chunk, chunk_frames, ChannelLayout::Stereo).unwrap(),
                        )
                        .unwrap();
                }),
                0
            );
        }
        assert!(owner.fault().is_none());
        out
    };
    let inst2_only = render_with_events(
        &plan,
        &[PlanEvent::new(
            PlanPosition::ZERO,
            PlanPayload::NoteOn {
                slot: slot2,
                key: MidiNote::new(69).unwrap(),
                velocity: Velocity::FULL,
            },
        )],
        512,
    );
    assert!(inst2_only.iter().any(|s| *s != 0.0));

    let with_steal = render_with_events(
        &plan,
        &[
            PlanEvent::new(
                PlanPosition::ZERO,
                PlanPayload::NoteOn {
                    slot: slot2,
                    key: MidiNote::new(69).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::ZERO,
                PlanPayload::NoteOn {
                    slot: slot1,
                    key: MidiNote::new(60).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(32),
                PlanPayload::NoteOn {
                    slot: slot1,
                    key: MidiNote::new(64).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            // Third simultaneous note on Instrument 1 forces a steal fade+reset across quantum boundary.
            PlanEvent::new(
                PlanPosition::new(56),
                PlanPayload::NoteOn {
                    slot: slot1,
                    key: MidiNote::new(67).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(128),
                PlanPayload::NoteOff {
                    slot: slot1,
                    key: MidiNote::new(64).unwrap(),
                },
            ),
            PlanEvent::new(
                PlanPosition::new(128),
                PlanPayload::NoteOff {
                    slot: slot1,
                    key: MidiNote::new(67).unwrap(),
                },
            ),
        ],
        512,
    );
    // Once Instrument 1's voices release (frame 128 + 64 quantum carry = frame 192),
    // Instrument 2's untouched voice must remain bit-identical to `inst2_only`.
    assert_eq!(
        &with_steal[256 * 2..],
        &inst2_only[256 * 2..],
        "stealing on Instrument 1 must not disturb Instrument 2's held voice"
    );

    // 3. Unison in a grouped instrument (`unison_second = true`) compiles and renders cleanly.
    let unison_ir = build_pair(StealingPolicy::None, true);
    let unison_plan = compile(&unison_ir, &RenderConfig::new(host))
        .into_plan()
        .unwrap();
    let u_slot2 = unison_plan.resolve_note(NodeId::new(12)).unwrap();
    let u_out = render_with_events(
        &unison_plan,
        &[PlanEvent::new(
            PlanPosition::ZERO,
            PlanPayload::NoteOn {
                slot: u_slot2,
                key: MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        )],
        256,
    );
    assert!(u_out.iter().any(|s| *s != 0.0));
}

#[test]
fn single_voice_grouped_gate_protects_held_note_across_crossing_release() {
    use crate::{
        ir::StealingPolicy,
        looping::{CompiledLoopStream, LoopSettings},
        node::AMPLIFIER_CONTROL,
        publish::PublicationArbiter,
        quantities::{Hertz, MidiNote, NormalizedValue, Seconds, Velocity},
        render::AudioBlockMut,
        schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent},
        stream::{ActivationRequest, StreamControl},
        time::{PlanPosition, SampleTime, StreamAnchor},
        transport::LoopInterval,
        tuning::PreparedTuning,
    };

    // Instrument 1 has a 1-voice grant (`instances == 1`, `voice_group == Some(0)`),
    // while Instrument 2 has 2 voices so the plan carries multiple logical identities.
    let stealing = StealingPolicy::Oldest {
        fade: FrameCount::new(8),
    };
    let mut decl = declarations(1, 2);
    decl.stealing = stealing;
    for grant in &mut decl.voice_group_grants {
        *grant = grant.with_stealing(stealing);
    }
    let s1 = ExecutionScope::InstrumentVoice(instrument(1));
    let s2 = ExecutionScope::InstrumentVoice(instrument(2));
    let ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            s1,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            s1,
        )
        .node(NodeId::new(3), IrNodeKind::Amplifier, s1)
        .node(
            NodeId::new(11),
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            s2,
        )
        .node(
            NodeId::new(12),
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            s2,
        )
        .node(NodeId::new(13), IrNodeKind::Amplifier, s2)
        .node(NodeId::new(20), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(21), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(20), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(11), PortId::FIRST),
            (NodeId::new(13), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(12), PortId::FIRST),
            (NodeId::new(13), AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (NodeId::new(13), PortId::FIRST),
            (NodeId::new(20), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(20), PortId::FIRST),
            (NodeId::new(21), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(s1, PreparedTuning::equal_temperament().unwrap())
        .tuning(s2, PreparedTuning::equal_temperament().unwrap())
        .declaring(decl)
        .build()
        .unwrap();

    let host = profile(1, 8);
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let slot1 = plan.resolve_note(NodeId::new(2)).unwrap();
    let gate1 = plan.note_targets()[slot1.index()].parameter;
    assert_eq!(plan.parameter_targets()[gate1.index()].instances.get(), 1);
    assert!(
        plan.parameter_targets()[gate1.index()]
            .voice_group
            .is_some()
    );

    // Note A (key 60) starts at 0 and releases at 192. Note B (key 64) starts at 128
    // and stays held until 384. Seeking to 64 omits Note A's NoteOn so its NoteOff at 192
    // becomes a crossing release while Note B is held on the same 1-voice grouped gate.
    let events = vec![
        PlanEvent::new(
            PlanPosition::new(0),
            CompiledPayload::NoteOn {
                slot: slot1,
                key: MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(128),
            CompiledPayload::NoteOn {
                slot: slot1,
                key: MidiNote::new(64).unwrap(),
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(192),
            CompiledPayload::NoteOff {
                slot: slot1,
                key: MidiNote::new(60).unwrap(),
            },
        ),
        PlanEvent::new(
            PlanPosition::new(384),
            CompiledPayload::NoteOff {
                slot: slot1,
                key: MidiNote::new(64).unwrap(),
            },
        ),
    ];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();

    // 1. Activation path (`stream/crossing.rs`): seeking to position 64 at sample 64 must
    //    suppress Note A's crossing release at 192 so Note B (128..384) stays audible.
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&host).unwrap();
    let activation = control
        .plan_activation(
            &stream,
            ActivationRequest {
                at: SampleTime::new(64),
                position: PlanPosition::new(64),
                loop_interval: None,
            },
        )
        .unwrap();
    scheduler.offer(&mut renderer, activation).unwrap();
    let mut activated_out = vec![0.0_f32; 448 * 2];
    for chunk in activated_out.chunks_mut(128 * 2) {
        let frames = chunk.len() / 2;
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(chunk, frames, ChannelLayout::Stereo).unwrap(),
            )
            .unwrap();
    }
    // Sample 64 adopts plan position 64 (so plan pos 192 lands at sample 192 + 64 carry = 256,
    // and plan pos 384 lands at sample 384 + 64 carry = 448). Sample 300..360 must stay audible!
    let activated_post_crossing = &activated_out[300 * 2..360 * 2];
    assert!(
        activated_post_crossing.iter().any(|s| s.abs() > 0.05),
        "held note on 1-voice grouped gate was truncated by activation crossing release"
    );

    // 2. Looping path (`looping/hot.rs`): starting inside the loop at 64 renders Note B
    //    continuously past frame 192 (crossing release) up to its own NoteOff at 384.
    let mut loop_stream = CompiledLoopStream::prepare(
        plan.clone(),
        stream,
        host,
        LoopSettings::new(
            LoopInterval::new(PlanPosition::new(64), PlanPosition::new(512)).unwrap(),
            PlanPosition::new(64),
            PreparedBytes::limit(1_000_000).unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let mut out = vec![0.0_f32; 384 * 2];
    for chunk in out.chunks_mut(128 * 2) {
        let frames = chunk.len() / 2;
        loop_stream
            .render(AudioBlockMut::new(chunk, frames, ChannelLayout::Stereo).unwrap())
            .unwrap();
    }
    assert!(loop_stream.fault().is_none());
    // Frame 256..320 in output corresponds to plan position 256..320 (after 192 crossing
    // release + 64-frame carry, well before 384 NoteOff). Note B must still be audible!
    let post_crossing = &out[256 * 2..320 * 2];
    assert!(
        post_crossing.iter().any(|s| s.abs() > 0.05),
        "held note on 1-voice grouped gate was truncated by crossing release"
    );

    // 3. Second instrument (nonzero logical identity base = 1): a crossing release on
    //    Instrument 2 must be accepted by `scoped_target` and silence the held voice after
    //    its crossing release position (not dropped as a foreign event).
    let slot2 = plan.resolve_note(NodeId::new(12)).unwrap();
    let inst2_events = vec![
        PlanEvent::new(
            PlanPosition::new(0),
            CompiledPayload::NoteOn {
                slot: slot2,
                key: MidiNote::new(69).unwrap(),
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(128),
            CompiledPayload::NoteOff {
                slot: slot2,
                key: MidiNote::new(69).unwrap(),
            },
        ),
    ];
    let inst2_stream = AdmittedCompiledStream::admit(&plan, &inst2_events).unwrap();
    let (mut ctrl2, mut rend2) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut sched2 = CompiledEventScheduler::prepare(&mut ctrl2, &inst2_stream).unwrap();
    let mut arb2 = PublicationArbiter::prepare(&host).unwrap();
    // Play 64 frames so Instrument 2's note-on at 0 is sounding on voice logical id 1,
    // then seek to position 64 at sample 128 so NoteOff at 128 becomes a crossing release.
    let mut warmup = vec![0.0_f32; 128 * 2];
    sched2
        .render(
            &mut rend2,
            &mut arb2,
            AudioBlockMut::new(&mut warmup, 128, ChannelLayout::Stereo).unwrap(),
        )
        .unwrap();
    assert!(
        warmup[64 * 2..].iter().any(|s| s.abs() > 0.05),
        "Instrument 2 note must be sounding before activation"
    );
    let act2 = ctrl2
        .plan_activation(
            &inst2_stream,
            ActivationRequest {
                at: SampleTime::new(128),
                position: PlanPosition::new(64),
                loop_interval: None,
            },
        )
        .unwrap();
    sched2.offer(&mut rend2, act2).unwrap();
    let mut after2 = vec![0.0_f32; 256 * 2];
    for chunk in after2.chunks_mut(128 * 2) {
        let frames = chunk.len() / 2;
        sched2
            .render(
                &mut rend2,
                &mut arb2,
                AudioBlockMut::new(chunk, frames, ChannelLayout::Stereo).unwrap(),
            )
            .unwrap();
    }
    // Crossing release at plan pos 128 executes at sample 192 (+ 64 carry = output offset 128).
    // Output frames 192..256 must be silent once the crossing exclusive-gate restore lands.
    assert!(
        after2[192 * 2..].iter().all(|s| *s == 0.0),
        "crossing release on second grouped instrument (nonzero logical base) was dropped"
    );
}

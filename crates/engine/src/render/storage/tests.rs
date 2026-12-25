use super::*;
use crate::{
    compile::{RenderConfig, compile, post_lowering_tests, storage::faults},
    identity::{IdentityTable, TableId},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    profile::HostProfile,
    quantities::{Amplitude, HeldNoteCount, Hertz, NormalizedValue, Seconds, VoiceCount},
    schedule::{CompiledPayload, PlanEvent},
    tests::render_allocation::measure_allocations,
    time::PlanPosition,
};
use std::{collections::BTreeSet, sync::Arc};

fn profile(layout: ChannelLayout, block: u64) -> HostProfile {
    HostProfile::harness(
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(block),
        layout,
    )
    .unwrap()
}
fn envelope() -> IrNodeKind {
    IrNodeKind::Envelope {
        attack: Seconds::ZERO,
        decay: Seconds::ZERO,
        sustain: NormalizedValue::FULL,
        release: Seconds::ZERO,
        velocity_sensitivity: NormalizedValue::ZERO,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
    }
}
fn voice() -> GraphIr {
    let scope = ExecutionScope::Voice;
    let mut b = GraphIr::builder()
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(3),
            voices_per_instrument: VoiceCount::measured(3),
            ..PlanDeclarations::default()
        })
        .tuning(
            scope,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        );
    for (id, kind) in [
        (
            1,
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
        ),
        (2, envelope()),
        (3, IrNodeKind::Amplifier),
        (4, IrNodeKind::Output),
        (6, IrNodeKind::Mix),
        (
            5,
            IrNodeKind::Latency {
                frames: FrameCount::new(7),
            },
        ),
    ] {
        b = b.node(
            NodeId::new(id),
            kind,
            if id == 4 || id == 6 {
                ExecutionScope::Global
            } else {
                scope
            },
        );
    }
    for (a, z, port) in [(1, 3, 0), (2, 3, 1), (3, 5, 0), (5, 6, 0), (6, 4, 0)] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::new(port)),
            if a == 2 {
                SignalDomain::Control
            } else {
                SignalDomain::Audio
            },
        );
    }
    let program = crate::script::ScriptIdentity::new(
        NodeId::new(9),
        crate::script::ScriptStateId::new(3),
        crate::script::ProjectSeed::new(17),
    )
    .compile_audio(
        "out = accum(0.125)",
        profile(ChannelLayout::Mono, 257)
            .capabilities()
            .sample_rate(),
        ChannelLayout::Mono,
        &[],
    )
    .unwrap();
    b = b.script(program, scope);
    b.build().unwrap()
}
fn producers() -> GraphIr {
    let source = post_lowering_tests::fixture(0, true, true, true);
    let mut declarations = source.declarations().clone();
    // This witness exercises the plan's runtime parameter/internal producers only.
    declarations.authored_sources.clear();
    let mut b = GraphIr::builder().declaring(declarations);
    for node in source.nodes() {
        b = b.node(node.id(), node.kind(), node.scope());
    }
    for edge in source.edges() {
        b = b.connect(edge.from(), edge.to(), edge.domain());
    }
    b.node(NodeId::new(5000), envelope(), ExecutionScope::Voice)
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .unwrap()
}
fn plan(ir: &GraphIr, p: HostProfile) -> Arc<CompiledPlan> {
    Arc::new(compile(ir, &RenderConfig::new(p)).into_plan().unwrap())
}
fn identity(plan: &CompiledPlan) -> TableId {
    IdentityTable::from_admitted_ranges(plan.note_producer_ranges())
        .unwrap()
        .id()
}
fn prepare(
    plan: &Arc<CompiledPlan>,
    id: TableId,
    epoch: StreamEpoch,
) -> Result<PreparedRenderer, CompileError> {
    PreparedRenderer::prepare_mixed(
        Arc::clone(plan),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        epoch,
        id,
    )
}
fn feedback() -> GraphIr {
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
        compensation: crate::latency::CompensationPolicy::Decline,
        ..PlanDeclarations::default()
    });
    for (id, kind) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::new(0.5).unwrap(),
            },
        ),
        (2, IrNodeKind::FeedbackDelay),
        (3, IrNodeKind::Mix),
        (4, IrNodeKind::Output),
    ] {
        b = b.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (a, z) in [(1, 3), (2, 3), (3, 2), (3, 4)] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
fn mono(script: bool) -> GraphIr {
    let scope = ExecutionScope::Global;
    let mut b = GraphIr::builder();
    if script {
        let program = crate::script::ScriptIdentity::new(
            NodeId::new(1),
            crate::script::ScriptStateId::new(2),
            crate::script::ProjectSeed::new(11),
        )
        .compile_audio(
            "out = accum(0.125)",
            profile(ChannelLayout::Mono, 257)
                .capabilities()
                .sample_rate(),
            ChannelLayout::Mono,
            &[],
        )
        .unwrap();
        b = b.script(program, scope);
    } else {
        b = b.node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            scope,
        );
    }
    b.node(
        NodeId::new(2),
        IrNodeKind::Latency {
            frames: FrameCount::new(7),
        },
        scope,
    )
    .node(NodeId::new(3), IrNodeKind::Output, scope)
    .connect(
        (NodeId::new(1), PortId::FIRST),
        (NodeId::new(2), PortId::FIRST),
        SignalDomain::Audio,
    )
    .connect(
        (NodeId::new(2), PortId::FIRST),
        (NodeId::new(3), PortId::FIRST),
        SignalDomain::Audio,
    )
    .build()
    .unwrap()
}
fn fixtures(layout: ChannelLayout) -> Vec<GraphIr> {
    if layout == ChannelLayout::Mono {
        return vec![GraphIr::empty(), mono(false), mono(true)];
    }
    vec![
        GraphIr::empty(),
        voice(),
        feedback(),
        post_lowering_tests::fixture(0, false, false, true),
        post_lowering_tests::fixture(2, false, false, true),
        producers(),
    ]
}
fn ordinary_audio(plan: CompiledPlan) -> Vec<f32> {
    let events = plan
        .resolve_note(NodeId::new(2))
        .map_or_else(Vec::new, |slot| {
            let key = crate::quantities::MidiNote::new(60).unwrap();
            vec![
                crate::offline::OfflineEvent::new(
                    SampleTime::ZERO,
                    CompiledPayload::NoteOn {
                        slot,
                        key,
                        velocity: crate::quantities::Velocity::FULL,
                    },
                ),
                crate::offline::OfflineEvent::new(
                    SampleTime::new(192),
                    CompiledPayload::NoteOff { slot, key },
                ),
            ]
        });
    crate::offline::render_offline(plan, FrameCount::new(512), PlanPosition::ZERO, &events).unwrap()
}
fn mixed_audio(plan: CompiledPlan, p: HostProfile) -> Vec<f32> {
    use crate::{
        host::mixed_targets::MixedTargetAdmission, schedule::AdmittedCompiledStream,
        stream::MixedJoinedStream,
    };
    assert!(!plan.producer_programs.authored.is_empty());
    assert!(!plan.producer_programs.internal.is_empty());
    let layout = plan.channel_layout();
    let slot = plan.resolve_note(NodeId::new(5000)).unwrap();
    let key = crate::quantities::MidiNote::new(60).unwrap();
    let events = [
        PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: crate::quantities::Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(192),
            CompiledPayload::NoteOff { slot, key },
        ),
    ];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let binding = MixedTargetAdmission::admit(plan, stream, slot).unwrap();
    let prepared = MixedJoinedStream::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap();
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::ZERO)
        .unwrap();
    let suffix = prepared.prepare_suffix(history).unwrap();
    let candidate = prepared.stamp_suffix(suffix).unwrap();
    let (_, mut audio) = prepared.arm_one_shot(candidate, &p).unwrap();
    let mut samples = vec![0.0; 512 * layout.channels()];
    for chunk in samples.chunks_mut(64 * layout.channels()) {
        audio
            .render_private(AudioBlockMut::new(chunk, 64, layout).unwrap())
            .unwrap();
    }
    samples
}
#[test]
fn metadata_quote_covers_actual_peak_retention_and_exact_capacities_without_allocating() {
    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        for block in [1, 64, 257] {
            for ir in fixtures(layout) {
                let p = plan(&ir, profile(layout, block));
                let id = identity(&p);
                let epoch = crate::time::issue_epoch().unwrap();
                let mut quote = None;
                assert_eq!(
                    measure_allocations(
                        || quote = Some(RendererStorageQuote::for_plan(&p).unwrap())
                    )
                    .count_total,
                    0
                );
                let quote = quote.unwrap();
                let mut held = None;
                let actual = measure_allocations(|| held = Some(prepare(&p, id, epoch).unwrap()));
                assert_eq!(
                    actual.bytes_current,
                    i64::try_from(quote.retained_backing_bound().get()).unwrap()
                );
                assert!(
                    actual.bytes_max <= quote.construction_backing_bound().get(),
                    "{actual:?} {quote:?}"
                );
                let r = held.unwrap();
                assert_eq!(
                    r.retained_backing_bytes().unwrap(),
                    STORAGE
                        .add(
                            quote.retained_backing_bound(),
                            p.retained_view_backing_bytes().unwrap()
                        )
                        .unwrap()
                );
                macro_rules! exact { ($($field:ident),+) => { $(assert_eq!(r.$field.len(), r.$field.capacity(), stringify!($field));)+ }; }
                exact!(
                    buffers,
                    input_carry,
                    output_carry,
                    node_states,
                    parameter_slots,
                    script_values,
                    ramp_buffers,
                    ramp_offsets,
                    ramp_starts,
                    history,
                    modulated,
                    prepass_resets,
                    prepass_marks,
                    voice_articulations,
                    voice_pitch_buffers,
                    voice_art_events,
                    record_instance,
                    event_scratch,
                    quantum_counts,
                    timed_controls,
                    adoption_gates,
                    adoption_gate_slots,
                    control_starts,
                    control_fill
                );
                let retained_arrays = [
                    r.buffers.len(),
                    r.input_carry.len(),
                    r.output_carry.len(),
                    r.node_states.len(),
                    r.parameter_slots.len(),
                    r.script_values.len(),
                    r.ramp_buffers.len(),
                    r.ramp_offsets.len(),
                    r.ramp_starts.len(),
                    r.history.len(),
                    r.modulated.len(),
                    r.prepass_resets.len(),
                    r.prepass_marks.len(),
                    r.voice_articulations.len(),
                    r.voice_pitch_buffers.len(),
                    r.voice_art_events.len(),
                    r.record_instance.len(),
                    r.event_scratch.len(),
                    r.quantum_counts.len(),
                    r.timed_controls.len(),
                    r.adoption_gates.len(),
                    r.adoption_gate_slots.len(),
                    r.control_starts.len(),
                    r.control_fill.len(),
                ];
                let expected = retained_arrays.iter().filter(|n| **n > 0).count()
                    + r.history.iter().filter(|h| !h.is_empty()).count()
                    + 2 * usize::from(!r.node_states.is_empty())
                    + usize::from(p.note_producer_ranges().iter().any(|range| range.get() > 0))
                    + usize::from(!p.note_producer_ranges().is_empty())
                    + usize::from(!p.producer_programs.authored.is_empty())
                    + usize::from(p.producer_programs.internal_bound.get() > 0);
                assert_eq!(actual.count_total, u64::try_from(expected).unwrap());
                assert!(
                    r.history
                        .iter()
                        .all(|h| h.iter().all(|sample| *sample == 0.0))
                );
                assert_eq!(
                    measure_allocations(|| drop(prepare(&p, id, epoch).unwrap())).bytes_current,
                    0
                );
            }
        }
    }
}
#[test]
fn whole_parent_constructor_matches_fields_seeds_ramps_and_finite_positive_audio() {
    let mut positive = 0;
    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        for ir in fixtures(layout) {
            let host = profile(layout, 257);
            let p = plan(&ir, host);
            let id = identity(&p);
            let epoch = crate::time::issue_epoch().unwrap();
            let new = prepare(&p, id, epoch).unwrap();
            if ir.voice_instances().get() == 3 {
                let scripts: Vec<_> = new
                    .node_states
                    .iter()
                    .filter_map(|state| match state {
                        NodeState::Script { voice, seed, .. } => Some((*voice, seed.as_u64())),
                        _ => None,
                    })
                    .collect();
                assert_eq!(scripts.len(), 3);
                assert!((0..3).all(|ordinal| {
                    scripts
                        .iter()
                        .any(|(voice, _)| *voice == crate::script::ScriptVoiceId::new(ordinal))
                }));
                assert_eq!(
                    scripts.iter().map(|s| s.1).collect::<BTreeSet<_>>().len(),
                    3
                );
                assert!(
                    new.ramp_offsets
                        .iter()
                        .filter(|offset| **offset != usize::MAX)
                        .count()
                        >= 3
                );
                assert!(new.history.iter().any(|history| !history.is_empty()));
            }
            let old =
                super::super::storage_original::with_parent(|| prepare(&p, id, epoch).unwrap());
            assert_eq!(format!("{new:?}"), format!("{old:?}"));
            let render = || {
                if p.producer_programs.present() {
                    mixed_audio((*p).clone(), host)
                } else {
                    ordinary_audio((*p).clone())
                }
            };
            let a = render();
            let b = super::super::storage_original::with_parent(render);
            assert!(a.iter().all(|sample| sample.is_finite()));
            assert!(b.iter().all(|sample| sample.is_finite()));
            assert_eq!(
                a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
            );
            if !ir.nodes().is_empty() {
                assert!(a.iter().any(|s| *s != 0.0));
                positive += 1;
            }
        }
    }
    assert_eq!(positive, 7);
}
#[test]
fn every_renderer_reservation_rank_refuses_with_role_cleans_up_and_preserves_old_sound() {
    let mut roles = BTreeSet::new();
    for ir in fixtures(ChannelLayout::Stereo) {
        let p = plan(&ir, profile(ChannelLayout::Stereo, 257));
        let id = identity(&p);
        let epoch = crate::time::issue_epoch().unwrap();
        let baseline = format!("{:?}", prepare(&p, id, epoch).unwrap());
        let plan_before = format!("{p:?}");
        let mut first_roles = Vec::new();
        for once in [false, true] {
            let mut found_success = false;
            for rank in 0..128 {
                let mut role = None;
                let actual = measure_allocations(|| {
                    let body = || prepare(&p, id, epoch);
                    let result = if once {
                        faults::once_after(PreparationStage::Renderer, rank, body)
                    } else {
                        faults::after(PreparationStage::Renderer, rank, body)
                    };
                    match result {
                        Err(CompileError::PreparationStorage(
                            PreparationStorageError::Allocation {
                                stage: PreparationStage::Renderer,
                                role: r,
                            },
                        )) => role = Some(r),
                        Ok(r) => {
                            assert_eq!(format!("{r:?}"), baseline);
                            found_success = true;
                        }
                        other => panic!("unexpected result: {other:?}"),
                    }
                });
                assert_eq!(actual.bytes_current, 0);
                assert_eq!(format!("{p:?}"), plan_before);
                if let Some(role) = role {
                    roles.insert(role);
                    if once {
                        assert_eq!(first_roles[rank], role);
                    } else {
                        first_roles.push(role);
                    }
                } else {
                    assert!(found_success);
                    break;
                }
            }
            assert!(found_success);
        }
        eprintln!("renderer reservation inventory: {first_roles:?}");
    }
    assert_eq!(
        roles,
        BTreeSet::from([
            "renderer node states",
            "renderer parameter slots",
            "renderer ramp counts",
            "renderer ramp starts",
            "renderer ramp placed",
            "renderer ramp offsets",
            "renderer ramp samples",
            "renderer history owners",
            "renderer history samples",
            "renderer modulation marks",
            "renderer prepass resets",
            "renderer prepass reset marks",
            "renderer voice articulations",
            "renderer voice pitch buffers",
            "renderer voice articulation events",
            "renderer record instances",
            "renderer output carry",
            "renderer arena samples",
            "renderer input carry",
            "renderer script values",
            "renderer event scratch",
            "renderer quantum counts",
            "renderer timed controls",
            "renderer adoption gates",
            "renderer adoption slots",
            "renderer control starts",
            "renderer control fill",
        ])
    );
    // Failure of a second constructor cannot touch a renderer already sounding from the same plan.
    let p = plan(
        &post_lowering_tests::fixture(0, false, false, true),
        profile(ChannelLayout::Stereo, 257),
    );
    let id = identity(&p);
    let epoch = crate::time::issue_epoch().unwrap();
    let mut old = prepare(&p, id, epoch).unwrap();
    let mut reference = prepare(&p, id, epoch).unwrap();
    let mut a = [0.0; 512];
    let mut b = [0.0; 512];
    for _ in 0..3 {
        old.render(
            AudioBlockMut::new(&mut a, 256, ChannelLayout::Stereo).unwrap(),
            TimedEvents::EMPTY,
        )
        .unwrap();
        assert!(faults::after(PreparationStage::Renderer, 7, || prepare(&p, id, epoch)).is_err());
        reference
            .render(
                AudioBlockMut::new(&mut b, 256, ChannelLayout::Stereo).unwrap(),
                TimedEvents::EMPTY,
            )
            .unwrap();
        assert_eq!(a, b);
        assert!(a.iter().all(|s| s.is_finite()));
    }
    assert!(a.iter().any(|s| *s != 0.0));
}
#[test]
fn registry_and_producer_failures_remain_typed_and_release_partial_renderer_backing() {
    let p = plan(&producers(), profile(ChannelLayout::Stereo, 257));
    let id = identity(&p);
    let epoch = crate::time::issue_epoch().unwrap();
    for rank in 0..2 {
        let actual = measure_allocations(|| {
            let e =
                crate::identity::fail_storage_after(rank, || prepare(&p, id, epoch)).unwrap_err();
            assert!(matches!(
                e,
                CompileError::IdentityPartition(crate::identity::IdentityError::Storage(
                    crate::identity::IdentityStorageError::Allocation(_)
                ))
            ));
        });
        assert_eq!(actual.bytes_current, 0);
        let actual = measure_allocations(|| {
            let e = faults::after(PreparationStage::ProducerRuntime, rank, || {
                prepare(&p, id, epoch)
            })
            .unwrap_err();
            assert!(matches!(
                e,
                CompileError::PreparationStorage(PreparationStorageError::Allocation {
                    stage: PreparationStage::ProducerRuntime,
                    ..
                })
            ));
        });
        assert_eq!(actual.bytes_current, 0);
    }
    assert!(crate::identity::fail_storage_after(2, || prepare(&p, id, epoch)).is_ok());
    assert!(
        faults::after(PreparationStage::ProducerRuntime, 2, || prepare(
            &p, id, epoch
        ))
        .is_ok()
    );
}
#[test]
fn empty_reservations_and_extreme_count_layouts_do_not_allocate() {
    assert_eq!(
        measure_allocations(|| {
            assert!(
                faults::after(PreparationStage::Renderer, 0, || STORAGE
                    .reserve::<f32>(0, "empty"))
                .unwrap()
                .is_empty()
            );
            assert!(STORAGE.bytes::<NodeState>(usize::MAX).is_err());
            assert!(add(usize::MAX, 1).is_err());
            assert!(mul(usize::MAX, 2).is_err());
        })
        .count_total,
        0
    );
    let p = plan(&voice(), profile(ChannelLayout::Stereo, 257));
    let shape = RendererStorageQuote::for_plan(&p).unwrap().shape;
    for field in 0..12 {
        let mut huge = shape;
        match field {
            0 => huge.records = PreparationEntries::new(usize::MAX),
            1 => huge.record_ends = PreparationEntries::new(usize::MAX),
            2 => huge.parameters = PreparationEntries::new(usize::MAX),
            3 => huge.script_values = PreparationEntries::new(usize::MAX),
            4 => huge.ramps = PreparationEntries::new(usize::MAX),
            5 => huge.voices = PreparationEntries::new(usize::MAX),
            6 => huge.carry_samples = PreparationEntries::new(usize::MAX),
            7 => huge.arena = PreparationEntries::new(usize::MAX),
            8 => huge.events = PreparationEntries::new(usize::MAX),
            9 => huge.quanta = PreparationEntries::new(usize::MAX),
            10 => huge.timed = PreparationEntries::new(usize::MAX),
            _ => huge.adoption = PreparationEntries::new(usize::MAX),
        }
        assert_eq!(
            measure_allocations(|| assert!(huge.retained().is_err())).count_total,
            0
        );
    }
}

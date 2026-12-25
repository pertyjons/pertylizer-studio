use super::*;
use crate::{
    ir::{ExecutionScope, PlanDeclarations},
    quantities::{Amplitude, ChannelLayout},
    tests::render_allocation::measure_allocations,
};
fn fork(first: u64, second: u64, reverse: bool) -> GraphIr {
    let mut nodes = vec![
        (
            90,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
        ),
        (
            40,
            IrNodeKind::Latency {
                frames: FrameCount::new(first),
            },
        ),
        (
            30,
            IrNodeKind::Latency {
                frames: FrameCount::new(second),
            },
        ),
        (20, IrNodeKind::Mix),
        (10, IrNodeKind::Output),
    ];
    let mut edges = vec![(90, 40), (90, 30), (40, 20), (30, 20), (20, 10)];
    if reverse {
        nodes.reverse();
        edges.reverse();
    }
    let mut builder = GraphIr::builder();
    for (id, kind) in nodes {
        builder = builder.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (a, b) in edges {
        builder = builder.connect(
            (NodeId::new(a), crate::ir::PortId::FIRST),
            (NodeId::new(b), crate::ir::PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder.build().unwrap()
}
fn feedback() -> GraphIr {
    let mut builder = GraphIr::builder().declaring(PlanDeclarations {
        compensation: CompensationPolicy::Decline,
        ..PlanDeclarations::default()
    });
    for (id, kind) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
        ),
        (2, IrNodeKind::FeedbackDelay),
        (3, IrNodeKind::Mix),
        (4, IrNodeKind::Output),
    ] {
        builder = builder.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (a, b) in [(1, 3), (2, 3), (3, 2), (3, 4)] {
        builder = builder.connect(
            (NodeId::new(a), crate::ir::PortId::FIRST),
            (NodeId::new(b), crate::ir::PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder.build().unwrap()
}
fn witness(ir: &GraphIr, order: &[NodeId], rate: SampleRate, policy: CompensationPolicy) {
    let expected = storage_original::analyze_original(ir, order, rate, policy);
    let mut quote = None;
    let info = measure_allocations(|| quote = Some(LatencyStorageQuote::for_graph(ir).unwrap()));
    assert_eq!(info.count_total, 0);
    let quote = quote.unwrap();
    let mut result = None;
    let info = measure_allocations(|| result = Some(analyze(ir, order, rate, policy)));
    let result = result.unwrap();
    assert_eq!(result, expected);
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    match result {
        Ok(paths) => {
            assert_eq!(paths.prepared_bytes(), expected.unwrap().prepared_bytes());
            let bytes = paths.storage_backing_bytes().unwrap();
            assert_eq!(i64::try_from(bytes.get()).unwrap(), info.bytes_current);
            assert!(bytes <= quote.retained_backing_bound());
        }
        Err(_) => assert_eq!(info.bytes_current, 0),
    }
}
#[test]
fn latency_records_and_backing_match_parent_across_policies_rates_ties_feedback_and_overflow() {
    for (a, b) in [(0, 0), (0, 7), (7, 0), (17, 137), (257, 3)] {
        for reverse in [false, true] {
            let ir = fork(a, b, reverse);
            let validated = crate::validate::validate(&ir, ChannelLayout::Stereo).unwrap();
            for hz in [44_100.0, 48_000.0, 96_000.0] {
                for policy in [CompensationPolicy::Compensate, CompensationPolicy::Decline] {
                    witness(&ir, validated.order(), SampleRate::new(hz).unwrap(), policy);
                }
            }
        }
    }
    let ir = feedback();
    let validated = crate::validate::validate(&ir, ChannelLayout::Stereo).unwrap();
    witness(
        &ir,
        validated.order(),
        SampleRate::new(48_000.0).unwrap(),
        CompensationPolicy::Decline,
    );
    let mut order = validated.order().to_vec();
    order.push(NodeId::new(u32::MAX));
    witness(
        &ir,
        &order,
        SampleRate::new(48_000.0).unwrap(),
        CompensationPolicy::Decline,
    );
    for output in [false, true] {
        let mut builder = GraphIr::builder().node(
            NodeId::new(1),
            IrNodeKind::Latency {
                frames: FrameCount::new(u64::MAX),
            },
            ExecutionScope::Global,
        );
        if output {
            builder = builder
                .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(1), crate::ir::PortId::FIRST),
                    (NodeId::new(2), crate::ir::PortId::FIRST),
                    SignalDomain::Audio,
                );
        }
        let ir = builder.build().unwrap();
        let order = if output {
            vec![NodeId::new(1), NodeId::new(2)]
        } else {
            vec![NodeId::new(1)]
        };
        witness(
            &ir,
            &order,
            SampleRate::new(48_000.0).unwrap(),
            CompensationPolicy::Decline,
        );
    }
}
#[test]
fn latency_reservation_faults_release_every_buffer_and_preserve_typed_compiler_refusal() {
    let ir = feedback();
    let validated = crate::validate::validate(&ir, ChannelLayout::Stereo).unwrap();
    let rate = SampleRate::new(48_000.0).unwrap();
    for after in 0..6 {
        let info = measure_allocations(|| {
            assert!(matches!(
                crate::compile::storage::faults::after(PreparationStage::Latency, after, || {
                    analyze(&ir, validated.order(), rate, CompensationPolicy::Decline)
                }),
                Err(CompileError::PreparationStorage(
                    PreparationStorageError::Allocation {
                        stage: PreparationStage::Latency,
                        ..
                    }
                ))
            ))
        });
        assert_eq!(info.count_total, u64::try_from(after).unwrap());
        assert_eq!(info.count_current, 0);
        assert_eq!(info.bytes_current, 0);
    }
    let mut success = None;
    let info = measure_allocations(|| {
        success = Some(
            crate::compile::storage::faults::after(PreparationStage::Latency, 6, || {
                analyze(&ir, validated.order(), rate, CompensationPolicy::Decline)
            })
            .unwrap(),
        );
    });
    assert_eq!(info.count_total, 6);
    drop(success);
    let profile =
        crate::profile::HostProfile::harness(rate, FrameCount::new(512), ChannelLayout::Stereo)
            .unwrap();
    let outcome = crate::compile::storage::faults::after(PreparationStage::Latency, 0, || {
        crate::compile::compile(&ir, &crate::compile::RenderConfig::new(profile))
    });
    assert!(outcome.report().arena_is_estimated());
    assert!(matches!(
        outcome.plan(),
        Err(CompileError::PreparationStorage(
            PreparationStorageError::Allocation {
                stage: PreparationStage::Latency,
                ..
            }
        ))
    ));
    assert!(
        LatencyStorageQuote::for_shape(LatencyStorageShape {
            nodes: PreparationEntries::new(usize::MAX),
            ..LatencyStorageShape::default()
        })
        .is_err()
    );
    assert!(matches!(
        analyze(
            &ir,
            &[NodeId::new(2), NodeId::new(2)],
            rate,
            CompensationPolicy::Decline
        ),
        Err(CompileError::PreparationStorage(
            PreparationStorageError::Capacity { .. }
        ))
    ));
}

#[test]
fn voice_compensation_and_private_metadata_filter_refusals_match_parent() {
    use crate::ir::{ModulationDepth, ModulationUnit, NoteProducerDeclaration};
    use crate::quantities::{EventCount, HeldNoteCount, Hertz, VoiceCount};
    let mut builder = GraphIr::builder().declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(3),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(3),
        voices_per_instrument: VoiceCount::measured(3),
        ..PlanDeclarations::default()
    });
    for (id, kind, scope) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        ),
        (
            2,
            IrNodeKind::Latency {
                frames: FrameCount::new(7),
            },
            ExecutionScope::Voice,
        ),
        (
            3,
            IrNodeKind::Controller {
                kind: crate::controller::ControllerKind::ModWheel,
            },
            ExecutionScope::Global,
        ),
        (4, IrNodeKind::Amplifier, ExecutionScope::Voice),
        (5, IrNodeKind::Output, ExecutionScope::Global),
    ] {
        builder = builder.node(NodeId::new(id), kind, scope);
    }
    for (from, to, port, domain) in [
        (1, 2, crate::ir::PortId::FIRST, SignalDomain::Audio),
        (2, 4, crate::ir::PortId::FIRST, SignalDomain::Audio),
        (3, 4, crate::node::AMPLIFIER_CONTROL, SignalDomain::Control),
        (4, 5, crate::ir::PortId::FIRST, SignalDomain::Audio),
    ] {
        builder = builder.connect(
            (NodeId::new(from), crate::ir::PortId::FIRST),
            (NodeId::new(to), port),
            domain,
        );
    }
    let ir = builder.build().unwrap();
    let validated = crate::validate::validate(&ir, ChannelLayout::Mono).unwrap();
    let rate = SampleRate::new(48_000.0).unwrap();
    for policy in [CompensationPolicy::Compensate, CompensationPolicy::Decline] {
        witness(&ir, validated.order(), rate, policy);
    }
    let result = analyze(&ir, validated.order(), rate, CompensationPolicy::Compensate).unwrap();
    assert!(result.voice_groups() > 0);
    assert!(result.compensation_records().get() > 1);
    assert!(result.compensation_history().get() > 0);
    // Private-pass controls isolate filters/refusals; these are not structurally admitted graphs.
    let event = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), crate::ir::PortId::FIRST),
            (NodeId::new(2), crate::ir::PortId::FIRST),
            SignalDomain::Event,
        )
        .build()
        .unwrap();
    let order = [NodeId::new(1), NodeId::new(2)];
    witness(&event, &order, rate, CompensationPolicy::Compensate);
    assert!(
        analyze(&event, &order, rate, CompensationPolicy::Compensate)
            .unwrap()
            .edges()
            .is_empty()
    );
    let modulation = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Latency {
                frames: FrameCount::new(7),
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .modulate(
            (NodeId::new(1), crate::ir::PortId::FIRST),
            (NodeId::new(2), crate::ir::parameters::SINE_FREQUENCY),
            ModulationDepth::new(ModulationUnit::Semitones, 1.0).unwrap(),
        )
        .build()
        .unwrap();
    witness(&modulation, &order, rate, CompensationPolicy::Compensate);
    assert!(matches!(
        analyze(&modulation, &order, rate, CompensationPolicy::Compensate),
        Err(CompileError::ModulationLatencyUnsupported { .. })
    ));
}

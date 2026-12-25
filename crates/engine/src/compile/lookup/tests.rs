use super::*;
use crate::{
    compile::{lookup_original, post_lowering_tests},
    tests::render_allocation::measure_allocations,
};
fn analyzed(ir: &GraphIr) -> (Validated, crate::latency::PathLatencies) {
    let profile = post_lowering_tests::profile();
    let validated = validate(ir, profile.capabilities().channel_layout()).unwrap();
    let paths = crate::latency::analyze(
        ir,
        validated.order(),
        profile.capabilities().sample_rate(),
        ir.declarations().compensation,
    )
    .unwrap();
    (validated, paths)
}
fn fork(reverse: bool) -> GraphIr {
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
        compensation: crate::latency::CompensationPolicy::Compensate,
        ..PlanDeclarations::default()
    });
    let mut nodes = vec![
        (
            9,
            IrNodeKind::Constant {
                level: crate::quantities::Amplitude::UNITY,
            },
        ),
        (
            2,
            IrNodeKind::Latency {
                frames: FrameCount::new(3),
            },
        ),
        (
            7,
            IrNodeKind::Latency {
                frames: FrameCount::new(17),
            },
        ),
        (4, IrNodeKind::Mix),
        (1, IrNodeKind::Output),
    ];
    let mut edges = vec![(9, 2), (9, 7), (2, 4), (7, 4), (2, 4), (4, 1)];
    if reverse {
        nodes.reverse();
        edges.reverse();
    }
    for (id, kind) in nodes {
        b = b.node(NodeId::new(id), kind, crate::ir::ExecutionScope::Global);
    }
    for (from, to) in edges {
        b = b.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
#[test]
fn full_lowering_records_faults_and_warnings_match_parent_hashmaps() {
    let profile = post_lowering_tests::profile();
    for ir in [
        post_lowering_tests::fixture(0, false, false, false),
        post_lowering_tests::fixture(2, false, false, true),
        fork(false),
        fork(true),
        feedback(),
        voice_channel(3),
        voice_channel(0),
        missing_tuning(),
    ] {
        let (validated, paths) = analyzed(&ir);
        if ir
            .nodes()
            .iter()
            .any(|node| matches!(node.kind(), IrNodeKind::Latency { .. }))
        {
            assert!(
                paths
                    .edges()
                    .iter()
                    .any(|edge| edge.compensation() != FrameCount::ZERO)
            );
        }
        let mut warnings = vec![];
        let mut old_warnings = vec![];
        let mut sampler_new = crate::sample::preparation::NativeSamplerPreparation;
        let mut sampler_old = crate::sample::preparation::NativeSamplerPreparation;
        let new = lower(
            &ir,
            &profile,
            &validated,
            &mut warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: crate::plan::PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut sampler_new,
            },
        )
        .unwrap();
        let old = lookup_original::lower_original(
            &ir,
            &profile,
            &validated,
            &mut old_warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: crate::plan::PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut sampler_old,
            },
        )
        .unwrap();
        assert_eq!(new.fault, old.fault);
        if ir
            .nodes()
            .iter()
            .any(|node| matches!(node.kind(), IrNodeKind::Envelope { .. }))
        {
            assert!(matches!(
                new.fault,
                Some(CompileError::ScopeWithoutTuning { .. })
            ));
        } else {
            assert!(new.fault.is_none());
        }
        assert_eq!(new.inserted, old.inserted);
        assert_eq!(new.compensation_history, old.compensation_history);
        assert_eq!(warnings, old_warnings);
        assert_eq!(
            new.into_plan(&profile, ir.declarations(), paths.clone())
                .unwrap(),
            old.into_plan(&profile, ir.declarations(), paths).unwrap()
        );
    }
}
#[test]
fn lookup_values_order_replacement_and_backing_match_direct_parent_maps() {
    for ir in [
        post_lowering_tests::fixture(2, false, false, false),
        fork(false),
        fork(true),
    ] {
        let (validated, paths) = analyzed(&ir);
        let mut quote = None;
        assert_eq!(
            measure_allocations(|| quote =
                Some(LoweringLookupStorageQuote::for_graph(&ir, &validated, &paths).unwrap()))
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let mut owner = None;
        let info = measure_allocations(|| {
            owner = Some(PrimaryLookups::new(&ir, &validated, &paths).unwrap())
        });
        let mut owner = owner.unwrap();
        assert!(info.bytes_max <= quote.construction_backing_bound().get());
        assert_eq!(
            info.bytes_current,
            i64::try_from(owner.storage_backing_bytes().unwrap().get()).unwrap()
        );
        assert_eq!(
            owner.storage_backing_bytes().unwrap(),
            quote.live_backing_bound()
        );
        let comp: HashMap<_, _> = paths
            .edges()
            .iter()
            .filter(|e| e.compensation() != FrameCount::ZERO)
            .map(|e| (e.edge(), e.compensation()))
            .collect();
        let conv: HashMap<_, _> = validated
            .conversions()
            .iter()
            .map(|e| (e.edge, e.conversion))
            .collect();
        let mut incoming: HashMap<_, Vec<_>> = HashMap::new();
        for edge in ir.edges() {
            incoming
                .entry(edge.to())
                .or_default()
                .push((edge.id(), edge.from().0, edge.from().1));
        }
        for values in incoming.values_mut() {
            values.sort_by_key(|(edge, source, _)| (*source, *edge));
        }
        let mut slot_values = HashMap::new();
        assert_eq!(
            measure_allocations(|| {
                for edge in ir.edges() {
                    assert_eq!(owner.compensation.get(&edge.id()), comp.get(&edge.id()));
                    assert_eq!(owner.converted.get(&edge.id()), conv.get(&edge.id()));
                    assert_eq!(
                        owner.edges_into.get(&edge.to()).unwrap(),
                        incoming.get(&edge.to()).map(Vec::as_slice)
                    );
                }
                for (index, node) in ir.nodes().iter().enumerate() {
                    assert!(owner.node_slots.get(&node.id()).is_none());
                    let slot = NodeSlot::new(index * 7 + 3);
                    assert_eq!(owner.node_slots.insert(node.id(), slot).unwrap(), None);
                    assert_eq!(owner.node_slots.get(&node.id()), Some(&slot));
                    let next = NodeSlot::new(index * 11 + 5);
                    assert_eq!(
                        owner.node_slots.insert(node.id(), next).unwrap(),
                        Some(slot)
                    );
                }
            })
            .count_total,
            0
        );
        for (index, node) in ir.nodes().iter().enumerate() {
            slot_values.insert(node.id(), NodeSlot::new(index * 11 + 5));
        }
        let mut old: Vec<_> = slot_values.into_iter().collect();
        old.sort_by_key(|(id, _)| *id);
        assert_eq!(owner.node_slots.into_entries().collect::<Vec<_>>(), old);
    }
}
#[test]
fn every_primary_reservation_refuses_once_and_sticky_without_retained_owners() {
    use crate::compile::storage::faults;
    for ir in [
        post_lowering_tests::fixture(2, false, false, false),
        fork(false),
    ] {
        let (validated, paths) = analyzed(&ir);
        let mut roles = vec![];
        if paths
            .edges()
            .iter()
            .any(|e| e.compensation() != FrameCount::ZERO)
        {
            roles.push("compensation index");
        }
        if !ir.edges().is_empty() {
            roles.extend(["incoming sort rows", "incoming groups", "incoming payload"]);
        }
        if !validated.conversions().is_empty() {
            roles.push("conversion index");
        }
        if !ir.nodes().is_empty() {
            roles.extend([
                "buffer slot index",
                "state slot index",
                "prepared slot index",
            ]);
        }
        for once in [false, true] {
            for rank in 0..=roles.len() {
                let mut result = None;
                let info = measure_allocations(|| {
                    result = Some(if once {
                        faults::once_after(PreparationStage::LoweringLookup, rank, || {
                            PrimaryLookups::new(&ir, &validated, &paths)
                        })
                    } else {
                        faults::after(PreparationStage::LoweringLookup, rank, || {
                            PrimaryLookups::new(&ir, &validated, &paths)
                        })
                    })
                });
                match result.unwrap() {
                    Ok(owner) => {
                        assert_eq!(rank, roles.len());
                        assert_eq!(
                            info.bytes_current,
                            i64::try_from(owner.storage_backing_bytes().unwrap().get()).unwrap()
                        );
                    }
                    Err(error) => {
                        assert_eq!(
                            error,
                            PreparationStorageError::Allocation {
                                stage: PreparationStage::LoweringLookup,
                                role: roles[rank]
                            }
                        );
                        assert_eq!(info.bytes_current, 0);
                    }
                }
            }
        }
    }
}
#[test]
fn empty_quotes_foreign_updates_and_invalid_ranges_fail_explicitly() {
    let none = PreparationEntries::new(0);
    assert_eq!(
        measure_allocations(|| assert_eq!(
            LoweringLookupStorageQuote::for_shape(LoweringLookupShape::new(none, none, none, none))
                .unwrap()
                .live_backing_bound(),
            PreparedBytes::NONE
        ))
        .count_total,
        0
    );
    assert!(matches!(
        LoweringLookupStorageQuote::for_shape(LoweringLookupShape::new(
            PreparationEntries::new(usize::MAX),
            none,
            none,
            none
        )),
        Err(PreparationStorageError::Layout {
            stage: PreparationStage::LoweringLookup
        })
    ));
    let ir = fork(false);
    let (validated, paths) = analyzed(&ir);
    let mut owner = PrimaryLookups::new(&ir, &validated, &paths).unwrap();
    assert!(matches!(
        owner
            .slots
            .insert(NodeId::new(u32::MAX), BufferSlot::new(0)),
        Err(PreparationStorageError::Capacity {
            stage: PreparationStage::LoweringLookup,
            role: "buffer slot index"
        })
    ));
    let target = owner.edges_into.groups[0].target;
    owner.edges_into.groups[0].end = PreparationEntries::new(usize::MAX);
    assert!(matches!(
        owner.edges_into.get(&target),
        Err(PreparationStorageError::Capacity {
            stage: PreparationStage::LoweringLookup,
            role: "incoming ranges"
        })
    ));
}
fn voice_channel(voices: u32) -> GraphIr {
    GraphIr::builder()
        .declaring(PlanDeclarations {
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(voices),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(voices),
            voices_per_instrument: crate::quantities::VoiceCount::measured(voices),
            ..PlanDeclarations::default()
        })
        .node(
            NodeId::new(31),
            IrNodeKind::Sine {
                frequency: crate::quantities::Hertz::new(317.0).unwrap(),
                amplitude: crate::quantities::Amplitude::UNITY,
            },
            crate::ir::ExecutionScope::Voice,
        )
        .node(
            NodeId::new(11),
            IrNodeKind::Channel {
                fader: crate::quantities::Amplitude::UNITY,
                pan: crate::controller::BipolarValue::new(0.0).unwrap(),
                muted: false,
            },
            crate::ir::ExecutionScope::Channel(crate::ir::ChannelTag::FIRST),
        )
        .node(
            NodeId::new(3),
            IrNodeKind::Output,
            crate::ir::ExecutionScope::Global,
        )
        .connect(
            (NodeId::new(31), PortId::FIRST),
            (NodeId::new(11), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(11), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .build()
        .unwrap()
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
                level: crate::quantities::Amplitude::UNITY,
            },
        ),
        (2, IrNodeKind::FeedbackDelay),
        (3, IrNodeKind::Mix),
        (4, IrNodeKind::Output),
    ] {
        b = b.node(NodeId::new(id), kind, crate::ir::ExecutionScope::Global);
    }
    for (a, z) in [(1, 3), (2, 3), (3, 2), (3, 4)] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
fn missing_tuning() -> GraphIr {
    let voice = crate::ir::ExecutionScope::Voice;
    GraphIr::builder()
        .declaring(PlanDeclarations {
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(3),
            voices_per_instrument: crate::quantities::VoiceCount::measured(3),
            ..PlanDeclarations::default()
        })
        .node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: crate::quantities::Hertz::new(317.0).unwrap(),
                amplitude: crate::quantities::Amplitude::UNITY,
            },
            voice,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Envelope {
                attack: crate::quantities::Seconds::ZERO,
                decay: crate::quantities::Seconds::ZERO,
                sustain: crate::quantities::NormalizedValue::FULL,
                release: crate::quantities::Seconds::ZERO,
                velocity_sensitivity: crate::quantities::NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            voice,
        )
        .node(NodeId::new(3), IrNodeKind::Amplifier, voice)
        .node(
            NodeId::new(4),
            IrNodeKind::Output,
            crate::ir::ExecutionScope::Global,
        )
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), crate::node::AMPLIFIER_CONTROL),
            crate::ir::SignalDomain::Control,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
#[test]
fn real_compiler_lookup_refusals_return_estimated_report_and_drop_every_owner() {
    use crate::compile::storage::faults;
    let config = RenderConfig::new(post_lowering_tests::profile());
    for ir in [
        fork(false),
        post_lowering_tests::fixture(2, false, false, false),
    ] {
        let (validated, paths) = analyzed(&ir);
        let count = usize::from(
            paths
                .edges()
                .iter()
                .any(|e| e.compensation() != FrameCount::ZERO),
        ) + 3
            + usize::from(!validated.conversions().is_empty())
            + 3;
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
            Some(crate::plan::PlanId::FILL)
        });
        assert!(baseline.plan().is_ok());
        for once in [false, true] {
            for rank in 0..=count {
                let info = measure_allocations(|| {
                    let body = || {
                        compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(crate::plan::PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::LoweringLookup, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringLookup, rank, body)
                    };
                    if rank == count {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::LoweringLookup,
                                    ..
                                }
                            ))
                        ));
                        assert!(
                            !outcome
                                .warnings()
                                .iter()
                                .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
                        );
                    }
                });
                assert_eq!(info.bytes_current, 0);
            }
        }
    }
}

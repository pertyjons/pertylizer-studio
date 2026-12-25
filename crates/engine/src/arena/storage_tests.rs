use super::*;
use crate::{
    compile::{RenderConfig, compile_with},
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    quantities::{Amplitude, ChannelLayout, Gain, SampleRate},
    tests::render_allocation::measure_allocations,
    time::FrameCount,
};
fn graph(links: u32, branched: bool) -> GraphIr {
    let mut builder = GraphIr::builder().node(
        NodeId::new(0),
        IrNodeKind::Constant {
            level: Amplitude::UNITY,
        },
        ExecutionScope::Global,
    );
    for i in 1..=links {
        builder = builder
            .node(
                NodeId::new(i),
                IrNodeKind::Gain {
                    factor: Gain::new(0.5).unwrap(),
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(i - 1), PortId::FIRST),
                (NodeId::new(i), PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    let out = links + 10;
    if branched {
        builder = builder
            .node(
                NodeId::new(links + 1),
                IrNodeKind::Gain {
                    factor: Gain::new(0.25).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(links + 2),
                IrNodeKind::Mix,
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(0), PortId::FIRST),
                (NodeId::new(links + 1), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(links), PortId::FIRST),
                (NodeId::new(links + 2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(links + 1), PortId::FIRST),
                (NodeId::new(links + 2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(links + 2), PortId::FIRST),
                (NodeId::new(out), PortId::FIRST),
                SignalDomain::Audio,
            );
    } else {
        builder = builder.connect(
            (NodeId::new(links), PortId::FIRST),
            (NodeId::new(out), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder
        .node(NodeId::new(out), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap()
}
fn schedule(links: u32, branched: bool, layout: ChannelLayout) -> crate::plan::CompiledPlan {
    let profile = crate::profile::HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        layout,
    )
    .unwrap();
    compile_with(
        &graph(links, branched),
        &RenderConfig::new(profile),
        ArenaPolicy::NoReuse,
    )
    .into_plan()
    .unwrap()
}
fn witness(ops: &[PlanOp], widths: &[usize], policy: ArenaPolicy, tapped: &[usize]) {
    let old = storage_original::assign_original(ops, widths, policy, tapped);
    let mut quote = None;
    let info = measure_allocations(|| {
        quote = Some(ArenaStorageQuote::for_buffers(PreparationEntries::new(widths.len())).unwrap())
    });
    assert_eq!(info.count_total, 0);
    let quote = quote.unwrap();
    let mut assignment = None;
    let info =
        measure_allocations(|| assignment = Some(assign(ops, widths, policy, tapped).unwrap()));
    let assignment = assignment.unwrap();
    assert_eq!(assignment, old);
    assert_eq!(assignment.regions.capacity(), assignment.regions.len());
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        info.bytes_current,
        i64::try_from(assignment.storage_backing_bytes().unwrap().get()).unwrap()
    );
    assert!(assignment.storage_backing_bytes().unwrap() <= quote.retained_backing_bound());
    let mut new_ops = ops.to_vec();
    let mut old_ops = ops.to_vec();
    rewrite(&mut new_ops, &assignment.mapping, &assignment.regions);
    storage_original::rewrite(&mut old_ops, &old.mapping, &old.regions);
    assert_eq!(new_ops, old_ops);
    let overlap = overlapping_chains(&assignment).unwrap();
    let old_overlap = storage_original::overlapping_chains(&old);
    assert_eq!(overlap.map(|(a, b)| (a.clone(), b.clone())), old_overlap);
}
#[test]
fn actual_arena_records_members_regions_and_backing_match_parent_for_compiled_schedules() {
    for links in [0, 1, 2, 17, 127] {
        for branched in [false, true] {
            let plan = schedule(links, branched, ChannelLayout::Stereo);
            let widths: Vec<_> = plan
                .regions()
                .iter()
                .map(|region| region.length())
                .collect();
            assert!(widths.contains(&64));
            assert!(widths.contains(&128));
            for policy in [ArenaPolicy::Reuse, ArenaPolicy::NoReuse] {
                for taps in [
                    vec![],
                    vec![0],
                    (0..widths.len()).collect(),
                    vec![usize::MAX],
                ] {
                    witness(plan.ops(), &widths, policy, &taps);
                }
            }
        }
    }
    for policy in [ArenaPolicy::Reuse, ArenaPolicy::NoReuse] {
        witness(&[], &[], policy, &[]);
        witness(&[], &[64, 128, 64, 256, 128], policy, &[]);
        witness(
            &[PlanOp::Output {
                source: BufferSlot::new(99),
            }],
            &[],
            policy,
            &[],
        );
    }
}
#[test]
fn every_actual_arena_reservation_fault_releases_backing_and_keeps_compiler_report() {
    let plan = schedule(4, true, ChannelLayout::Stereo);
    let widths: Vec<_> = plan
        .regions()
        .iter()
        .map(|region| region.length())
        .collect();
    for policy in [ArenaPolicy::Reuse, ArenaPolicy::NoReuse] {
        let mut terminal = None;
        for after in 0..widths.len() + 30 {
            let mut result = None;
            let info = measure_allocations(|| {
                result = Some(crate::compile::storage::faults::after(
                    PreparationStage::Arena,
                    after,
                    || assign(plan.ops(), &widths, policy, &[]),
                ))
            });
            match result.unwrap() {
                Err(PreparationStorageError::Allocation {
                    stage: PreparationStage::Arena,
                    ..
                }) => {
                    assert_eq!(info.count_total, u64::try_from(after).unwrap());
                    assert_eq!(info.count_current, 0);
                    assert_eq!(info.bytes_current, 0);
                }
                Ok(_) => {
                    terminal = Some(after);
                    break;
                }
                other => panic!("unexpected reservation result: {other:?}"),
            }
        }
        assert!(terminal.is_some_and(|count| count > widths.len()));
    }
    let profile = crate::profile::HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let ir = graph(2, true);
    let outcome = crate::compile::storage::faults::after(PreparationStage::Arena, 0, || {
        crate::compile::compile(&ir, &RenderConfig::new(profile))
    });
    assert!(outcome.report().arena_is_estimated());
    assert!(matches!(
        outcome.plan(),
        Err(crate::diagnostics::CompileError::PreparationStorage(
            PreparationStorageError::Allocation {
                stage: PreparationStage::Arena,
                ..
            }
        ))
    ));
}
#[test]
fn wrong_grants_full_holes_and_overlap_workspace_refuse_without_leaking() {
    for nonempty in [false, true] {
        let info = measure_allocations(|| {
            assert!(matches!(
                STORAGE.reserve_with::<u64>(1, "grant", |out, n| {
                    out.try_reserve_exact(n + 1)?;
                    if nonempty {
                        out.push(1);
                    }
                    Ok(())
                }),
                Err(PreparationStorageError::Capacity { .. })
            ))
        });
        assert_eq!(info.bytes_current, 0);
    }
    assert!(ArenaStorageQuote::for_buffers(PreparationEntries::new(usize::MAX)).is_err());
    let mut free = FreeList::default();
    let info = measure_allocations(|| {
        assert!(matches!(
            free.release(BufferRegion::raw(0, 64)),
            Err(PreparationStorageError::Capacity { .. })
        ))
    });
    assert_eq!(info.count_total, 0);
    let assignment = Assignment {
        regions: vec![BufferRegion::raw(0, 64)],
        mapping: vec![],
        chains: vec![Chain {
            first: 0,
            last: 2,
            slot: BufferSlot::new(0),
            region: BufferRegion::raw(0, 64),
            members: vec![0],
        }],
    };
    let mut order = Vec::new();
    let mut live = Vec::new();
    assert!(overlap_indices(&assignment, &mut order, &mut live).is_err());
    let mut assignment = assignment;
    assignment.chains.push(Chain {
        first: 0,
        last: 2,
        slot: BufferSlot::new(0),
        region: BufferRegion::raw(32, 64),
        members: vec![1],
    });
    let expected = storage_original::overlapping_chains(&assignment).unwrap();
    let mut found = None;
    let info = measure_allocations(|| found = Some(overlapping_chains(&assignment).unwrap()));
    assert_eq!(info.count_total, 2);
    assert_eq!(info.bytes_current, 0);
    let (first, second) = found.unwrap().unwrap();
    assert_eq!((first, second), (&expected.0, &expected.1));
}

#[test]
fn sparse_first_input_and_mixed_width_holes_and_control_reads_match_original() {
    let plan = schedule(1, false, ChannelLayout::Stereo);
    let template = plan
        .ops()
        .iter()
        .find_map(|op| {
            if let PlanOp::Node(step) = op {
                Some(step)
            } else {
                None
            }
        })
        .unwrap();
    let widths = [128, 64, 64, 64, 128, 64, 64];
    let make = |out: usize, input: Option<usize>, in_place| {
        let mut inputs = [None; MAX_INPUTS];
        inputs[1] = input.map(BufferSlot::new);
        PlanOp::Node(
            crate::plan::NodeStep::new(
                crate::node::kernels::GAIN,
                template.node(),
                template.prepared(),
                BufferSlot::new(out),
                if widths[out] == 64 {
                    ChannelLayout::Mono
                } else {
                    ChannelLayout::Stereo
                },
                inputs,
                in_place,
            )
            .unwrap(),
        )
    };
    let output = |source| PlanOp::Output {
        source: BufferSlot::new(source),
    };
    let ops = vec![
        make(0, None, false),
        make(1, None, false),
        output(0),
        make(2, None, false),
        make(3, None, false),
        output(2),
        output(1),
        make(4, None, false),
        output(4),
        make(5, Some(4), true),
        output(5),
        make(6, Some(5), true),
        output(6),
    ];
    for policy in [ArenaPolicy::Reuse, ArenaPolicy::NoReuse] {
        witness(&ops, &widths, policy, &[]);
        witness(&ops, &widths, policy, &[0, 2]);
    }
    let assigned = assign(&ops, &widths, ArenaPolicy::Reuse, &[]).unwrap();
    assert_eq!(
        assigned.regions[assigned.mapping[2].index()],
        BufferRegion::raw(0, 64)
    );
    assert_eq!(
        assigned.regions[assigned.mapping[3].index()],
        BufferRegion::raw(64, 64)
    );
    assert_eq!(
        assigned.regions[assigned.mapping[4].index()],
        BufferRegion::raw(0, 128)
    );
    assert_eq!(assigned.mapping[0], assigned.mapping[4]);
    assert_ne!(assigned.mapping[4], assigned.mapping[5]);
    assert_eq!(assigned.mapping[5], assigned.mapping[6]);
    let control = vec![
        make(0, None, false),
        make(1, Some(0), true),
        PlanOp::Modulate(crate::plan::ModulationStep::new(
            BufferSlot::new(0),
            0,
            1.0,
            true,
        )),
        PlanOp::FeedbackWrite {
            node: template.node(),
            source: BufferSlot::new(1),
        },
    ];
    for policy in [ArenaPolicy::Reuse, ArenaPolicy::NoReuse] {
        witness(&control, &widths[..2], policy, &[]);
    }
}
#[test]
fn arena_refusal_rebuilds_matching_preflight_advisories_without_partial_conversions() {
    use crate::diagnostics::CompileWarning;
    use crate::profile::{CostBudget, HostProfile, RenderLimits};
    use crate::quantities::CostRatio;
    use crate::report::{Fit, ResourceField};
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let l = profile.limits();
    let limits = RenderLimits::new(
        l.stream(),
        l.graph(),
        l.voices(),
        l.events(),
        l.observation(),
        l.mixing(),
        l.memory(),
        l.script(),
        l.recording(),
        CostBudget::new(CostRatio::limit(1e-9).unwrap()).unwrap(),
    )
    .unwrap();
    let profile = HostProfile::new(profile.capabilities(), limits).unwrap();
    let ir = graph(2, true);
    let outcome = crate::compile::storage::faults::after(PreparationStage::Arena, 0, || {
        crate::compile::compile(&ir, &RenderConfig::new(profile))
    });
    assert!(matches!(
        outcome.plan(),
        Err(crate::diagnostics::CompileError::PreparationStorage(
            PreparationStorageError::Allocation {
                stage: PreparationStage::Arena,
                ..
            }
        ))
    ));
    let row = outcome
        .report()
        .row(ResourceField::PredictedQuantumCostRatio)
        .unwrap();
    assert_eq!(row.fit(), Fit::Exceeds);
    assert!(outcome.warnings().iter().any(|warning|matches!(warning,CompileWarning::AdvisoryBudgetExceeded {field,predicted,permitted,contributor} if *field==row.field() && *predicted==row.requested() && *permitted==row.available() && *contributor==row.contributor())));
    assert!(
        !outcome
            .warnings()
            .iter()
            .any(|warning| matches!(warning, CompileWarning::ConversionInserted { .. }))
    );
}

fn special_schedule(feedback: bool) -> crate::plan::CompiledPlan {
    let mut builder = GraphIr::builder();
    if feedback {
        builder = builder.declaring(crate::ir::PlanDeclarations {
            compensation: crate::latency::CompensationPolicy::Decline,
            ..crate::ir::PlanDeclarations::default()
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
                (NodeId::new(a), PortId::FIRST),
                (NodeId::new(b), PortId::FIRST),
                SignalDomain::Audio,
            );
        }
    } else {
        let program = crate::script::ScriptIdentity::new(
            NodeId::new(4),
            crate::script::ScriptStateId::new(11),
            crate::script::ProjectSeed::new(12),
        )
        .compile_control("out = 0.25", SampleRate::new(48_000.0).unwrap(), &[])
        .unwrap();
        builder = builder.script(program, ExecutionScope::Global);
        for (id, kind) in [
            (
                1,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
            ),
            (
                2,
                IrNodeKind::Trim {
                    level: Amplitude::UNITY,
                },
            ),
            (3, IrNodeKind::Output),
        ] {
            builder = builder.node(NodeId::new(id), kind, ExecutionScope::Global);
        }
        for (a, b) in [(1, 2), (2, 3)] {
            builder = builder.connect(
                (NodeId::new(a), PortId::FIRST),
                (NodeId::new(b), PortId::FIRST),
                SignalDomain::Audio,
            );
        }
        builder = builder.modulate(
            (NodeId::new(4), PortId::FIRST),
            (NodeId::new(2), crate::ir::ParameterId::FIRST),
            crate::ir::ModulationDepth::new(crate::ir::ModulationUnit::Decibels, 1.0).unwrap(),
        );
    }
    let profile = crate::profile::HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap();
    compile_with(
        &builder.build().unwrap(),
        &RenderConfig::new(profile),
        ArenaPolicy::NoReuse,
    )
    .into_plan()
    .unwrap()
}
#[test]
fn actual_feedback_and_modulation_schedules_keep_original_arena_liveness() {
    for feedback in [false, true] {
        let plan = special_schedule(feedback);
        let widths: Vec<_> = plan
            .regions()
            .iter()
            .map(|region| region.length())
            .collect();
        assert!(plan.ops().iter().any(|op| if feedback {
            matches!(op, PlanOp::FeedbackWrite { .. })
        } else {
            matches!(op, PlanOp::Modulate(_))
        }));
        for policy in [ArenaPolicy::Reuse, ArenaPolicy::NoReuse] {
            witness(plan.ops(), &widths, policy, &[]);
        }
    }
}

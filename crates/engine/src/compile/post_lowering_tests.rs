//! Parent algorithms remain separate from checked materialization.
use super::*;
use crate::{
    compile::storage::{
        PostLoweringStorageQuote, PreparationStage, PreparationStorageError, faults,
    },
    ir::{ExecutionScope, SignalDomain},
    quantities::{Amplitude, DelayFeedback, DelayTime, NormalizedValue, SampleRate},
    tests::render_allocation::measure_allocations,
};
pub(crate) fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}
pub(crate) fn fixture(scripts: usize, reverse: bool) -> GraphIr {
    let declarations = PlanDeclarations {
        note_producers: vec![
            crate::ir::NoteProducerDeclaration {
                compiled: reverse,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: if reverse {
                    EventCount::NONE
                } else {
                    EventCount::measured(2)
                },
            },
            crate::ir::NoteProducerDeclaration {
                compiled: !reverse,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: if reverse {
                    EventCount::measured(3)
                } else {
                    EventCount::NONE
                },
            },
        ],
        authored_sources: vec![crate::ir::AuthoredSourceDeclaration {
            producer: crate::identity::ProducerId::new(u16::from(reverse)),
            destination_occupancy: EventCount::measured(1),
            retained_future: EventCount::measured(1),
            simultaneous_holds: EventCount::measured(1),
        }],
        held_notes: HeldNoteCount::measured(5),
        ..PlanDeclarations::default()
    };
    let global = ExecutionScope::Global;
    let mut builder = GraphIr::builder().declaring(declarations).node(
        NodeId::new(1),
        IrNodeKind::Constant {
            level: Amplitude::UNITY,
        },
        global,
    );
    for id in 2..=4 {
        builder = builder.node(
            NodeId::new(id),
            IrNodeKind::Trim {
                level: Amplitude::UNITY,
            },
            global,
        );
    }
    builder = builder
        .node(
            NodeId::new(5),
            IrNodeKind::Delay {
                sync_division: None,
                mode: crate::inserts::DelayMode::Mono,
                time_left: DelayTime::new(0.001).unwrap(),
                time_right: DelayTime::new(0.002).unwrap(),
                feedback: DelayFeedback::new(0.3).unwrap(),
                mix: NormalizedValue::FULL,
                tone: NormalizedValue::FULL,
            },
            global,
        )
        .node(NodeId::new(6), IrNodeKind::Output, global);
    for a in 1..6 {
        builder = builder.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(a + 1), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    for index in 0..scripts {
        let program = crate::script::ScriptIdentity::new(
            NodeId::new(100 + u32::try_from(index).unwrap()),
            crate::script::ScriptStateId::new(9),
            crate::script::ProjectSeed::new(11),
        )
        .compile_control("out = accum(0.25)", SampleRate::new(48_000.0).unwrap(), &[])
        .unwrap();
        builder = builder.script(program, global);
    }
    builder.build().unwrap()
}
fn lowered(ir: &GraphIr, profile: &HostProfile) -> (Lowered, crate::latency::PathLatencies) {
    let validated = validate(ir, profile.capabilities().channel_layout()).unwrap();
    let paths = crate::latency::analyze(
        ir,
        validated.order(),
        profile.capabilities().sample_rate(),
        ir.declarations().compensation,
    )
    .unwrap();
    let lowered = lower(
        ir,
        profile,
        &validated,
        &mut vec![],
        ArenaPolicy::Reuse,
        &paths,
        PlanPreparation {
            id: crate::plan::PlanId::FILL,
            sampler_maps: vec![],
            sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
        },
    )
    .unwrap();
    (lowered, paths)
}

#[test]
fn full_tail_matches_parent_scripts_and_producer_order() {
    let p = profile();
    for scripts in [0, 1, 3] {
        for reverse in [false, true] {
            let ir = fixture(scripts, reverse);
            let (a, paths) = lowered(&ir, &p);
            let (b, oldpaths) = lowered(&ir, &p);
            assert_eq!(
                post_lowering::prepare(a, &ir, &p, paths),
                post_lowering_original::prepare_original(b, &ir, &p, oldpaths)
            );
        }
    }
}
#[test]
fn tail_quote_allocates_nothing_and_bounds_all_incremental_backing() {
    let p = profile();
    for scripts in [0, 3] {
        let ir = fixture(scripts, false);
        let (a, paths) = lowered(&ir, &p);
        let mut quote = None;
        assert_eq!(
            measure_allocations(|| quote = Some(PostLoweringStorageQuote::for_graph(&ir).unwrap()))
                .count_total,
            0
        );
        let quote = quote.unwrap();
        let mut result = None;
        let info = measure_allocations(|| {
            result = Some(post_lowering::prepare(a, &ir, &p, paths).unwrap())
        });
        let plan = result.unwrap();
        // Input lowering/path owners predate measurement and are moved unchanged.
        assert_eq!(
            i64::try_from(plan.post_lowering_storage_bytes().unwrap().get()).unwrap(),
            info.bytes_current
        );
        assert!(info.bytes_max <= quote.construction_backing_bound().get());
        assert!(plan.post_lowering_storage_bytes().unwrap() <= quote.retained_backing_bound());
    }
}
#[test]
fn every_tail_reservation_refuses_with_exact_report_then_first_success() {
    let p = profile();
    let config = RenderConfig::new(p);
    for scripts in [0, 3] {
        let ir = fixture(scripts, false);
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
            Some(crate::plan::PlanId::FILL)
        });
        let mut roles = vec![];
        for rank in 0..100 {
            let mut outcome = None;
            let _info = measure_allocations(|| {
                outcome = Some(faults::after(PreparationStage::Finalization, rank, || {
                    compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                        Some(crate::plan::PlanId::FILL)
                    })
                }))
            });
            let outcome = outcome.unwrap();
            assert_eq!(outcome.report(), baseline.report());
            assert_eq!(outcome.warnings(), baseline.warnings());
            match &outcome.plan {
                Err(CompileError::PreparationStorage(PreparationStorageError::Allocation {
                    stage: PreparationStage::Finalization,
                    role,
                })) => {
                    roles.push(*role);
                }
                Ok(_) => {
                    assert_eq!(outcome, baseline);
                    break;
                }
                other => panic!("unexpected tail result: {other:?}"),
            }
            drop(outcome);
            assert!(rank < 99, "never reached first success");
        }
        assert!(roles.contains(&"note ranges"));
        let mut expected = vec!["note ranges", "note holds", "authored sources"];
        if scripts > 0 {
            expected.push("prepared Scripts");
            for _ in 0..scripts {
                expected.extend(["Script bytecode", "Script constants"]);
            }
        }
        assert_eq!(roles, expected);
        assert!(roles.contains(&"note holds"));
        assert!(roles.contains(&"authored sources"));
        if scripts > 0 {
            assert!(roles.contains(&"prepared Scripts"));
            assert!(roles.contains(&"Script bytecode"));
            assert!(roles.contains(&"Script constants"));
        }
    }
}
#[test]
fn every_tail_fault_frees_inherited_candidate_and_all_new_partial_owners() {
    let p = profile();
    for scripts in [0, 3] {
        let ir = fixture(scripts, false);
        let (a, paths) = lowered(&ir, &p);
        let disposed = measure_allocations(|| drop((a, paths))).bytes_current;
        let mut roles = vec![];
        for rank in 0..100 {
            let (a, paths) = lowered(&ir, &p);
            let mut result = None;
            let info = measure_allocations(|| {
                result = Some(faults::after(PreparationStage::Finalization, rank, || {
                    post_lowering::prepare(a, &ir, &p, paths)
                }))
            });
            match result.unwrap() {
                Err(CompileError::PreparationStorage(PreparationStorageError::Allocation {
                    stage: PreparationStage::Finalization,
                    role,
                })) => {
                    roles.push(role);
                    assert_eq!(
                        info.bytes_current, disposed,
                        "leaked partial owner at {role}"
                    );
                }
                Ok(_) => {
                    break;
                }
                other => panic!("unexpected {other:?}"),
            }
            assert!(rank < 99, "never reached success");
        }
        let mut expected = vec!["note ranges", "note holds", "authored sources"];
        if scripts > 0 {
            expected.push("prepared Scripts");
            for _ in 0..scripts {
                expected.extend(["Script bytecode", "Script constants"]);
            }
        }
        assert_eq!(roles, expected);
    }
}

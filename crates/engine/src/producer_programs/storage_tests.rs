use super::*;
use crate::{
    compile::{
        RenderConfig, compile,
        post_lowering_tests::{fixture, profile},
        storage::{PreparationEntries, PreparationStorageError, faults},
    },
    ir::{NodeId, RuntimeParameterEntry, RuntimeProgramId, parameters},
    quantities::ParameterValue,
    tests::render_allocation::measure_allocations,
    time::FrameCount,
};
fn program(
    id: u32,
    node: u32,
    parameter: crate::ir::ParameterId,
    value: f32,
) -> RuntimeParameterProgram {
    RuntimeParameterProgram::new(
        RuntimeProgramId::new(id),
        FrameCount::new(128),
        vec![RuntimeParameterEntry::new(
            NodeId::new(node),
            parameter,
            FrameCount::new(0),
            ParameterValue::new(value).unwrap(),
        )],
    )
    .unwrap()
}
#[test]
fn producer_records_errors_and_all_allocations_match_parent() {
    let p = profile();
    let config = RenderConfig::new(p);
    let plan = compile(&fixture(0, false, false, false), &config)
        .into_plan()
        .unwrap();
    let good = fixture(0, true, true, false).declarations().clone();
    let mut cases = vec![PlanDeclarations::default(), good.clone()];
    let mut duplicate = good.clone();
    duplicate
        .runtime_parameters
        .push(duplicate.runtime_parameters[0].clone());
    cases.push(duplicate);
    let mut duplicate = good.clone();
    duplicate
        .internal_producers
        .push(duplicate.internal_producers[0]);
    cases.push(duplicate);
    for (node, parameter, value) in [
        (999, parameters::TRIM_LEVEL, 1.0),
        (2, parameters::TRIM_LEVEL, -1.0),
        (1, parameters::TRIM_LEVEL, 1.0),
    ] {
        let mut d = good.clone();
        d.runtime_parameters = vec![program(1, node, parameter, value)];
        cases.push(d);
    }
    let mut overlap = good.clone();
    overlap.runtime_parameters = vec![
        program(2, 2, parameters::TRIM_LEVEL, 1.0),
        program(3, 2, parameters::TRIM_LEVEL, 0.5),
    ];
    cases.push(overlap);
    let scheduled = PreparationEntries::new(
        plan.ops()
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count(),
    );
    for d in cases {
        let expected = ProducerPrograms::prepare_original(&d, &plan);
        let mut quote = None;
        assert_eq!(
            measure_allocations(|| quote =
                Some(storage::ProducerStorageQuote::for_declarations(&d, scheduled).unwrap()))
            .count_total,
            0
        );
        let mut actual = None;
        let info = measure_allocations(|| actual = Some(ProducerPrograms::prepare(&d, &plan)));
        let actual = actual.unwrap();
        assert_eq!(actual, expected);
        assert!(info.bytes_max <= quote.unwrap().construction_backing_bound().get());
        if let Ok(programs) = actual {
            assert_eq!(
                info.bytes_current,
                i64::try_from(programs.storage_backing_bytes().unwrap().get()).unwrap()
            );
            assert!(
                programs.storage_backing_bytes().unwrap()
                    <= quote.unwrap().retained_backing_bound()
            );
        } else {
            assert_eq!(info.bytes_current, 0);
        }
    }
}
#[test]
fn every_nested_producer_reservation_drops_partial_owners_and_success_is_exact() {
    let config = RenderConfig::new(profile());
    let ir = fixture(0, true, true, true);
    let plan = compile(&fixture(0, false, false, false), &config)
        .into_plan()
        .unwrap();
    let baseline = ProducerPrograms::prepare_original(ir.declarations(), &plan).unwrap();
    let mut roles = vec![];
    for rank in 0..100 {
        let mut result = None;
        let info = measure_allocations(|| {
            result = Some(faults::after(PreparationStage::Finalization, rank, || {
                ProducerPrograms::prepare(ir.declarations(), &plan)
            }))
        });
        match result.unwrap() {
            Err(CompileError::PreparationStorage(PreparationStorageError::Allocation {
                stage: PreparationStage::Finalization,
                role,
            })) => {
                roles.push(role);
                assert_eq!(info.bytes_current, 0);
            }
            Ok(actual) => {
                assert_eq!(actual, baseline);
                break;
            }
            other => panic!("unexpected producer result {other:?}"),
        }
        assert!(rank < 99, "did not reach success");
    }
    for role in [
        "producer affected nodes",
        "producer preceding writers",
        "parameter programs",
        "parameter declaration references",
        "producer claimed targets",
        "producer parameter slots",
        "producer target scratch",
        "producer retained targets",
        "runtime parameter entries",
        "internal declaration references",
        "internal programs",
    ] {
        assert!(roles.contains(&role), "missing {role}");
    }
    assert_eq!(roles, EXPECTED_ROLES);
}
#[test]
fn runtime_quotes_exact_arrays_initial_values_and_every_failure() {
    let config = RenderConfig::new(profile());
    for (authored, internal) in [(false, false), (true, false), (false, true), (true, true)] {
        let plan = compile(&fixture(0, authored, internal, false), &config)
            .into_plan()
            .unwrap();
        let programs = &plan.producer_programs;
        let original = ProducerRuntime::prepare_original(programs);
        let mut quote = None;
        assert_eq!(
            measure_allocations(|| quote = Some(
                storage::ProducerRuntimeStorageQuote::for_counts(
                    PreparationEntries::new(programs.authored.len()),
                    programs.internal_bound
                )
                .unwrap()
            ))
            .count_total,
            0
        );
        let mut runtime = None;
        let info =
            measure_allocations(|| runtime = Some(ProducerRuntime::prepare(programs).unwrap()));
        let runtime = runtime.unwrap();
        assert_eq!(format!("{runtime:?}"), format!("{original:?}"));
        assert_eq!(
            runtime.storage_backing_bytes().unwrap(),
            quote.unwrap().backing_bound()
        );
        assert_eq!(info.bytes_max, quote.unwrap().backing_bound().get());
        assert_eq!(info.bytes_current, i64::try_from(info.bytes_max).unwrap());
        for rank in 0..=usize::from(authored) + usize::from(internal) {
            let mut result = None;
            let info = measure_allocations(|| {
                result = Some(faults::after(
                    PreparationStage::ProducerRuntime,
                    rank,
                    || ProducerRuntime::prepare(programs),
                ))
            });
            if rank == usize::from(authored) + usize::from(internal) {
                assert!(result.unwrap().is_ok());
            } else {
                assert!(matches!(
                    result.unwrap(),
                    Err(PreparationStorageError::Allocation {
                        stage: PreparationStage::ProducerRuntime,
                        ..
                    })
                ));
                assert_eq!(info.bytes_current, 0);
            }
        }
    }
}
#[test]
fn renderer_propagates_runtime_fault_and_drops_every_partial_owner() {
    use crate::{
        identity::IdentityTable,
        render::PreparedRenderer,
        time::{PlanPosition, SampleTime, StreamAnchor, StreamEpoch},
    };
    use std::sync::Arc;
    let plan = Arc::new(
        compile(
            &fixture(0, true, true, false),
            &RenderConfig::new(profile()),
        )
        .into_plan()
        .unwrap(),
    );
    let table = IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
    for rank in 0..2 {
        let mut result = None;
        let info = measure_allocations(|| {
            result = Some(faults::after(
                PreparationStage::ProducerRuntime,
                rank,
                || {
                    PreparedRenderer::prepare_mixed(
                        Arc::clone(&plan),
                        anchor,
                        StreamEpoch::from_raw(1),
                        table.id(),
                    )
                },
            ))
        });
        assert!(matches!(
            result.unwrap(),
            Err(CompileError::PreparationStorage(
                PreparationStorageError::Allocation {
                    stage: PreparationStage::ProducerRuntime,
                    ..
                }
            ))
        ));
        assert_eq!(info.bytes_current, 0);
        assert_eq!(Arc::strong_count(&plan), 1);
    }
    let renderer = PreparedRenderer::prepare_mixed(
        Arc::clone(&plan),
        anchor,
        StreamEpoch::from_raw(1),
        table.id(),
    )
    .unwrap();
    let quote = storage::ProducerRuntimeStorageQuote::for_counts(
        PreparationEntries::new(plan.producer_programs.authored.len()),
        plan.producer_programs.internal_bound,
    )
    .unwrap();
    assert_eq!(
        renderer.producer_runtime_storage_bytes().unwrap(),
        quote.backing_bound()
    );
}
#[test]
fn impossible_layout_quotes_refuse_without_allocation() {
    let d = fixture(0, true, true, false).declarations().clone();
    let info = measure_allocations(|| {
        assert!(matches!(
            storage::ProducerStorageQuote::for_declarations(
                &d,
                PreparationEntries::new(usize::MAX)
            ),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::Finalization
            })
        ))
    });
    assert_eq!(info.count_total, 0);
    let info = measure_allocations(|| {
        assert!(matches!(
            storage::ProducerRuntimeStorageQuote::for_counts(
                PreparationEntries::new(usize::MAX),
                EventCount::NONE
            ),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::ProducerRuntime
            })
        ))
    });
    assert_eq!(info.count_total, 0);
}

/// One entry per positive reserve in the two-program/one-emitter fixture.
pub(crate) const EXPECTED_ROLES: [&str; 15] = [
    "producer affected nodes",
    "producer preceding writers",
    "parameter programs",
    "parameter declaration references",
    "producer claimed targets",
    "producer parameter slots",
    "producer target scratch",
    "producer retained targets",
    "runtime parameter entries",
    "producer parameter slots",
    "producer target scratch",
    "producer retained targets",
    "runtime parameter entries",
    "internal declaration references",
    "internal programs",
];
#[test]
fn missing_schedule_target_keeps_parent_proof_error() {
    let plan = compile(
        &fixture(0, false, false, false),
        &RenderConfig::new(profile()),
    )
    .into_plan()
    .unwrap();
    let target = NodeSlot::new(usize::MAX);
    let n = plan
        .ops()
        .iter()
        .filter(|op| matches!(op, PlanOp::Node(_)))
        .count();
    let actual = prove_downstream(
        &plan,
        target,
        &mut STORAGE.reserve(n, "producer affected nodes").unwrap(),
        &mut STORAGE.reserve(n, "producer preceding writers").unwrap(),
    );
    assert_eq!(
        actual,
        preparation_original::prove_downstream_original(&plan, target)
    );
    assert!(matches!(
        actual,
        Err(CompileError::ProducerProgram {
            reason: "producer target missing from schedule"
        })
    ));
}

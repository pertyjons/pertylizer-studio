use super::*;
use crate::{
    compile::{
        self, ArenaPolicy, CompileOutcome, NativeSamplerBankReservation, RenderConfig,
        lowering_schedule::tests as schedule, lowering_tables::tests as tables,
        post_lowering_tests, storage::faults, warning_storage_original,
    },
    diagnostics::CompileError,
    ir::{ExecutionScope, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId, SignalDomain},
    plan::PlanId,
    profile::{CostBudget, HostProfile, MemoryLimits, RenderLimits},
    quantities::{ChannelLayout, CostRatio, EventCount, HeldNoteCount, PreparedBytes},
    report::Fit,
    script::{ProjectSeed, ScriptIdentity, ScriptStateId},
    tests::render_allocation::measure_allocations,
    time::{FrameCount, PlanPosition},
};
use std::cell::Cell;
#[derive(Clone, Copy)]
enum Budget {
    Normal,
    Advisory,
    ImmutableOne,
    ScratchOne,
}
fn profile(budget: Budget) -> HostProfile {
    let p = post_lowering_tests::profile();
    let l = p.limits();
    let m = l.memory();
    let memory = match budget {
        Budget::ImmutableOne => MemoryLimits::new(
            PreparedBytes::measured(1),
            m.mutable_state_bytes(),
            m.buffer_scratch_bytes(),
        )
        .unwrap(),
        Budget::ScratchOne => MemoryLimits::new(
            m.prepared_immutable_bytes(),
            m.mutable_state_bytes(),
            PreparedBytes::measured(1),
        )
        .unwrap(),
        Budget::Normal | Budget::Advisory => m,
    };
    let cost = if matches!(budget, Budget::Advisory) {
        CostBudget::new(CostRatio::limit(1e-9).unwrap()).unwrap()
    } else {
        l.cost()
    };
    HostProfile::new(
        p.capabilities(),
        RenderLimits::new(
            l.stream(),
            l.graph(),
            l.voices(),
            l.events(),
            l.observation(),
            l.mixing(),
            memory,
            l.script(),
            l.recording(),
            cost,
        )
        .unwrap(),
    )
    .unwrap()
}
fn audio() -> GraphIr {
    let program = ScriptIdentity::new(NodeId::new(30), ScriptStateId::new(1), ProjectSeed::new(2))
        .compile_audio(
            "arr scale = [0, 2, 4, 5, 7, 9, 11]\nout = scale_snap(accum(0.125), scale)",
            profile(Budget::Normal).capabilities().sample_rate(),
            ChannelLayout::Mono,
            &[],
        )
        .unwrap();
    GraphIr::builder()
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(2),
            ..PlanDeclarations::default()
        })
        .script(program, ExecutionScope::Voice)
        .node(NodeId::new(31), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(30), PortId::FIRST),
            (NodeId::new(31), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
fn internal() -> GraphIr {
    let source = post_lowering_tests::fixture(0, false, true, true);
    let mut declarations = source.declarations().clone();
    // This witness drives the internal producer, without an independent authored source.
    declarations.authored_sources.clear();
    let mut builder = GraphIr::builder().declaring(declarations);
    for node in source.nodes() {
        builder = builder.node(node.id(), node.kind(), node.scope());
    }
    for edge in source.edges() {
        builder = builder.connect(edge.from(), edge.to(), edge.domain());
    }
    builder
        .node(
            NodeId::new(5000),
            IrNodeKind::Envelope {
                attack: crate::quantities::Seconds::ZERO,
                decay: crate::quantities::Seconds::ZERO,
                sustain: crate::quantities::NormalizedValue::FULL,
                release: crate::quantities::Seconds::ZERO,
                velocity_sensitivity: crate::quantities::NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .unwrap()
}
fn rendered(plan: crate::plan::CompiledPlan, p: HostProfile, internal: bool) -> Vec<f32> {
    if !internal {
        return crate::offline::render_offline(plan, FrameCount::new(256), PlanPosition::ZERO, &[])
            .unwrap();
    }
    use crate::{
        host::mixed_targets::MixedTargetAdmission,
        quantities::{MidiNote, Velocity},
        render::AudioBlockMut,
        schedule::{AdmittedCompiledStream, CompiledPayload, PlanEvent},
        stream::MixedJoinedStream,
        time::{SampleTime, StreamAnchor},
    };
    assert!(plan.internal_clear_sample_writes_per_quantum().as_usize() > 0);
    let layout = plan.channel_layout();
    let slot = plan.resolve_note(NodeId::new(5000)).unwrap();
    let key = MidiNote::new(60).unwrap();
    let events = [
        PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(128),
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
    let mut samples = vec![0.0; 256 * layout.channels()];
    for chunk in samples.chunks_mut(64 * layout.channels()) {
        audio
            .render_private(AudioBlockMut::new(chunk, 64, layout).unwrap())
            .unwrap();
    }
    assert!(samples.iter().any(|sample| *sample != 0.0));
    samples
}
fn output_only() -> GraphIr {
    GraphIr::builder()
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap()
}
fn malformed() -> GraphIr {
    GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: crate::quantities::Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::new(99)),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
fn run(ir: &GraphIr, p: HostProfile) -> CompileOutcome {
    compile::compile_with_issuer(ir, &RenderConfig::new(p), ArenaPolicy::Reuse, || {
        Some(PlanId::FILL)
    })
}
// An exhaustive inventory makes a new warning class require a corresponding control.
fn tag(warning: &CompileWarning) -> usize {
    match warning {
        CompileWarning::AudioScriptWork { .. } => 0,
        CompileWarning::OutputNotReached { .. } => 1,
        CompileWarning::ConversionInserted { .. } => 2,
        CompileWarning::AdvisoryBudgetExceeded { .. } => 3,
        CompileWarning::InternalClearCostUnqualified { .. } => 4,
        CompileWarning::WarningStorageUnavailable { .. } => 5,
    }
}
fn marker(warnings: &[CompileWarning]) -> PreparationStorageError {
    assert_eq!(warnings.len(), 1);
    match warnings[0] {
        CompileWarning::WarningStorageUnavailable { cause } => cause,
        other => panic!("expected incomplete diagnostics, got {other:?}"),
    }
}
#[test]
fn graph_quote_and_retained_capacity_cover_actual_findings_without_allocating_mutations() {
    for ir in [
        audio(),
        output_only(),
        tables::graph(3, true, false, false),
        schedule::feedback(),
        internal(),
        post_lowering_tests::fixture(2, false, false, true),
        GraphIr::empty(),
    ] {
        let baseline = run(&ir, profile(Budget::Advisory));
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(CompilerWarningStorageQuote::for_graph(&ir).unwrap())
            )
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let mut held = None;
        let allocation = measure_allocations(|| held = Some(Warnings::new(&ir)));
        let mut warnings = held.unwrap();
        assert!(warnings.failure().is_none());
        assert_eq!(warnings.values.capacity(), quote.entries.get());
        assert_eq!(allocation.count_total, 1);
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(quote.retained_backing_bound().get()).unwrap()
        );
        assert_eq!(
            allocation.bytes_max,
            quote.construction_backing_bound().get()
        );
        assert_eq!(
            measure_allocations(|| {
                warnings.extend_from_slice(baseline.warnings());
                warnings.retain(|_| true);
                assert_eq!(warnings.as_slice(), baseline.warnings());
            })
            .count_total,
            0
        );
        assert!(warnings.failure().is_none());
        assert_eq!(warnings.values.capacity(), quote.entries.get());
        assert_eq!(
            format!("{warnings:?}"),
            format!("{:?}", baseline.warnings())
        );
        if ir.scripts().is_empty() && ir.edges().is_empty() && ir.nodes().is_empty() {
            assert!(quote.entries.get() > 0); // The profile-independent advisory spare.
            assert!(warnings.as_slice().is_empty());
        }
        assert_eq!(
            measure_allocations(|| drop(Warnings::new(&ir))).bytes_current,
            0
        );
    }
}
#[test]
fn capacity_failure_is_inline_sticky_visible_and_cannot_be_cleaned_or_replaced() {
    let output = CompileWarning::OutputNotReached {
        output: NodeId::new(1),
    };
    let mut warnings = Warnings::from_quote(CompilerWarningStorageQuote::for_entries(
        PreparationEntries::new(1),
    ));
    warnings.record_warning(output);
    assert_eq!(
        measure_allocations(|| {
            warnings.record_warning(output);
            let first = warnings.failure().unwrap();
            assert!(matches!(
                first,
                PreparationStorageError::Capacity {
                    stage: PreparationStage::Warnings,
                    role: "compiler warnings"
                }
            ));
            warnings.retain(|warning| matches!(warning, CompileWarning::AudioScriptWork { .. }));
            warnings.extend_from_slice(&[output; 3]);
            warnings.record_warning(CompileWarning::WarningStorageUnavailable { cause: layout() });
            assert_eq!(warnings.failure(), Some(first));
            assert_eq!(marker(warnings.as_slice()), first);
            assert_eq!(warnings.values.capacity(), 0);
        })
        .count_total,
        0
    );
    assert!(warnings.as_slice()[0].to_string().contains("incomplete"));
    let allocation = measure_allocations(|| {
        let mut warnings = Warnings::from_quote(CompilerWarningStorageQuote::for_entries(
            PreparationEntries::new(1),
        ));
        warnings.record_warning(output);
        warnings.record_warning(output);
        assert!(warnings.failure().is_some());
    });
    assert_eq!(allocation.bytes_current, 0);
}
#[test]
fn complete_parent_compiler_matches_all_five_warning_classes_reports_faults_debug_and_finite_audio()
{
    let mut seen = [false; 6];
    for ir in [
        audio(),
        output_only(),
        tables::graph(3, true, false, false),
        tables::graph(3, true, true, true),
        schedule::feedback(),
        internal(),
        post_lowering_tests::fixture(2, false, false, true),
        malformed(),
        tables::global_monitor(),
        GraphIr::empty(),
    ] {
        let p = profile(Budget::Advisory);
        let config = RenderConfig::new(p);
        let new = run(&ir, p);
        if !ir.declarations().internal_producers.is_empty() {
            assert!(
                new.plan().is_ok(),
                "internal-warning witness must admit: {:?}",
                new.plan().err()
            );
        }
        let old = warning_storage_original::compile_original(
            &ir,
            &config,
            ArenaPolicy::Reuse,
            || Some(PlanId::FILL),
            &mut NativeSamplerBankReservation,
            &mut crate::sample::preparation::NativeSamplerPreparation,
        );
        assert_eq!(new.report(), &old.report);
        assert_eq!(new.warnings(), old.warnings);
        assert_eq!(new.plan(), old.plan.as_ref());
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
        for warning in new.warnings() {
            seen[tag(warning)] = true;
        }
        if new.plan().is_ok() {
            let internal = !ir.declarations().internal_producers.is_empty();
            let a = rendered(new.into_plan().unwrap(), p, internal);
            let b = rendered(old.plan.unwrap(), p, internal);
            assert!(a.iter().all(|sample| sample.is_finite()));
            assert!(b.iter().all(|sample| sample.is_finite()));
            assert_eq!(
                a.iter().map(|sample| sample.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|sample| sample.to_bits()).collect::<Vec<_>>()
            );
            if ir.nodes().iter().any(|node| node.id() == NodeId::new(90)) {
                assert!(a.iter().any(|sample| *sample != 0.0));
            }
        }
    }
    assert_eq!(seen, [true, true, true, true, true, false]);
    assert_eq!(
        ResourceField::ALL
            .iter()
            .filter(|field| field.is_advisory())
            .copied()
            .collect::<Vec<_>>(),
        [ResourceField::PredictedQuantumCostRatio]
    );
}
#[test]
fn factory_failure_preserves_known_errors_and_precedes_unexamined_node_and_exact_limit_faults() {
    for (ir, budget, known) in [
        (tables::global_monitor(), Budget::Normal, false),
        (tables::global_monitor(), Budget::Advisory, false),
        (malformed(), Budget::Advisory, true),
        (
            tables::graph(3, true, false, false),
            Budget::ImmutableOne,
            true,
        ),
        (tables::graph(3, true, true, false), Budget::Normal, false),
        (tables::global_monitor(), Budget::ScratchOne, false),
    ] {
        let p = profile(budget);
        let baseline = run(&ir, p);
        match budget {
            Budget::ImmutableOne => assert!(matches!(
                baseline.plan(),
                Err(CompileError::LimitExceeded {
                    field: ResourceField::PreparedImmutableBytes,
                    ..
                })
            )),
            Budget::ScratchOne => {
                assert!(matches!(
                    baseline.plan(),
                    Err(CompileError::LimitExceeded {
                        field: ResourceField::BufferScratchBytes,
                        ..
                    })
                ));
                assert!(!baseline.report().arena_is_estimated());
            }
            Budget::Advisory if !known => {
                assert!(baseline.plan().is_ok());
                assert_eq!(
                    baseline
                        .report()
                        .row(ResourceField::PredictedQuantumCostRatio)
                        .unwrap()
                        .fit(),
                    Fit::Exceeds
                );
                assert!(
                    baseline
                        .warnings()
                        .iter()
                        .any(|w| matches!(w, CompileWarning::AdvisoryBudgetExceeded { .. }))
                );
            }
            Budget::Normal
                if ir
                    .nodes()
                    .iter()
                    .any(|n| matches!(n.kind(), IrNodeKind::Envelope { .. })) =>
            {
                assert!(matches!(
                    baseline.plan(),
                    Err(CompileError::NodeNotPreparable { .. })
                ))
            }
            Budget::Normal | Budget::Advisory => {}
        }
        for once in [false, true] {
            for rank in 0..=1 {
                let issued = Cell::new(0);
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile::compile_with_issuer(
                            &ir,
                            &RenderConfig::new(p),
                            ArenaPolicy::Reuse,
                            || {
                                issued.set(issued.get() + 1);
                                Some(PlanId::FILL)
                            },
                        )
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::Warnings, rank, body)
                    } else {
                        faults::after(PreparationStage::Warnings, rank, body)
                    };
                    if rank == 1 {
                        assert_eq!(outcome, baseline);
                    } else {
                        let cause = marker(outcome.warnings());
                        assert!(matches!(
                            cause,
                            PreparationStorageError::Allocation {
                                stage: PreparationStage::Warnings,
                                role: "compiler warnings"
                            }
                        ));
                        assert!(outcome.report().arena_is_estimated());
                        if known {
                            assert_eq!(outcome.plan().err(), baseline.plan().err());
                        } else {
                            assert!(
                                matches!(outcome.plan(), Err(CompileError::PreparationStorage(found)) if *found == cause)
                            );
                        }
                        assert_eq!(issued.get(), 0);
                        assert!(outcome.into_plan().is_err());
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
            }
        }
    }
}
#[test]
fn late_capacity_failure_vetoes_success_but_preserves_an_established_error_and_cold_drops() {
    let ir = tables::global_monitor();
    let allocation = measure_allocations(|| {
        let healthy = run(&ir, profile(Budget::Normal));
        let report = healthy.report().clone();
        let prepared = healthy.into_plan().unwrap();
        let mut warnings = Warnings::from_quote(CompilerWarningStorageQuote::for_entries(
            PreparationEntries::new(0),
        ));
        warnings.record_warning(CompileWarning::OutputNotReached {
            output: NodeId::new(90),
        });
        let cause = warnings.failure().unwrap();
        let outcome = CompileOutcome::new(report, warnings, Ok(prepared));
        assert!(
            matches!(outcome.plan(), Err(CompileError::PreparationStorage(found)) if *found == cause)
        );
        assert_eq!(marker(outcome.warnings()), cause);
        assert!(outcome.into_plan().is_err());
    });
    assert_eq!(allocation.bytes_current, 0);
    let ordinary = run(&malformed(), profile(Budget::Normal));
    let report = ordinary.report().clone();
    let error = ordinary.into_plan().unwrap_err();
    let mut warnings = Warnings::from_quote(Err(layout()));
    warnings.retain(|_| false);
    let outcome = CompileOutcome::new(report, warnings, Err(error));
    assert_eq!(outcome.plan().err(), Some(&error));
    assert_eq!(marker(outcome.warnings()), layout());
}
#[test]
fn other_storage_refusals_keep_parent_warning_cleanup_and_matching_reports() {
    let ir = internal();
    let p = profile(Budget::Advisory);
    for stage in [
        PreparationStage::Report,
        PreparationStage::Lowering,
        PreparationStage::Finalization,
    ] {
        let new = faults::once_after(stage, 0, || run(&ir, p));
        let old = faults::once_after(stage, 0, || {
            warning_storage_original::compile_original(
                &ir,
                &RenderConfig::new(p),
                ArenaPolicy::Reuse,
                || Some(PlanId::FILL),
                &mut NativeSamplerBankReservation,
                &mut crate::sample::preparation::NativeSamplerPreparation,
            )
        });
        assert_eq!(new.report(), &old.report);
        assert_eq!(new.warnings(), old.warnings);
        assert_eq!(new.plan(), old.plan.as_ref());
        assert!(new.plan().is_err());
    }
}
#[test]
fn zero_overflow_and_explicit_marker_never_allocate_or_admit_incomplete_findings() {
    let quote = CompilerWarningStorageQuote::for_entries(PreparationEntries::new(0)).unwrap();
    assert_eq!(quote.construction_backing_bound(), PreparedBytes::NONE);
    assert_eq!(
        measure_allocations(|| drop(faults::after(PreparationStage::Warnings, 0, || {
            Warnings::from_quote(Ok(quote))
        })))
        .count_total,
        0
    );
    assert!(CompilerWarningStorageQuote::for_entries(PreparationEntries::new(usize::MAX)).is_err());
    assert!(add(usize::MAX, 1).is_err());
    assert!(mul(usize::MAX, 2).is_err());
    assert_eq!(
        measure_allocations(|| {
            let mut failed = Warnings::from_quote(CompilerWarningStorageQuote::for_entries(
                PreparationEntries::new(usize::MAX),
            ));
            assert_eq!(marker(failed.as_slice()), layout());
            failed.extend_from_slice(&[]);
            failed.retain(|_| false);
            assert_eq!(marker(failed.as_slice()), layout());
        })
        .count_total,
        0
    );
    let mut warnings = Warnings::from_quote(Ok(quote));
    warnings.record_warning(CompileWarning::WarningStorageUnavailable { cause: layout() });
    assert_eq!(warnings.failure(), Some(layout()));
}

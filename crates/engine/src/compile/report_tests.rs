use super::*;
use crate::{
    compile::storage::{PreparationEntries, PreparationStage, PreparationStorageError, faults},
    ir::{ExecutionScope, SignalDomain},
    latency::{CompensationPolicy, LatencyStorageShape},
    quantities::{Amplitude, CostRatio, CutoffFrequency, Resonance, SampleRate},
    report::{LatencyAccounting, LatencyContributor, ReportStorageQuote},
    tests::render_allocation::measure_allocations,
};
fn profile(layout: ChannelLayout, hz: f32, advisory: bool) -> HostProfile {
    let p =
        HostProfile::harness(SampleRate::new(hz).unwrap(), FrameCount::new(512), layout).unwrap();
    if !advisory {
        return p;
    }
    let l = p.limits();
    let l = crate::profile::RenderLimits::new(
        l.stream(),
        l.graph(),
        l.voices(),
        l.events(),
        l.observation(),
        l.mixing(),
        l.memory(),
        l.script(),
        l.recording(),
        crate::profile::CostBudget::new(CostRatio::limit(1e-9).unwrap()).unwrap(),
    )
    .unwrap();
    HostProfile::new(p.capabilities(), l).unwrap()
}
fn feedback(bad_filter: bool) -> GraphIr {
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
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
        (
            5,
            if bad_filter {
                IrNodeKind::Filter {
                    cutoff: CutoffFrequency::new(100_000.0).unwrap(),
                    resonance: Resonance::BUTTERWORTH,
                }
            } else {
                IrNodeKind::Latency {
                    frames: FrameCount::new(17),
                }
            },
        ),
    ] {
        b = b.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (a, z) in [(1, 5), (5, 3), (2, 3), (3, 2), (3, 4)] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
fn voice() -> GraphIr {
    use crate::ir::NoteProducerDeclaration;
    use crate::quantities::VoiceCount;
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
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
        b = b.node(NodeId::new(id), kind, scope);
    }
    for (from, to, port, domain) in [
        (1, 2, PortId::FIRST, SignalDomain::Audio),
        (2, 4, PortId::FIRST, SignalDomain::Audio),
        (3, 4, crate::node::AMPLIFIER_CONTROL, SignalDomain::Control),
        (4, 5, PortId::FIRST, SignalDomain::Audio),
    ] {
        b = b.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), port),
            domain,
        );
    }
    b.build().unwrap()
}
fn capacity_declarations() -> GraphIr {
    let program = |id, n| {
        crate::ir::IrProgram::new(
            crate::ir::ProgramId::new(id),
            InstructionCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            3,
        )
    };
    GraphIr::builder()
        .declaring(PlanDeclarations {
            programs: vec![program(91, 5), program(12, 7), program(13, 7)],
            events_per_quantum: EventCount::measured(43),
            held_notes_per_take: HeldNoteCount::measured(17),
            recorded_events_per_take: EventCount::measured(79),
            ..PlanDeclarations::default()
        })
        .node(NodeId::new(99), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap()
}
fn with_capture(p: HostProfile) -> HostProfile {
    use crate::profile::{CaptureLimits, CaptureLimitsInput, RenderLimits};
    use crate::quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, ProjectionTickCount,
        TrackedInputNoteCount,
    };
    let capture = CaptureLimits::new(CaptureLimitsInput {
        max_tracked_input_notes: TrackedInputNoteCount::measured(64),
        max_capture_sources: CaptureSourceCount::measured(2),
        max_capture_passes: CapturePassCount::measured(3),
        max_pending_capture_results: CaptureResultCount::measured(4),
        max_capture_bytes: PreparedBytes::measured(1_000_000),
        max_audio_capture_frames: FrameCount::new(31),
        max_projection_ticks: ProjectionTickCount::measured(41),
        capture_lateness_allowance: FrameCount::new(5),
    })
    .unwrap();
    let l = p.limits();
    HostProfile::new(
        p.capabilities(),
        RenderLimits::new(
            l.stream(),
            l.graph(),
            l.voices(),
            l.events(),
            l.observation(),
            l.mixing(),
            l.memory(),
            l.script(),
            l.recording().with_capture(capture).unwrap(),
            l.cost(),
        )
        .unwrap(),
    )
    .unwrap()
}
fn paths(ir: &GraphIr, p: &HostProfile) -> crate::latency::PathLatencies {
    let v = validate(ir, p.capabilities().channel_layout()).unwrap();
    crate::latency::analyze(
        ir,
        v.order(),
        p.capabilities().sample_rate(),
        ir.declarations().compensation,
    )
    .unwrap()
}
fn old_report(
    ir: &GraphIr,
    p: &HostProfile,
    arena: u64,
    inserted: u64,
    tuning: u64,
    paths: Option<&crate::latency::PathLatencies>,
    history: u64,
) -> ResourceReport {
    let mut latency = LatencyAccounting::default()
        .with(LatencyContributor::RenderQuantumCarry, FrameCount::QUANTUM);
    if let Some(paths) = paths {
        latency = latency.with_paths(paths.clone());
    }
    let (work, owner) = ir.script_instructions_per_quantum();
    ResourceReport::new(
        report_original::build_rows_original(
            ir,
            p,
            arena,
            inserted,
            tuning.saturating_add(paths.map_or(0, crate::latency::PathLatencies::prepared_bytes)),
            history,
            paths,
        ),
        latency,
        ReportedQuantities::new(
            work,
            owner,
            ir.declared_tail(p.capabilities().sample_rate()),
        ),
        p.capabilities().source(),
    )
}
#[test]
fn fixed_rows_match_all_original_formulas_and_complete_reports() {
    let sample = super::sampler_map_tests::graph(crate::sample::SampleMap::new(vec![
        super::sampler_map_tests::zone(),
    ]));
    let empty = GraphIr::builder()
        .node(NodeId::new(99), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap();
    let graphs = [
        feedback(false),
        feedback(true),
        sample,
        empty,
        voice(),
        capacity_declarations(),
    ];
    for hz in [44_100.0, 48_000.0, 96_000.0] {
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            for p in [
                profile(layout, hz, false),
                with_capture(profile(layout, hz, true)),
            ] {
                for ir in &graphs {
                    // Invalid-layout inputs still owe an unanalysed preflight report.
                    let path = validate(ir, layout).ok().and_then(|v| {
                        crate::latency::analyze(
                            ir,
                            v.order(),
                            p.capabilities().sample_rate(),
                            ir.declarations().compensation,
                        )
                        .ok()
                    });
                    for analysed in [false, true] {
                        for (arena, inserted, tuning, history) in [
                            (0, 0, 0, 0),
                            (137, 3, 211, 511),
                            (u64::MAX, u64::MAX, u64::MAX, u64::MAX),
                        ] {
                            let input = if analysed { path.as_ref() } else { None };
                            let expected =
                                old_report(ir, &p, arena, inserted, tuning, input, history);
                            let actual = build_report(
                                ir,
                                &p,
                                arena,
                                inserted,
                                tuning,
                                input.map(|x| x.try_copy_for_report().unwrap()),
                                history,
                            );
                            assert_eq!(actual.rows(), expected.rows());
                            assert_eq!(
                                actual.latency().contributors(),
                                expected.latency().contributors()
                            );
                            assert_eq!(actual.latency().paths(), expected.latency().paths());
                            assert_eq!(actual, expected);
                            assert_eq!(actual.rows().len(), ResourceField::COUNT);
                            assert_eq!(
                                actual.rows().iter().map(|r| r.field()).collect::<Vec<_>>(),
                                ResourceField::ALL
                            );
                            assert_eq!(
                                actual.exceeded().collect::<Vec<_>>(),
                                expected.exceeded().collect::<Vec<_>>()
                            );
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn compiler_envelope_is_inline_and_direct_copy_quote_matches_actual_backing() {
    let ir = feedback(false);
    let p = profile(ChannelLayout::Stereo, 48_000.0, false);
    let source = paths(&ir, &p);
    let rows = build_rows(&ir, &p, 137, 3, 211, 511, Some(&source));
    let quantities = ReportedQuantities::new(
        crate::quantities::ScriptWorkPerQuantum::NONE,
        IrObject::Plan,
        None,
    );
    let mut quote = None;
    assert_eq!(
        measure_allocations(|| quote = Some(ReportStorageQuote::for_graph(&ir).unwrap()))
            .count_total,
        0
    );
    let quote = quote.unwrap();
    let mut held = None;
    let info = measure_allocations(|| {
        held = Some(ResourceReport::compiler(
            rows,
            None,
            quantities,
            p.capabilities().source(),
        ))
    });
    assert_eq!(info.count_total, 0);
    assert_eq!(info.bytes_current, 0);
    assert_eq!(
        held.take().unwrap().storage_backing_bytes().unwrap(),
        PreparedBytes::NONE
    );
    let info = measure_allocations(|| {
        held = Some(ResourceReport::compiler(
            rows,
            Some(source.try_copy_for_report().unwrap()),
            quantities,
            p.capabilities().source(),
        ))
    });
    let held = held.unwrap();
    assert_eq!(info.count_total, 3);
    assert!(info.bytes_max <= quote.backing_bound().get());
    assert_eq!(
        i64::try_from(held.storage_backing_bytes().unwrap().get()).unwrap(),
        info.bytes_current
    );
    let copied = held.latency().paths().unwrap();
    assert_eq!(
        ReportStorageQuote::for_shape(LatencyStorageShape {
            nodes: PreparationEntries::new(copied.paths().len()),
            edges: PreparationEntries::new(copied.edges().len()),
            feedback: PreparationEntries::new(copied.feedback_boundaries().len()),
        })
        .unwrap()
        .backing_bound(),
        copied.storage_backing_bytes().unwrap()
    );
    assert_eq!(held.latency().paths(), Some(&source));
    assert_eq!(
        held.latency().paths().unwrap().prepared_bytes(),
        source.prepared_bytes()
    );
    for extreme in [
        LatencyStorageShape {
            nodes: PreparationEntries::new(usize::MAX),
            ..LatencyStorageShape::default()
        },
        LatencyStorageShape {
            edges: PreparationEntries::new(usize::MAX),
            ..LatencyStorageShape::default()
        },
        LatencyStorageShape {
            feedback: PreparationEntries::new(usize::MAX),
            ..LatencyStorageShape::default()
        },
    ] {
        assert!(matches!(
            ReportStorageQuote::for_shape(extreme),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::Report
            })
        ));
    }
}
#[test]
fn every_direct_copy_reservation_refuses_without_leaking_then_succeeds() {
    let ir = feedback(false);
    let p = profile(ChannelLayout::Stereo, 48_000.0, false);
    let source = paths(&ir, &p);
    for after in 0..3 {
        let info = measure_allocations(|| {
            assert!(matches!(
                faults::after(PreparationStage::Report, after, || source
                    .try_copy_for_report()),
                Err(PreparationStorageError::Allocation {
                    stage: PreparationStage::Report,
                    ..
                })
            ))
        });
        assert_eq!(info.bytes_current, 0);
        assert_eq!(info.count_current, 0);
    }
    let mut copy = None;
    let info = measure_allocations(|| {
        copy = Some(
            faults::after(PreparationStage::Report, 3, || source.try_copy_for_report()).unwrap(),
        )
    });
    assert_eq!(info.count_total, 3);
    assert_eq!(copy.unwrap(), source);
}
#[test]
fn both_compiler_copy_failures_return_the_matching_estimate_and_warnings() {
    let ir = feedback(false);
    let p = profile(ChannelLayout::Stereo, 48_000.0, true);
    let baseline = compile(&ir, &RenderConfig::new(p));
    assert!(baseline.plan().is_ok());
    for after in 0..6 {
        let outcome = faults::after(PreparationStage::Report, after, || {
            compile(&ir, &RenderConfig::new(p))
        });
        assert!(matches!(
            outcome.plan(),
            Err(CompileError::PreparationStorage(
                PreparationStorageError::Allocation {
                    stage: PreparationStage::Report,
                    ..
                }
            ))
        ));
        assert!(outcome.report().arena_is_estimated());
        assert_eq!(outcome.report().latency().paths().is_some(), after >= 3);
        let source = paths(&ir, &p);
        let inserted = u64::from(source.compensation_records().get());
        let expected = if after < 3 {
            old_report(
                &ir,
                &p,
                arena_upper_bound(&ir, &p),
                inserted_records_upper_bound(&ir, &p),
                ir.tuning_bytes()
                    .saturating_add(ir.sample_bytes())
                    .saturating_add(ir.sampler_map_bytes().get())
                    .saturating_add(ir.script_bytes()),
                None,
                0,
            )
        } else {
            old_report(
                &ir,
                &p,
                arena_upper_bound(&ir, &p).saturating_add(
                    inserted
                        .saturating_mul(p.capabilities().channel_layout().channels() as u64)
                        .saturating_mul(u64::from(QUANTUM_FRAMES)),
                ),
                inserted_records_upper_bound(&ir, &p).saturating_add(inserted),
                ir.tuning_bytes()
                    .saturating_add(ir.sample_bytes())
                    .saturating_add(ir.sampler_map_bytes().get())
                    .saturating_add(ir.script_bytes()),
                Some(&source),
                source.compensation_history().get(),
            )
        }
        .with_estimated_arena();
        assert_eq!(outcome.report(), &expected);
        let mut expected_warnings = Vec::new();
        if after >= 3 {
            expected_warnings
                .extend_from_slice(validate(&ir, ChannelLayout::Stereo).unwrap().warnings());
        }
        first_refusal(&expected, &mut expected_warnings, RefuseUpTo::Arena);
        assert_eq!(outcome.warnings(), expected_warnings);
        assert!(
            outcome
                .warnings()
                .iter()
                .any(|w| matches!(w, CompileWarning::AdvisoryBudgetExceeded { .. }))
        );
        assert!(
            !outcome
                .warnings()
                .iter()
                .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
        );
    }
    assert!(
        faults::after(PreparationStage::Report, 6, || compile(
            &ir,
            &RenderConfig::new(p)
        ))
        .plan()
        .is_ok()
    );
    // This graph supplies validation warnings; their inclusion differs at the two sites.
    let ir = GraphIr::builder()
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap();
    let p = profile(ChannelLayout::Mono, 48_000.0, false);
    for (after, has_warning) in [(0, false), (1, true)] {
        let o = faults::after(PreparationStage::Report, after, || {
            compile(&ir, &RenderConfig::new(p))
        });
        assert!(o.plan().is_err());
        assert_eq!(!o.warnings().is_empty(), has_warning);
        assert_eq!(o.report().latency().paths().is_some(), has_warning);
    }
}
#[test]
fn semantic_lowering_fault_wins_over_failed_exact_report_copy() {
    let ir = feedback(true);
    let p = profile(ChannelLayout::Stereo, 48_000.0, false);
    let normal = compile(&ir, &RenderConfig::new(p));
    assert!(matches!(
        normal.plan(),
        Err(CompileError::NodeNotPreparable { .. })
    ));
    for after in 3..6 {
        let outcome = faults::after(PreparationStage::Report, after, || {
            compile(&ir, &RenderConfig::new(p))
        });
        assert_eq!(outcome.plan().unwrap_err(), normal.plan().unwrap_err());
        assert!(outcome.report().arena_is_estimated());
        assert!(outcome.report().latency().paths().is_some());
        assert!(
            !outcome
                .warnings()
                .iter()
                .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
        );
    }
}
#[test]
fn custom_rows_and_duplicate_latency_contributors_preserve_sequence_and_equality() {
    let ir = feedback(false);
    let p = profile(ChannelLayout::Mono, 48_000.0, false);
    let inline = build_report(&ir, &p, 0, 0, 0, None, 0);
    let custom = ResourceReport::new(
        inline.rows().to_vec(),
        inline.latency().clone(),
        *inline.reported(),
        inline.capability_source(),
    );
    assert_eq!(inline, custom);
    assert_eq!(format!("{inline:?}"), format!("{custom:?}"));
    let mut changed_rows = inline.rows().to_vec();
    let first = changed_rows[0];
    changed_rows[0] = ResourceRow::new(
        first.field(),
        ResourceAmount::NotConfigured,
        first.available(),
        first.contributor(),
    );
    let changed = ResourceReport::new(
        changed_rows,
        inline.latency().clone(),
        *inline.reported(),
        inline.capability_source(),
    );
    assert_ne!(inline.rows(), changed.rows());
    assert_ne!(inline, changed);
    let changed = ResourceReport::new(
        inline.rows().to_vec(),
        LatencyAccounting::default()
            .with(LatencyContributor::RenderQuantumCarry, FrameCount::new(1)),
        *inline.reported(),
        inline.capability_source(),
    );
    assert_eq!(inline.rows(), changed.rows());
    assert_ne!(
        inline.latency().contributors(),
        changed.latency().contributors()
    );
    assert_ne!(inline, changed);
    let source = paths(&ir, &profile(ChannelLayout::Stereo, 48_000.0, false));
    let complete = build_report(
        &ir,
        &p,
        0,
        0,
        0,
        Some(source.try_copy_for_report().unwrap()),
        0,
    );
    let no_paths = complete.latency().contributors().iter().fold(
        LatencyAccounting::default(),
        |latency, (contributor, frames)| latency.with(*contributor, *frames),
    );
    let changed = ResourceReport::new(
        complete.rows().to_vec(),
        no_paths,
        *complete.reported(),
        complete.capability_source(),
    );
    assert_eq!(complete.rows(), changed.rows());
    assert_eq!(
        complete.latency().contributors(),
        changed.latency().contributors()
    );
    assert_ne!(complete.latency().paths(), changed.latency().paths());
    assert_ne!(complete, changed);
    let q = ReportedQuantities::new(
        crate::quantities::ScriptWorkPerQuantum::NONE,
        IrObject::Plan,
        None,
    );
    let values = vec![inline.rows()[0]; ResourceField::COUNT + 71];
    let custom = ResourceReport::new(
        values.clone(),
        LatencyAccounting::default(),
        q,
        p.capabilities().source(),
    );
    assert_eq!(custom.rows(), values);
    let empty = ResourceReport::new(
        Vec::new(),
        LatencyAccounting::default(),
        q,
        p.capabilities().source(),
    );
    assert!(empty.rows().is_empty());
    let mut latency = LatencyAccounting::default();
    let mut expected = Vec::new();
    for i in 0..7 {
        let entry = (LatencyContributor::RenderQuantumCarry, FrameCount::new(i));
        expected.push(entry);
        latency = latency.with(entry.0, entry.1);
        assert_eq!(latency.contributors(), expected);
    }
    assert_eq!(latency.total(), Some(FrameCount::new(21)));
    assert_eq!(
        latency.frames_of(LatencyContributor::RenderQuantumCarry),
        Some(FrameCount::ZERO)
    );
    assert_eq!(latency, latency.clone());
}

#[test]
fn report_copy_preserves_nonzero_voice_compensation_scalars() {
    let ir = voice();
    let p = profile(ChannelLayout::Mono, 48_000.0, false);
    let source = paths(&ir, &p);
    assert!(source.voice_groups() > 0);
    assert!(source.compensation_records().get() > 0);
    assert!(source.compensation_history().get() > 0);
    let mut copy = None;
    let info = measure_allocations(|| copy = Some(source.try_copy_for_report().unwrap()));
    assert_eq!(copy.as_ref(), Some(&source));
    assert!(
        info.bytes_max
            <= ReportStorageQuote::for_graph(&ir)
                .unwrap()
                .backing_bound()
                .get()
    );
    assert_eq!(
        i64::try_from(copy.unwrap().storage_backing_bytes().unwrap().get()).unwrap(),
        info.bytes_current
    );
}

#[test]
fn complete_report_arithmetic_allocates_only_its_explicit_latency_copy() {
    let p = profile(ChannelLayout::Stereo, 48_000.0, false);
    let sample = super::sampler_map_tests::graph(crate::sample::SampleMap::new(vec![
        super::sampler_map_tests::zone(),
    ]));
    let selected = super::sampler_map_tests::graph(crate::sample::SampleMap::first_match(vec![
        super::sampler_map_tests::zone(),
    ]));
    for ir in [
        feedback(false),
        voice(),
        capacity_declarations(),
        sample,
        selected,
    ] {
        let source = paths(&ir, &p);
        let mut report = None;
        let info = measure_allocations(|| {
            report = Some(build_report(
                &ir,
                &p,
                arena_upper_bound(&ir, &p),
                inserted_records_upper_bound(&ir, &p),
                ir.tuning_bytes()
                    .saturating_add(ir.sample_bytes())
                    .saturating_add(ir.sampler_map_bytes().get())
                    .saturating_add(ir.script_bytes()),
                None,
                0,
            ))
        });
        assert_eq!(info.count_total, 0);
        assert_eq!(info.count_current, 0);
        drop(report.take());
        let info = measure_allocations(|| {
            report = Some(build_report(
                &ir,
                &p,
                arena_upper_bound(&ir, &p),
                inserted_records_upper_bound(&ir, &p),
                ir.tuning_bytes()
                    .saturating_add(ir.sample_bytes())
                    .saturating_add(ir.sampler_map_bytes().get())
                    .saturating_add(ir.script_bytes()),
                Some(source.try_copy_for_report().unwrap()),
                source.compensation_history().get(),
            ))
        });
        let expected = usize::from(!source.feedback_boundaries().is_empty())
            + usize::from(!source.paths().is_empty())
            + usize::from(!source.edges().is_empty());
        assert_eq!(info.count_total, u64::try_from(expected).unwrap());
        assert_eq!(
            info.bytes_current,
            i64::try_from(report.unwrap().storage_backing_bytes().unwrap().get()).unwrap()
        );
    }
}

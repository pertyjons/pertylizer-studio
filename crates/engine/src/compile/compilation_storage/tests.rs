use super::*;
use crate::{
    compile::{
        lowering_schedule::tests as schedule, lowering_tables::tests as tables,
        modulation_work::tests as modulation, post_lowering_tests, routing::tests as routing,
        sampler_map_tests, sampler_preparation_tests,
    },
    ir::{ExecutionScope, SignalDomain},
    quantities::{MidiNote, NormalizedValue, SampleRate, Seconds},
    sample::{
        SampleMap,
        selection::{FirstMatchSelector, SelectionLimits, SelectionRequirements},
    },
    schedule::{CompiledPayload, PlanEvent},
    tests::render_allocation::measure_allocations,
    time::{PlanPosition, SampleTime, StreamAnchor},
};
use std::sync::Arc;
struct Case {
    name: &'static str,
    graph: GraphIr,
    profile: HostProfile,
    admits: bool,
    audible: bool,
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
fn producers() -> GraphIr {
    let source = post_lowering_tests::fixture(0, true, true, true);
    let mut d = source.declarations().clone();
    d.authored_sources.clear();
    let mut b = GraphIr::builder().declaring(d);
    for n in source.nodes() {
        b = b.node(n.id(), n.kind(), n.scope());
    }
    for e in source.edges() {
        b = b.connect(e.from(), e.to(), e.domain());
    }
    b.node(NodeId::new(5000), envelope(), ExecutionScope::Voice)
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .unwrap()
}
fn audio_script() -> GraphIr {
    let program = crate::script::ScriptIdentity::new(
        NodeId::new(1),
        crate::script::ScriptStateId::new(2),
        crate::script::ProjectSeed::new(11),
    )
    .compile_audio(
        "out = accum(0.125)",
        SampleRate::new(48_000.0).unwrap(),
        ChannelLayout::Mono,
        &[],
    )
    .unwrap();
    GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
fn cases() -> Vec<Case> {
    let stereo = post_lowering_tests::profile();
    let mono = sampler_map_tests::profile();
    let mut out = vec![
        Case {
            name: "empty",
            graph: GraphIr::empty(),
            profile: mono,
            admits: true,
            audible: false,
        },
        Case {
            name: "global monitor",
            graph: tables::global_monitor(),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "voice compensation",
            graph: tables::graph(3, false, false, false),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "voice stealing",
            graph: tables::graph(3, true, false, true),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "node failure",
            graph: tables::graph(3, true, true, false),
            profile: stereo,
            admits: false,
            audible: false,
        },
        Case {
            name: "feedback",
            graph: schedule::feedback(),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "routing",
            graph: routing::rich(true, false),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "routing node failure",
            graph: routing::rich(false, true),
            profile: stereo,
            admits: false,
            audible: false,
        },
        Case {
            name: "control Scripts",
            graph: post_lowering_tests::fixture(2, false, false, true),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "audio Script",
            graph: audio_script(),
            profile: mono,
            admits: true,
            audible: true,
        },
        Case {
            name: "runtime and internal producers",
            graph: producers(),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "modulation",
            graph: modulation::graph(3, true, false, true),
            profile: stereo,
            admits: true,
            audible: true,
        },
        Case {
            name: "malformed",
            graph: sampler_map_tests::graph_from(
                SampleMap::new(vec![sampler_map_tests::zone()]),
                PortId::new(99),
            ),
            profile: mono,
            admits: false,
            audible: false,
        },
        Case {
            name: "preflight limit",
            graph: sampler_map_tests::graph(SampleMap::new(vec![sampler_map_tests::zone()])),
            profile: sampler_map_tests::limited(PreparedBytes::measured(1)),
            admits: false,
            audible: false,
        },
    ];
    for (selection, name) in [
        (false, "singleton shared map"),
        (true, "FirstMatch shared map"),
    ] {
        let (graph, profile, _) = sampler_preparation_tests::fixture_with_policy(selection);
        out.push(Case {
            name,
            graph,
            profile,
            admits: true,
            audible: true,
        });
    }
    out
}
fn compile_case(case: &Case) -> CompileOutcome {
    compile_with_issuer(
        &case.graph,
        &RenderConfig::new(case.profile),
        ArenaPolicy::Reuse,
        || Some(crate::plan::PlanId::FILL),
    )
}
fn events(plan: &CompiledPlan) -> Vec<PlanEvent> {
    [11, 5, 5000]
        .into_iter()
        .find_map(|id| plan.resolve_note(NodeId::new(id)))
        .map_or_else(Vec::new, |slot| {
            let key = MidiNote::new(60).unwrap();
            vec![
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::NoteOn {
                        slot,
                        key,
                        velocity: crate::quantities::Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(384),
                    CompiledPayload::NoteOff { slot, key },
                ),
            ]
        })
}
fn rendered(plan: CompiledPlan, profile: HostProfile) -> Vec<f32> {
    let events = events(&plan);
    if !plan.producer_programs.present() {
        let events: Vec<_> = events
            .into_iter()
            .map(|event| {
                crate::offline::OfflineEvent::new(
                    SampleTime::new(event.position().as_u64()),
                    event.payload(),
                )
            })
            .collect();
        return crate::offline::render_offline(
            plan,
            crate::time::FrameCount::new(512),
            PlanPosition::ZERO,
            &events,
        )
        .unwrap();
    }
    use crate::{
        host::mixed_targets::MixedTargetAdmission, schedule::AdmittedCompiledStream,
        stream::MixedJoinedStream,
    };
    let layout = plan.channel_layout();
    let slot = plan.resolve_note(NodeId::new(5000)).unwrap();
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
    let (_, mut audio) = prepared.arm_one_shot(candidate, &profile).unwrap();
    let mut result = vec![0.0; 512 * layout.channels()];
    for chunk in result.chunks_mut(64 * layout.channels()) {
        audio
            .render_private(crate::render::AudioBlockMut::new(chunk, 64, layout).unwrap())
            .unwrap();
    }
    result
}
#[test]
fn whole_compiler_peak_and_retained_backing_fit_quote_across_positive_and_refused_branches() {
    let mut positive = 0;
    for case in cases() {
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(CompilationStorageQuote::for_graph(&case.graph).unwrap())
            )
            .count_total,
            0,
            "{}",
            case.name
        );
        let quote = quote.unwrap();
        let mut held = None;
        let actual = measure_allocations(|| held = Some(compile_case(&case)));
        let outcome = held.unwrap();
        assert_eq!(
            outcome.plan().is_ok(),
            case.admits,
            "{}: {:?}",
            case.name,
            outcome.plan().err()
        );
        assert!(
            actual.bytes_max <= quote.construction_backing_bound().get(),
            "{}: {actual:?} {quote:?}",
            case.name
        );
        assert!(
            actual.bytes_current <= i64::try_from(quote.retained_backing_bound().get()).unwrap(),
            "{}: {actual:?} {quote:?}",
            case.name
        );
        if case.name.contains("shared map") {
            let plan = outcome.plan().unwrap();
            assert_eq!(plan.prepared_sampler_maps().len(), 2);
            assert_eq!(
                case.graph
                    .nodes()
                    .iter()
                    .filter(|n| matches!(
                        n.kind(),
                        IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
                    ))
                    .count(),
                2
            );
        }
        let baseline = compile_case(&case);
        assert_eq!(outcome, baseline, "{}", case.name);
        if case.admits {
            let a = rendered(outcome.into_plan().unwrap(), case.profile);
            let b = rendered(baseline.into_plan().unwrap(), case.profile);
            assert!(a.iter().all(|s| s.is_finite()));
            assert!(b.iter().all(|s| s.is_finite()));
            assert_eq!(
                a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
            );
            if case.audible {
                assert!(a.iter().any(|s| *s != 0.0), "{}", case.name);
                positive += 1;
            }
        }
        assert_eq!(
            measure_allocations(|| drop(compile_case(&case))).bytes_current,
            0,
            "{}",
            case.name
        );
        eprintln!(
            "compiler quote witness: {} peak={} retained={} construction_bound={} returned_bound={}",
            case.name,
            actual.bytes_max,
            actual.bytes_current,
            quote.construction_backing_bound().get(),
            quote.retained_backing_bound().get()
        );
    }
    assert_eq!(positive, 11);
}
#[test]
fn metadata_ceilings_dominate_real_validated_and_latency_dependent_component_quotes() {
    let mut compensated = false;
    let mut widened = false;
    let mut checked = 0;
    for case in cases() {
        let ir = &case.graph;
        let Ok(v) = validate(ir, case.profile.capabilities().channel_layout()) else {
            continue;
        };
        let Ok(paths) = crate::latency::analyze(
            ir,
            v.order(),
            case.profile.capabilities().sample_rate(),
            ir.declarations().compensation,
        ) else {
            continue;
        };
        compensated |= paths
            .edges()
            .iter()
            .any(|e| e.compensation() != FrameCount::ZERO);
        widened |= !v.conversions().is_empty();
        let c = Ceilings::for_graph(ir).unwrap();
        macro_rules! dominates {
            ($upper:expr,$actual:expr) => {{
                let a = $actual;
                let u = $upper;
                assert!(
                    u.construction_backing_bound().get() >= a.construction_backing_bound().get(),
                    "{}",
                    case.name
                );
                assert!(
                    u.retained_backing_bound().get() >= a.retained_backing_bound().get(),
                    "{}",
                    case.name
                );
            }};
        }
        let a = LoweringLookupStorageQuote::for_graph(ir, &v, &paths).unwrap();
        assert!(
            c.lookup.construction_backing_bound().get() >= a.construction_backing_bound().get()
        );
        let a = LoweringScheduleStorageQuote::for_graph(ir, &v, &paths).unwrap();
        assert!(c.schedule.step_input_backing_bound().get() >= a.step_input_backing_bound().get());
        dominates!(c.schedule, a);
        dominates!(
            c.tables,
            LoweringTableStorageQuote::for_graph(ir, &paths).unwrap()
        );
        dominates!(
            c.input,
            InputWorkStorageQuote::for_graph(ir, &paths).unwrap()
        );
        dominates!(
            c.modulation,
            ModulationWorkStorageQuote::for_graph(ir).unwrap()
        );
        checked += 1;
    }
    assert!(compensated && widened);
    assert_eq!(checked, 15);
}
#[test]
fn quote_does_not_consume_failure_hooks_and_bounds_partial_compiler_cleanup() {
    let mut witnessed = std::collections::BTreeSet::new();
    for stage in [
        PreparationStage::Latency,
        PreparationStage::Arena,
        PreparationStage::Report,
        PreparationStage::Finalization,
        PreparationStage::Lowering,
        PreparationStage::LoweringLookup,
        PreparationStage::SampleSelection,
        PreparationStage::NoteBinding,
        PreparationStage::Routing,
        PreparationStage::LoweringTables,
        PreparationStage::LoweringSchedule,
        PreparationStage::LoweringModulation,
        PreparationStage::LoweringInputs,
        PreparationStage::Warnings,
    ] {
        for case in cases().into_iter().filter(|c| c.admits) {
            let quote = CompilationStorageQuote::for_graph(&case.graph).unwrap();
            for once in [false, true] {
                let mut refused = false;
                let actual = measure_allocations(|| {
                    let body = || {
                        assert!(CompilationStorageQuote::for_graph(&case.graph).is_ok());
                        let outcome = compile_case(&case);
                        if let Err(CompileError::PreparationStorage(cause)) = outcome.plan() {
                            assert!(
                                matches!(cause,PreparationStorageError::Allocation{stage:found,..} if *found==stage)
                            );
                            refused = true;
                        }
                    };
                    if once {
                        storage::faults::once_after(stage, 0, body);
                    } else {
                        storage::faults::after(stage, 0, body);
                    }
                });
                assert_eq!(actual.bytes_current, 0);
                assert!(actual.bytes_max <= quote.construction_backing_bound().get());
                if refused {
                    witnessed.insert(format!("{stage:?}"));
                }
            }
        }
    }
    assert_eq!(witnessed.len(), 14);
}
#[test]
fn public_selector_construction_witnesses_physical_arc_backing_without_changing_logical_figures() {
    for zones in [1, 2, 7, 31] {
        let map = SampleMap::first_match(vec![sampler_map_tests::zone(); zones]);
        let required = SelectionRequirements::for_map(&map).unwrap();
        let logical = (required.prepared(), required.scratch(), required.work());
        let limits = SelectionLimits::new(
            required.zones(),
            required.work(),
            required.scratch(),
            required.prepared(),
        )
        .unwrap();
        let mut quoted = None;
        assert_eq!(
            measure_allocations(|| quoted = Some((
                required.construction_backing_bound().unwrap(),
                required.retained_backing_bound().unwrap()
            )))
            .count_total,
            0
        );
        let (construction, retained) = quoted.unwrap();
        let mut held = None;
        let actual = measure_allocations(|| {
            held = Some(Arc::new(FirstMatchSelector::prepare(&map, limits).unwrap()))
        });
        assert_eq!(actual.bytes_current, i64::try_from(retained.get()).unwrap());
        assert!(actual.bytes_max <= construction.get());
        assert_eq!(actual.count_total, 4);
        assert_eq!(
            (required.prepared(), required.scratch(), required.work()),
            logical
        );
        drop(held);
        assert_eq!(
            measure_allocations(|| drop(Arc::new(
                FirstMatchSelector::prepare(&map, limits).unwrap()
            )))
            .bytes_current,
            0
        );
    }
}
#[test]
fn source_leases_charge_duplicate_and_unreached_pcm_references_and_survive_ir_drop() {
    let (source, profile, _) = sampler_preparation_tests::fixture_with_policy(true);
    let mut b = GraphIr::builder().declaring(source.declarations().clone());
    // Two used map references plus an unreached one all keep the same real PCM allocation.
    let sample = source.samples()[0].clone();
    let bytes = sample.storage_backing_bytes().unwrap();
    for _ in 0..3 {
        b = b.sample(sample.clone());
    }
    for map in source.maps() {
        b = b.sample_map(map.clone());
    }
    for tuning in source.tunings() {
        b = b.tuning(tuning.scope(), tuning.tuning().clone());
    }
    for n in source.nodes() {
        b = b.node(n.id(), n.kind(), n.scope());
    }
    for e in source.edges() {
        b = b.connect(e.from(), e.to(), e.domain());
    }
    let ir = b.build().unwrap();
    assert_eq!(ir.samples().len(), 3);
    let quote = CompilationStorageQuote::for_graph(&ir).unwrap();
    assert_eq!(quote.source_lease_backing_bound().get(), bytes.get() * 3);
    let plan = compile_with_issuer(&ir, &RenderConfig::new(profile), ArenaPolicy::Reuse, || {
        Some(crate::plan::PlanId::FILL)
    })
    .into_plan()
    .unwrap();
    drop(ir);
    drop(source);
    drop(sample);
    let samples = rendered(plan, profile);
    assert!(samples.iter().all(|s| s.is_finite()));
    assert!(samples.iter().any(|s| *s != 0.0));
}
#[test]
fn aggregate_arithmetic_and_selector_extreme_counts_refuse_without_allocating() {
    assert_eq!(
        measure_allocations(|| {
            assert!(add(usize::MAX, 1).is_err());
            assert!(mul(usize::MAX, 2).is_err());
            assert!(STORAGE.bytes::<PlanOp>(usize::MAX).is_err());
            assert!(
                STORAGE
                    .add(
                        PreparedBytes::measured(u64::MAX),
                        PreparedBytes::measured(1)
                    )
                    .is_err()
            );
            assert!(
                SelectionRequirements::for_zone_count(
                    crate::quantities::SamplerZoneCount::measured(u32::MAX)
                )
                .is_err()
            );
        })
        .count_total,
        0
    );
}

struct SamplerFailure {
    target: NodeId,
    selector: bool,
}
impl crate::sample::preparation::SamplerPreparation for SamplerFailure {
    fn reserve_zones(
        &mut self,
        node: NodeId,
        zones: &mut Vec<crate::sample::prepared::PreparedSamplerZone>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        zones.try_reserve_exact(if node == self.target && !self.selector {
            usize::MAX
        } else {
            count
        })
    }
    fn first_match(
        &mut self,
        node: NodeId,
        zones: Box<[crate::sample::prepared::PreparedSamplerZone]>,
        map: &SampleMap,
    ) -> Result<crate::sample::prepared::PreparedSamplerMap, crate::sample::selection::SelectionError>
    {
        if node == self.target && self.selector {
            return Err(crate::sample::selection::SelectionError::InvalidStorage);
        }
        crate::sample::prepared::PreparedSamplerMap::first_match(zones, map)
    }
}
#[test]
fn partial_sampler_failures_fit_full_quote_and_drop_all_prepared_map_payloads_cold() {
    let (ir, profile, _) = sampler_preparation_tests::fixture_with_policy(true);
    let quote = CompilationStorageQuote::for_graph(&ir).unwrap();
    for target in [NodeId::new(1), NodeId::new(2)] {
        for selector in [false, true] {
            let actual = measure_allocations(|| {
                let result = compile_with_preparation(
                    &ir,
                    &RenderConfig::new(profile),
                    ArenaPolicy::Reuse,
                    || Some(crate::plan::PlanId::FILL),
                    &mut NativeSamplerBankReservation,
                    &mut SamplerFailure { target, selector },
                );
                assert!(
                    matches!(result.plan(),Err(CompileError::SamplerSelection {node,..}) if *node==target)
                );
            });
            assert_eq!(actual.bytes_current, 0);
            assert!(actual.bytes_max <= quote.construction_backing_bound().get());
        }
    }
    let result = compile_with_issuer(&ir, &RenderConfig::new(profile), ArenaPolicy::Reuse, || {
        Some(crate::plan::PlanId::FILL)
    });
    assert_eq!(result.plan().unwrap().prepared_sampler_maps().len(), 2);
    assert!(
        rendered(result.into_plan().unwrap(), profile)
            .iter()
            .any(|s| *s != 0.0)
    );
}

#[test]
fn full_plan_view_matches_actual_deep_clone_plus_each_shared_payload_view() {
    let mut witnesses = std::collections::BTreeSet::new();
    for case in cases().into_iter().filter(|case| case.admits) {
        let original = Arc::new(compile_case(&case).into_plan().unwrap());
        let mut held = None;
        let actual = measure_allocations(|| held = Some(Arc::new((*original).clone())));
        let held = held.unwrap();
        let mut full = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || full = Some(held.retained_view_backing_bytes().unwrap())
            ),
            0
        );
        let shared_pcm: u64 = held
            .prepared_samples()
            .iter()
            .map(|sample| sample.storage_backing_bytes().unwrap().get())
            .sum();
        let shared_selectors: u64 = held
            .prepared_sampler_maps()
            .iter()
            .map(|map| map.selector_view_backing_bytes().unwrap().get())
            .sum();
        assert_eq!(
            i128::from(actual.bytes_current)
                + i128::from(shared_pcm)
                + i128::from(shared_selectors),
            i128::from(full.unwrap().get()),
            "{}",
            case.name
        );
        let mut alias = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| alias = Some(Arc::clone(&held))),
            0
        );
        assert_eq!(
            alias.unwrap().retained_view_backing_bytes().unwrap(),
            full.unwrap()
        );
        witnesses.insert(case.name);
    }
    for required in [
        "audio Script",
        "runtime and internal producers",
        "FirstMatch shared map",
        "singleton shared map",
    ] {
        assert!(witnesses.contains(required));
    }
}

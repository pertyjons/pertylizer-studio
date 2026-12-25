use super::*;
use crate::{
    controller::{ControllerKind, MidiCcNumber},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    quantities::{
        Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
        SampleRate, Seconds, Velocity,
    },
    schedule::{
        CompiledPayload, PlanEvent,
        exact::{ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent},
    },
    time::{FrameCount, PlanPosition},
};
fn input(plan: &CompiledPlan, exact: bool, populated: bool) -> MixedCompiledInput {
    let slot = plan.resolve_note(NodeId::new(2)).unwrap();
    let key = MidiNote::new(60).unwrap();
    if exact {
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let mut events = Vec::new();
        if populated {
            for at in [0, 100, 200] {
                let slot = if at == 100 {
                    plan.resolve_note(NodeId::new(12)).unwrap_or(slot)
                } else {
                    slot
                };
                let note = issuer.issue().unwrap();
                events.push(ExactPlanEvent::new(
                    PlanPosition::new(at),
                    ExactCompiledPayload::NoteOn {
                        slot,
                        key,
                        velocity: Velocity::FULL,
                        note,
                        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                    },
                ));
                events.push(ExactPlanEvent::new(
                    PlanPosition::new(at + 20),
                    ExactCompiledPayload::NoteOff { slot, key, note },
                ));
            }
        }
        MixedCompiledInput::Exact(
            AdmittedExactCompiledStream::admit(plan, &issuer, &events).unwrap(),
        )
    } else {
        let mut events = Vec::new();
        if populated {
            for at in [0, 100, 200] {
                let slot = if at == 100 {
                    plan.resolve_note(NodeId::new(12)).unwrap_or(slot)
                } else {
                    slot
                };
                events.push(PlanEvent::new(
                    PlanPosition::new(at),
                    CompiledPayload::NoteOn {
                        slot,
                        key,
                        velocity: Velocity::FULL,
                    },
                ));
                events.push(PlanEvent::new(
                    PlanPosition::new(at + 20),
                    CompiledPayload::NoteOff { slot, key },
                ));
            }
        }
        MixedCompiledInput::Keyed(AdmittedCompiledStream::admit(plan, &events).unwrap())
    }
}
fn compare(
    plan: CompiledPlan,
    input: MixedCompiledInput,
    live: NoteSlot,
    routes: Vec<MixedControllerRoute>,
    expected: Result<(), MixedTargetError>,
) {
    let new = MixedTargetAdmission::admit_input(plan.clone(), input.clone(), live, routes.clone());
    let old = MixedTargetAdmission::admit_input_original(plan, input, live, routes);
    assert_eq!(new.as_ref().map(|_| ()).map_err(|e| e.reason()), expected);
    assert_eq!(old.as_ref().map(|_| ()).map_err(|e| e.reason()), expected);
    match (new, old) {
        (Ok(new), Ok(old)) => assert_eq!(format!("{new:?}"), format!("{old:?}")),
        (Err(new), Err(old)) => {
            let (np, ns, nl) = new.into_inputs();
            let (op, os, ol) = old.into_inputs();
            assert_eq!(np, op);
            assert_eq!(ns, os);
            assert_eq!(nl, ol);
        }
        _ => panic!("target admission changed"),
    }
}
#[test]
fn bounded_outer_admission_preserves_keyed_exact_targets_and_foreign_input_recovery() {
    for plan in [
        crate::identity::grouped_plan_for_tests(),
        crate::identity::grouped_mixed_groups_plan(),
    ] {
        let live = plan.resolve_note(NodeId::new(2)).unwrap();
        for exact in [false, true] {
            for populated in [false, true] {
                let source = input(&plan, exact, populated);
                compare(plan.clone(), source.clone(), live, Vec::new(), Ok(()));
                compare(
                    plan.clone(),
                    source.clone(),
                    NoteSlot::new(plan.id(), usize::MAX),
                    Vec::new(),
                    Err(MixedTargetError::UnrepresentableTarget {
                        slot: NoteSlot::new(plan.id(), usize::MAX),
                    }),
                );
                let other = crate::identity::grouped_mixed_groups_plan();
                let foreign = other.resolve_note(NodeId::new(2)).unwrap();
                compare(
                    plan.clone(),
                    source,
                    foreign,
                    Vec::new(),
                    Err(MixedTargetError::ForeignPlan),
                );
            }
        }
    }
}
pub(crate) fn controller_plan() -> CompiledPlan {
    let voice = ExecutionScope::Voice;
    let global = ExecutionScope::Global;
    let cc = MidiCcNumber::new(74).unwrap();
    let mut graph = GraphIr::builder();
    for (id, kind, scope) in [
        (
            1,
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::new(0.3).unwrap(),
            },
            voice,
        ),
        (
            2,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            voice,
        ),
        (3, IrNodeKind::Amplifier, voice),
        (
            70,
            IrNodeKind::Controller {
                kind: ControllerKind::MidiCc(cc),
            },
            global,
        ),
        (
            71,
            IrNodeKind::Controller {
                kind: ControllerKind::MidiCc(cc),
            },
            global,
        ),
        (80, IrNodeKind::Amplifier, global),
        (81, IrNodeKind::Amplifier, global),
        (90, IrNodeKind::Output, global),
    ] {
        graph = graph.node(NodeId::new(id), kind, scope);
    }
    for (from, to, port, domain) in [
        (1, 3, PortId::FIRST, SignalDomain::Audio),
        (2, 3, crate::node::AMPLIFIER_CONTROL, SignalDomain::Control),
        (3, 80, PortId::FIRST, SignalDomain::Audio),
        (
            70,
            80,
            crate::node::AMPLIFIER_CONTROL,
            SignalDomain::Control,
        ),
        (80, 81, PortId::FIRST, SignalDomain::Audio),
        (
            71,
            81,
            crate::node::AMPLIFIER_CONTROL,
            SignalDomain::Control,
        ),
        (81, 90, PortId::FIRST, SignalDomain::Audio),
    ] {
        graph = graph.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), port),
            domain,
        );
    }
    finish_controller_plan(graph, voice)
}
fn finish_controller_plan(graph: crate::ir::GraphIrBuilder, voice: ExecutionScope) -> CompiledPlan {
    let graph = graph
        .tuning(
            voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![
                NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::NONE,
                },
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::measured(2),
                },
            ],
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let profile = crate::profile::HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    crate::compile::compile(&graph, &crate::compile::RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}
pub(crate) fn routes(plan: &CompiledPlan) -> Vec<MixedControllerRoute> {
    [71, 70]
        .into_iter()
        .map(|id| {
            MixedControllerRoute::new(
                MidiCcNumber::new(74).unwrap(),
                Some(
                    crate::quantities::MidiChannel::new(if id == 71 { 2 } else { 1 })
                        .expect("valid channel"),
                ),
                plan.resolve_controller(NodeId::new(id)).unwrap(),
            )
        })
        .collect()
}
#[test]
fn bounded_controller_sort_preserves_order_and_first_duplicate_slot_refusal() {
    let plan = controller_plan();
    let live = plan.resolve_note(NodeId::new(2)).unwrap();
    compare(
        plan.clone(),
        input(&plan, false, true),
        live,
        routes(&plan),
        Ok(()),
    );
    let a = MixedControllerRoute::new(
        MidiCcNumber::new(74).unwrap(),
        None,
        plan.resolve_controller(NodeId::new(70)).unwrap(),
    );
    let b = MixedControllerRoute::new(
        MidiCcNumber::new(74).unwrap(),
        None,
        plan.resolve_controller(NodeId::new(71)).unwrap(),
    );
    for (routes, last) in [(vec![a, b], b), (vec![b, a], a)] {
        compare(
            plan.clone(),
            input(&plan, false, true),
            live,
            routes,
            Err(MixedTargetError::ControllerRoute {
                slot: last.slot().parameter(),
            }),
        );
    }
}
#[test]
fn target_quote_is_pure_and_covers_new_construction_retention_and_moved_controller_free() {
    for routed in [false, true] {
        let plan = controller_plan();
        let source = input(&plan, true, true);
        let live = plan.resolve_note(NodeId::new(2)).unwrap();
        let routes = if routed { routes(&plan) } else { Vec::new() };
        let moved_controller_bytes = routes.capacity() * size_of::<MixedControllerRoute>();
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                quote = Some(MixedTargetStorageQuote::for_input(&plan, &source, &routes).unwrap());
            }),
            0
        );
        let quote = quote.unwrap();
        let mut held = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            held = Some(MixedTargetAdmission::admit_input(plan, source, live, routes).unwrap());
        });
        let held = held.unwrap();
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        let new_retained = u64::try_from(measured.bytes_current).unwrap()
            + u64::try_from(moved_controller_bytes).unwrap();
        assert_eq!(
            new_retained,
            held.retained_new_backing_bytes().unwrap().get()
        );
        assert_eq!(
            held.retained_new_backing_bytes().unwrap(),
            quote.retained_new_backing_bound()
        );
    }
}
#[test]
fn every_outer_and_partition_array_failure_recovers_original_inputs_without_new_backing() {
    for routed in [false, true] {
        let baseline_plan = if routed {
            controller_plan()
        } else {
            crate::identity::grouped_mixed_groups_plan()
        };
        let baseline_source = input(&baseline_plan, false, true);
        let live = baseline_plan.resolve_note(NodeId::new(2)).unwrap();
        let arrays = if routed { 18 } else { 17 };
        let plan = baseline_plan.clone();
        let source = baseline_source.clone();
        let controllers = if routed { routes(&plan) } else { Vec::new() };
        let mut held = None;
        let success = crate::tests::render_allocation::measure_allocations(|| {
            held = Some(
                crate::compile::storage::faults::after(
                    crate::compile::storage::PreparationStage::MixedTargetBinding,
                    arrays,
                    || MixedTargetAdmission::admit_input(plan, source, live, controllers),
                )
                .unwrap(),
            );
        });
        assert_eq!(success.count_total, u64::try_from(arrays + 3).unwrap());
        assert_eq!(
            held.as_ref().unwrap().compiled_slots().len(),
            if routed { 1 } else { 2 }
        );
        drop(held);
        for after in 0..arrays {
            let plan = baseline_plan.clone();
            let source = baseline_source.clone();
            let controllers = if routed { routes(&plan) } else { Vec::new() };
            let moved_controller_bytes = controllers.capacity() * size_of::<MixedControllerRoute>();
            let mut refused = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                refused = Some(
                    crate::compile::storage::faults::after(
                        crate::compile::storage::PreparationStage::MixedTargetBinding,
                        after,
                        || MixedTargetAdmission::admit_input(plan, source, live, controllers),
                    )
                    .unwrap_err(),
                );
            });
            let refused = refused.unwrap();
            assert!(matches!(
                refused.reason(),
                MixedTargetError::Storage(
                    crate::compile::storage::PreparationStorageError::Allocation { .. }
                )
            ));
            assert_eq!(
                i128::from(measured.bytes_current)
                    + i128::try_from(moved_controller_bytes).unwrap(),
                i128::try_from(size_of::<MixedTargetFailure>()).unwrap()
            );
            let (plan, source, slot) = refused.into_inputs();
            assert_eq!(plan, baseline_plan);
            assert_eq!(source, baseline_source);
            assert_eq!(slot, live);
        }
    }
}

#[test]
fn unsupported_writer_precedes_target_expansion_and_invalid_controller_routes() {
    let plan = controller_plan();
    let slot = plan.resolve_note(NodeId::new(2)).unwrap();
    let parameter = plan
        .resolve_controller(NodeId::new(70))
        .unwrap()
        .parameter();
    let events = [
        PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(10),
            CompiledPayload::SetParameter {
                slot: parameter,
                value: crate::quantities::ParameterValue::saturating(0.5),
            },
        ),
    ];
    let source = MixedCompiledInput::Keyed(AdmittedCompiledStream::admit(&plan, &events).unwrap());
    let mut invalid_routes = routes(&plan);
    invalid_routes.extend(routes(&plan));
    compare(
        plan,
        source,
        slot,
        invalid_routes,
        Err(MixedTargetError::UnsupportedCompiledWriter { event_index: 1 }),
    );
}
#[test]
fn impossible_target_shapes_refuse_before_any_allocation() {
    let partition = MixedPartitionStorageQuote::for_shape(
        crate::compile::storage::PreparationEntries::new(1),
        crate::compile::storage::PreparationEntries::new(1),
        crate::compile::storage::PreparationEntries::new(1),
    )
    .unwrap();
    for (events, controllers) in [(usize::MAX, 0), (0, usize::MAX)] {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert!(
                    MixedTargetStorageQuote::for_shape(
                        partition,
                        crate::compile::storage::PreparationEntries::new(events),
                        crate::compile::storage::PreparationEntries::new(controllers)
                    )
                    .is_err()
                );
            }),
            0
        );
    }
}

#[test]
fn repeated_long_stream_retains_only_the_plans_target_capacity() {
    let plan = controller_plan();
    let live = plan.resolve_note(NodeId::new(2)).unwrap();
    let events: Vec<_> = (0..512)
        .flat_map(|index| {
            [
                PlanEvent::new(
                    PlanPosition::new(index * 100),
                    CompiledPayload::NoteOn {
                        slot: live,
                        key: MidiNote::new(60).unwrap(),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(index * 100 + 20),
                    CompiledPayload::NoteOff {
                        slot: live,
                        key: MidiNote::new(60).unwrap(),
                    },
                ),
            ]
        })
        .collect();
    let source = MixedCompiledInput::Keyed(AdmittedCompiledStream::admit(&plan, &events).unwrap());
    let binding =
        MixedTargetAdmission::admit_input(plan.clone(), source, live, Vec::new()).unwrap();
    assert_eq!(binding.compiled_slots.capacity(), plan.note_targets().len());
    assert_eq!(binding.compiled_slots.len(), 1);
    assert!(binding.compiled_slots.capacity() < events.len());
}

#[test]
fn invalid_compiled_slots_preserve_sorted_semantic_error_and_later_writer_precedence() {
    let plan = controller_plan();
    let live = plan.resolve_note(NodeId::new(2)).unwrap();
    let first_invalid = NoteSlot::new(plan.id(), plan.note_targets().len());
    let last_invalid = NoteSlot::new(plan.id(), usize::MAX);
    let key = MidiNote::new(60).unwrap();
    let mut events = Vec::new();
    for (slot, at) in [(live, 0), (last_invalid, 100), (first_invalid, 200)] {
        events.push(PlanEvent::new(
            PlanPosition::new(at),
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            },
        ));
        events.push(PlanEvent::new(
            PlanPosition::new(at + 20),
            CompiledPayload::NoteOff { slot, key },
        ));
    }
    let source = MixedCompiledInput::Keyed(AdmittedCompiledStream::admit(&plan, &events).unwrap());
    compare(
        plan.clone(),
        source,
        last_invalid,
        Vec::new(),
        Err(MixedTargetError::UnrepresentableTarget {
            slot: first_invalid,
        }),
    );
    events.push(PlanEvent::new(
        PlanPosition::new(300),
        CompiledPayload::SetParameter {
            slot: plan
                .resolve_controller(NodeId::new(70))
                .unwrap()
                .parameter(),
            value: crate::quantities::ParameterValue::saturating(0.5),
        },
    ));
    let source = MixedCompiledInput::Keyed(AdmittedCompiledStream::admit(&plan, &events).unwrap());
    compare(
        plan,
        source,
        live,
        Vec::new(),
        Err(MixedTargetError::UnsupportedCompiledWriter { event_index: 6 }),
    );
}

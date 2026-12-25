//! Refusals, budgets and advisory costs.
use super::*;

/// One source through one mix channel with two sends — one post-fader, one pre-fader —
/// into two buses, every strip into one master sum (`SOUND-INV-034`): two buses and two
/// sends on one channel, counted from the IR rather than from a declaration.
pub(super) fn one_channel_two_sends_two_buses() -> GraphIr {
    use perty_engine::ir::BusTag;
    const STRIP: NodeId = NodeId::new(30);
    const POST: NodeId = NodeId::new(31);
    const PRE: NodeId = NodeId::new(32);
    const ENTRY_A: NodeId = NodeId::new(33);
    const STRIP_A: NodeId = NodeId::new(34);
    const ENTRY_B: NodeId = NodeId::new(35);
    const STRIP_B: NodeId = NodeId::new(36);
    const MASTER: NodeId = NodeId::new(37);
    let channel = || IrNodeKind::Channel {
        fader: perty_engine::quantities::Amplitude::UNITY,
        pan: perty_engine::controller::BipolarValue::ZERO,
        muted: false,
    };
    let audio = |from: NodeId, to: NodeId| ((from, PortId::FIRST), (to, PortId::FIRST));
    let mut builder = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Voice)
        .node(STRIP, channel(), ExecutionScope::Channel(ChannelTag::FIRST))
        .node(
            POST,
            IrNodeKind::PostFaderSend {
                fader: perty_engine::quantities::Amplitude::UNITY,
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
                level: perty_engine::quantities::Amplitude::UNITY,
            },
            ExecutionScope::Channel(ChannelTag::FIRST),
        )
        .node(
            PRE,
            IrNodeKind::Send {
                level: perty_engine::quantities::Amplitude::UNITY,
                muted: false,
            },
            ExecutionScope::Channel(ChannelTag::FIRST),
        )
        .node(ENTRY_A, IrNodeKind::Mix, ExecutionScope::Bus(BusTag::FIRST))
        .node(STRIP_A, channel(), ExecutionScope::Bus(BusTag::FIRST))
        .node(
            ENTRY_B,
            IrNodeKind::Mix,
            ExecutionScope::Bus(BusTag::new(1)),
        )
        .node(STRIP_B, channel(), ExecutionScope::Bus(BusTag::new(1)))
        .node(MASTER, IrNodeKind::Mix, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global);
    for (from, to) in [
        (SOURCE, STRIP),
        (SOURCE, POST),
        (SOURCE, PRE),
        (POST, ENTRY_A),
        (PRE, ENTRY_B),
        (ENTRY_A, STRIP_A),
        (ENTRY_B, STRIP_B),
        (STRIP, MASTER),
        (STRIP_A, MASTER),
        (STRIP_B, MASTER),
        (MASTER, OUTPUT),
    ] {
        let (from, to) = audio(from, to);
        builder = builder.connect(from, to, SignalDomain::Audio);
    }
    builder
        .declaring(declared())
        .build()
        .expect("a channel with two sends into two buses is a readable plan")
}

#[test]
fn every_limit_a_plan_can_exceed_has_a_refusal_case() {
    // `HOST-INV-007`'s conformance row, made checkable: the cases cover the
    // admission-checked set exactly — no field without a case, and no case for a field
    // that cannot be exceeded.
    let host = profile(256, ChannelLayout::Mono);
    let mut covered: Vec<ResourceField> = refusal_cases(&host)
        .into_iter()
        .map(|(field, _, _)| field)
        .collect();
    covered.sort_unstable();
    let before_dedup = covered.len();
    covered.dedup();
    assert_eq!(before_dedup, covered.len(), "a field has two cases");

    let mut checked: Vec<ResourceField> = ResourceField::ALL
        .into_iter()
        .filter(|field| field.is_admission_checked())
        .collect();
    checked.sort_unstable();

    assert_eq!(
        covered, checked,
        "the refusal cases and the admission-checked set have diverged"
    );
    // Thirty-four: P07-S005 adds actual script host usage; `authored_runtime_event_share` and `internal_event_share` joined when
    // `PlanDeclarations` gained the two declarations that let a plan state what those
    // shares bound. Before that each share was reported against itself and no plan could
    // exceed it, which is why `HOST-INV-007`'s conformance row could not be satisfied for
    // them. `session_event_share` and `release_hold_capacity` joined in the two slices
    // before that, each for the same kind of reason, and `mod_matrix_slots_per_voice`
    // joined with `P07-S001`, when a modulation edge became a slot a plan can spend.
    assert_eq!(checked.len(), 38, "the admission-checked set changed size");
}

#[test]
fn each_refusal_names_its_field_both_amounts_and_the_responsible_object() {
    let host = profile(256, ChannelLayout::Mono);
    for (field, ir, profile) in refusal_cases(&host) {
        assert_refused(field, &ir, profile);
    }
}

#[test]
fn an_admitted_sum_fits_a_budget_equal_to_its_own_prepared_bytes() {
    // `SOUND-INV-031`'s inserted operations are counted exactly at preflight: an
    // independent read set a sum's prepared budget to the figure its own admitted report
    // stated and found the plan refused with a larger request, because the preflight
    // charged an accumulate for a summed port of one cable. The report's figure is the
    // plan's cost, and a budget equal to it admits the plan.
    const MIX: NodeId = NodeId::new(26);
    let host = profile(256, ChannelLayout::Stereo);
    let summed = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .node(MIX, IrNodeKind::Mix, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (MIX, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (MIX, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a summed source is a readable plan");
    let outcome = compile(&summed, &RenderConfig::new(host));
    assert!(outcome.plan().is_ok(), "{:?}", outcome.plan().err());
    let requested = |field: ResourceField| {
        outcome
            .report()
            .rows()
            .iter()
            .find(|row| row.field() == field)
            .map(|row| match row.requested() {
                ResourceAmount::Bytes(bytes) => bytes.get(),
                other => panic!("{field:?} is not a byte row: {other:?}"),
            })
            .expect("the row exists")
    };
    let prepared = requested(ResourceField::PreparedImmutableBytes);
    let mutable = requested(ResourceField::MutableStateBytes);
    let scratch = requested(ResourceField::BufferScratchBytes);
    let bytes = |value: u64| PreparedBytes::limit(value).expect("positive");
    let mut groups = Groups::of(&host);
    groups.memory = MemoryLimits::new(bytes(prepared), bytes(mutable), bytes(scratch))
        .expect("the reported figures are above zero");
    let exact = compile(&summed, &RenderConfig::new(groups.build(&host)));
    assert!(
        exact.plan().is_ok(),
        "a budget equal to the report's own figures admits the plan: {:?}",
        exact.plan().err()
    );
}

#[test]
fn a_memory_refusal_names_the_node_rather_than_the_plan() {
    // `HOST-INV-014` plus `HOST-INV-007`: the aggregate is the compiler's, and the
    // refusal points at the node that dominates it.
    let host = profile(256, ChannelLayout::Mono);
    let sine = source_plan(IrNodeKind::Sine {
        frequency: Hertz::new(440.0).expect("finite"),
        amplitude: Amplitude::new(0.5).expect("finite"),
    });
    let mut groups = Groups::of(&host);
    groups.memory = MemoryLimits::new(
        PreparedBytes::limit(1 << 20).expect("positive"),
        PreparedBytes::limit(1).expect("positive"),
        PreparedBytes::limit(1 << 20).expect("positive"),
    )
    .expect("the overridden capacities are above zero");
    match compile(&sine, &RenderConfig::new(groups.build(&host))).plan() {
        Err(CompileError::LimitExceeded {
            field, responsible, ..
        }) => {
            assert_eq!(*field, ResourceField::MutableStateBytes);
            assert_eq!(
                *responsible,
                IrObject::Node(SOURCE),
                "the only stateful node must be named, not the plan"
            );
        }
        other => panic!("expected a mutable-state refusal, got {other:?}"),
    }
}

#[test]
fn the_advisory_cost_budget_warns_and_never_refuses() {
    // `HOST-INV-015`. The plan declares 512 voices, which EVD-0003's slope puts at about
    // 60% of one core at 44.1 kHz — four times the 0.15 budget — and it still compiles.
    let host = profile(256, ChannelLayout::Mono);
    // `P06-S001`: the voices the cost model prices are derived from the producers' identity
    // ranges, so the plan declares a producer of 512 simultaneous notes rather than a count.
    let plan = declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(512),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(512),
        voices_per_instrument: VoiceCount::measured(128),
        ..PlanDeclarations::default()
    });

    let outcome = compile(&plan, &RenderConfig::new(host));
    assert!(
        outcome.plan().is_ok(),
        "an advisory field may not produce a CompileError"
    );
    let warning = outcome
        .warnings()
        .iter()
        .copied()
        .find(|warning| matches!(warning, CompileWarning::AdvisoryBudgetExceeded { .. }))
        .expect("the cost budget must warn");
    match warning {
        CompileWarning::AdvisoryBudgetExceeded {
            field,
            predicted,
            permitted,
            ..
        } => {
            assert_eq!(field, ResourceField::PredictedQuantumCostRatio);
            let rendered = warning.to_string();
            assert!(rendered.contains(&predicted.to_string()));
            assert!(rendered.contains(&permitted.to_string()));
        }
        other => panic!("expected the advisory budget warning, got {other:?}"),
    }
}

#[test]
fn no_advisory_field_can_produce_a_compile_error() {
    // The other half of `HOST-INV-015`: even a wildly over-budget prediction compiles.
    let host = profile(256, ChannelLayout::Mono);
    let mut groups = Groups::of(&host);
    groups.cost = CostBudget::new(CostRatio::limit(f32::MIN_POSITIVE).expect("positive"))
        .expect("the overridden capacities are above zero");
    // One producer of one note, so the cost model prices one voice and the advisory budget —
    // set below any positive cost — has something to warn about.
    let plan = declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(1),
        voices_per_instrument: VoiceCount::measured(1),
        ..PlanDeclarations::default()
    });
    let outcome = compile(&plan, &RenderConfig::new(groups.build(&host)));
    assert!(outcome.plan().is_ok());
    assert_eq!(outcome.warnings().len(), 1);
}

#[test]
fn the_report_carries_the_script_work_aggregate_with_no_threshold() {
    // Instructions times evaluations, present from Phase 1 and bounded by nothing until
    // Phase 7 can measure a per-instruction cost. A limit with no value is not a limit.
    let host = profile(256, ChannelLayout::Mono);
    let plan = declaring(PlanDeclarations {
        programs: vec![IrProgram::new(
            ProgramId::new(7),
            InstructionCount::measured(64),
            SlotCount::NONE,
            SlotCount::NONE,
            SlotCount::NONE,
            SlotCount::NONE,
            SlotCount::NONE,
            SlotCount::NONE,
            SlotCount::NONE,
            4,
        )],
        ..PlanDeclarations::default()
    });

    let outcome = compile(&plan, &RenderConfig::new(host));
    let reported = outcome.report().reported();
    assert_eq!(reported.script_instructions_per_quantum().get(), 256);
    assert_eq!(
        reported.script_work_contributor(),
        IrObject::Program(ProgramId::new(7))
    );
    assert!(
        !ResourceField::ALL
            .into_iter()
            .any(|field| field.name() == "script_instructions_per_quantum"),
        "the aggregate is a reported quantity, not a profile field"
    );
}

#[test]
fn the_report_says_whether_the_capabilities_were_queried_or_declared() {
    let host = profile(256, ChannelLayout::Mono);
    let outcome = compile(&GraphIr::empty(), &RenderConfig::new(host));
    assert_eq!(
        outcome.report().capability_source(),
        perty_engine::profile::CapabilitySource::Harness,
        "a report quoting a profile must be able to say which it was"
    );
}

#[test]
fn admission_stays_linear_in_the_node_count() {
    // A ceiling, not a benchmark. `SOUND-INV-021` added two per-scope figures to the resource
    // report, and the obvious form of each asks every node whether its scope holds a playable
    // node — a scan inside a scan. That is quadratic in a plan the profile admits, it runs
    // twice per compile (the preflight report and the exact one), and an *oversized* plan pays
    // it **before** the `max_nodes` refusal that would have rejected it. A review of the
    // finished branch found it.
    //
    // Measured on this machine, at 4 096 nodes in release: **479 ms** with the quadratic form
    // and **4.5 ms** with the linear one. The ceiling below sits between them with two orders
    // of magnitude of headroom over the linear figure, so it is not a timing comparison a
    // loaded machine can lose — it fails only for a shape that is not linear.
    const NODES: u32 = 4_096;
    const CEILING: std::time::Duration = std::time::Duration::from_millis(400);

    let mut builder = GraphIr::builder().node(
        NodeId::new(0),
        IrNodeKind::Constant {
            level: perty_engine::quantities::Amplitude::UNITY,
        },
        ExecutionScope::Voice,
    );
    let mut previous = NodeId::new(0);
    for index in 1..NODES {
        let id = NodeId::new(index);
        builder = builder
            .node(
                id,
                IrNodeKind::Gain {
                    factor: perty_engine::quantities::Gain::UNITY,
                },
                ExecutionScope::Voice,
            )
            .connect(
                (previous, PortId::FIRST),
                (id, PortId::FIRST),
                SignalDomain::Audio,
            );
        previous = id;
    }
    let output = NodeId::new(NODES);
    let ir = builder
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (previous, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a chain is a readable plan");

    let started = std::time::Instant::now();
    let outcome = compile(&ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)));
    let elapsed = started.elapsed();
    assert!(
        outcome.into_plan().is_ok(),
        "the chain has to admit, or the timing measures a refusal path instead"
    );
    assert!(
        elapsed < CEILING,
        "admitting {NODES} nodes took {elapsed:?}, past the {CEILING:?} ceiling — the report's \
         per-scope figures are scanning per node again"
    );
}

pub(super) fn script_hosts_over_limit(host: &HostProfile) -> GraphIr {
    use perty_engine::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let mut builder = GraphIr::builder()
        .node(NodeId::new(90), IrNodeKind::Silence, ExecutionScope::Global)
        .node(NodeId::new(91), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(90), PortId::FIRST),
            (NodeId::new(91), PortId::FIRST),
            SignalDomain::Audio,
        );
    for index in 0..=host.limits().script().script_host_slots_per_voice().get() {
        let mut identity = ScriptIdentity::new(
            NodeId::new(1000 + index),
            ScriptStateId::new(1),
            ProjectSeed::new(1),
        );
        let program = identity
            .compile_control("out = 0", host.capabilities().sample_rate(), &[])
            .expect("program");
        builder = builder.script(program, ExecutionScope::Voice);
    }
    builder.build().expect("IR")
}

#[test]
fn capture_report_distinguishes_absent_settings_from_declared_configuration() {
    use perty_engine::profile::{CaptureLimits, CaptureLimitsInput};
    use perty_engine::quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, ProjectionTickCount,
        TrackedInputNoteCount,
    };
    use perty_engine::recording::{CaptureError, CaptureLayout};
    use perty_engine::report::Fit;

    let host = profile(256, ChannelLayout::Mono);
    let mut groups = Groups::of(&host);
    let ir = source_plan(IrNodeKind::Silence);
    let absent = compile(&ir, &RenderConfig::new(host));
    assert!(absent.plan().is_ok());
    for field in ResourceField::ALL
        .into_iter()
        .filter(|f| f.is_capture_configuration())
    {
        let row = absent.report().row(field).unwrap();
        assert_eq!(row.available(), ResourceAmount::NotConfigured);
        assert_eq!(row.requested(), ResourceAmount::NotConfigured);
        assert_eq!(row.fit(), Fit::NotConfigured);
    }
    assert!(matches!(
        CaptureLayout::for_payload::<u64>(groups.recording),
        Err(CaptureError::MissingConfiguration)
    ));
    let input = CaptureLimitsInput {
        max_tracked_input_notes: TrackedInputNoteCount::limit(64).unwrap(),
        max_capture_sources: CaptureSourceCount::limit(2).unwrap(),
        max_capture_passes: CapturePassCount::limit(3).unwrap(),
        max_pending_capture_results: CaptureResultCount::limit(4).unwrap(),
        max_capture_bytes: PreparedBytes::limit(1).unwrap(),
        max_audio_capture_frames: FrameCount::new(123),
        max_projection_ticks: ProjectionTickCount::limit(456).unwrap(),
        capture_lateness_allowance: FrameCount::ZERO,
    };
    groups.recording = groups
        .recording
        .with_capture(CaptureLimits::new(input).unwrap())
        .unwrap();
    assert!(matches!(
        CaptureLayout::for_payload::<u64>(groups.recording),
        Err(CaptureError::ByteBudget { .. })
    ));
    // A declared setting is not storage admission: the graph can render even when
    // the capture byte budget cannot hold one cell. No arm is inferred from Within.
    let configured = compile(&ir, &RenderConfig::new(groups.build(&host)));
    assert!(configured.plan().is_ok());
    for (field, amount) in [
        (
            ResourceField::MaxTrackedInputNotes,
            ResourceAmount::TrackedInputNotes(input.max_tracked_input_notes),
        ),
        (
            ResourceField::MaxCaptureSources,
            ResourceAmount::CaptureSources(input.max_capture_sources),
        ),
        (
            ResourceField::MaxCapturePasses,
            ResourceAmount::CapturePasses(input.max_capture_passes),
        ),
        (
            ResourceField::MaxPendingCaptureResults,
            ResourceAmount::CaptureResults(input.max_pending_capture_results),
        ),
        (
            ResourceField::MaxCaptureBytes,
            ResourceAmount::Bytes(input.max_capture_bytes),
        ),
        (
            ResourceField::MaxAudioCaptureFrames,
            ResourceAmount::Frames(input.max_audio_capture_frames),
        ),
        (
            ResourceField::MaxProjectionTicks,
            ResourceAmount::ProjectionTicks(input.max_projection_ticks),
        ),
        (
            ResourceField::CaptureLatenessAllowance,
            ResourceAmount::Frames(FrameCount::ZERO),
        ),
    ] {
        let row = configured.report().row(field).unwrap();
        assert_eq!(row.available(), amount);
        assert_eq!(row.requested(), amount);
        assert_eq!(row.fit(), Fit::Within);
    }
}

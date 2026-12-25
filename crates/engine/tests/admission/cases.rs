//! Every plan that exceeds one limit.
use super::*;

/// Rebuild a profile's limits with one group replaced.
pub(super) struct Groups {
    stream: StreamLimits,
    pub(super) graph: GraphLimits,
    voices: VoiceLimits,
    pub(super) events: EventLimits,
    observation: ObservationLimits,
    mixing: MixingLimits,
    pub(super) memory: MemoryLimits,
    script: ScriptLimits,
    pub(super) recording: RecordingLimits,
    pub(super) cost: CostBudget,
}

impl Groups {
    pub(super) fn of(profile: &HostProfile) -> Self {
        let limits = common::defaults_for(profile);
        Self {
            stream: limits.stream(),
            graph: limits.graph(),
            voices: limits.voices(),
            events: limits.events(),
            observation: limits.observation(),
            mixing: limits.mixing(),
            memory: limits.memory(),
            script: limits.script(),
            recording: limits.recording(),
            cost: limits.cost(),
        }
    }

    pub(super) fn build(self, profile: &HostProfile) -> HostProfile {
        let limits = RenderLimits::new(
            self.stream,
            self.graph,
            self.voices,
            self.events,
            self.observation,
            self.mixing,
            self.memory,
            self.script,
            self.recording,
            self.cost,
        )
        .expect("the overridden limits are internally consistent");
        HostProfile::new(profile.capabilities(), limits).expect("the profile is consistent")
    }
}

pub(super) fn count(value: u32) -> NodeCount {
    NodeCount::limit(value).expect("a positive capacity")
}

fn slots(value: u32) -> SlotCount {
    SlotCount::limit(value).expect("a positive capacity")
}

pub(super) fn events(value: u32) -> EventCount {
    EventCount::limit(value).expect("a positive capacity")
}

/// The smallest partition ADR-0046 clause 1 admits: six positive shares and one hold.
///
/// A test that overrides `max_events_per_quantum` must also supply a partition that
/// fits it, and this is the one that fits every cap of six or more.
pub(super) fn minimal_shares() -> ProducerShares {
    ProducerShares::new(
        events(1),
        events(1),
        events(1),
        events(1),
        events(1),
        events(1),
        events(1),
    )
    .expect("a valid minimal partition")
}

/// Compile and assert the refusal names `field`, both amounts, and an object.
pub(super) fn assert_refused(field: ResourceField, ir: &GraphIr, host: HostProfile) {
    let before = ir.clone();
    let outcome = compile(ir, &RenderConfig::new(host));

    let error = *outcome.plan().expect_err("this plan must be refused");
    match error {
        CompileError::LimitExceeded {
            field: named,
            requested,
            available,
            responsible,
        } => {
            assert_eq!(
                named, field,
                "expected a refusal on {field}, got one on {named}"
            );
            let rendered = CompileError::LimitExceeded {
                field: named,
                requested,
                available,
                responsible,
            }
            .to_string();
            assert!(
                rendered.contains(field.name()),
                "the message must name the field: {rendered}"
            );
            assert!(
                rendered.contains(&requested.to_string())
                    && rendered.contains(&available.to_string()),
                "the message must carry both amounts: {rendered}"
            );
            assert!(
                rendered.contains(&responsible.to_string()),
                "the message must name the responsible object: {rendered}"
            );
        }
        other => panic!("expected a limit refusal on {field}, got {other}"),
    }

    // A refusal is a report plus an error, never an error alone.
    assert_eq!(outcome.report().rows().len(), ResourceField::COUNT);
    assert_eq!(
        &before, ir,
        "admission must not touch the plan it was handed"
    );
}

/// The shared declarations with one voice-scope node to instantiate, so the derived voice
/// count is requested (`P06-S001`).
fn voiced_declares() -> GraphIr {
    GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(declared())
        .build()
        .expect("a voiced source into an output is a readable plan")
}

/// A source through two monitors into the output: two declared taps (`SOUND-INV-022`).
fn two_monitors() -> GraphIr {
    const FIRST_MONITOR: NodeId = NodeId::new(21);
    const SECOND_MONITOR: NodeId = NodeId::new(22);
    GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Voice)
        .node(FIRST_MONITOR, IrNodeKind::Monitor, ExecutionScope::Voice)
        .node(SECOND_MONITOR, IrNodeKind::Monitor, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (FIRST_MONITOR, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FIRST_MONITOR, PortId::FIRST),
            (SECOND_MONITOR, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_MONITOR, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(declared())
        .build()
        .expect("a monitored source is a readable plan")
}

/// One source through two mix channels into one sum: two compiled channels
/// (`SOUND-INV-031`), which admission counts from the IR rather than from a declaration.
fn two_channels() -> GraphIr {
    const FIRST_CHANNEL: NodeId = NodeId::new(23);
    const SECOND_CHANNEL: NodeId = NodeId::new(24);
    const MIX: NodeId = NodeId::new(25);
    let channel = || IrNodeKind::Channel {
        fader: perty_engine::quantities::Amplitude::UNITY,
        pan: perty_engine::controller::BipolarValue::ZERO,
        muted: false,
    };
    GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Voice)
        .node(
            FIRST_CHANNEL,
            channel(),
            ExecutionScope::Channel(ChannelTag::FIRST),
        )
        .node(
            SECOND_CHANNEL,
            channel(),
            ExecutionScope::Channel(ChannelTag::new(1)),
        )
        .node(MIX, IrNodeKind::Mix, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (FIRST_CHANNEL, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SOURCE, PortId::FIRST),
            (SECOND_CHANNEL, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FIRST_CHANNEL, PortId::FIRST),
            (MIX, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_CHANNEL, PortId::FIRST),
            (MIX, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (MIX, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("two channels into one sum is a readable plan")
}

/// A plan declaring one of everything the profile bounds, so a lowered limit bites.
pub(super) fn declared() -> PlanDeclarations {
    PlanDeclarations {
        delay_clock: None,
        voice_groups: Vec::new(),
        voice_group_grants: Vec::new(),
        compensation: perty_engine::latency::CompensationPolicy::default(),
        // One compiled producer, holding two notes and no obligations — compiled releases
        // use plan entitlements, so a compiled source declaring a hold is refused outright.
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(2),
        events_per_quantum: EventCount::measured(2),
        note_expansion_per_tick: EventCount::measured(2),
        scheduled_events_in_flight: EventCount::measured(2),
        mod_graph_nodes: NodeCount::measured(2),
        note_graph_nodes: NodeCount::measured(2),
        held_notes_per_take: HeldNoteCount::measured(2),
        recorded_events_per_take: EventCount::measured(2),
        // Today's behaviour: a full producer refuses. The stealing tests declare their own.
        stealing: perty_engine::ir::StealingPolicy::None,
        programs: vec![IrProgram::new(
            ProgramId::FIRST,
            InstructionCount::measured(2),
            SlotCount::measured(2),
            SlotCount::measured(2),
            SlotCount::measured(2),
            SlotCount::measured(2),
            SlotCount::measured(2),
            SlotCount::measured(2),
            SlotCount::measured(2),
            1,
        )],
        voices_per_instrument: VoiceCount::measured(2),
        authored_sources: Vec::new(),
        internal_producers: Vec::new(),
        runtime_parameters: Vec::new(),
    }
}

/// Every refusal case: the field it must be refused on, and the plan and profile that
/// do it.
///
/// Built as one table rather than as separate tests so that the coverage claim is
/// **checkable**: the test below asserts that the fields here are exactly the
/// admission-checked set, so a new limit cannot arrive without a case.
pub(super) fn refusal_cases(host: &HostProfile) -> Vec<(ResourceField, GraphIr, HostProfile)> {
    let silence = source_plan(IrNodeKind::Silence);
    let sine = source_plan(IrNodeKind::Sine {
        frequency: Hertz::new(440.0).expect("finite"),
        amplitude: Amplitude::new(0.5).expect("finite"),
    });
    // Two edges leaving one output port, which is what the fan-out row measures. Both
    // land on real input ports: since P02-T004 put structural validation ahead of the
    // limit checks — the arena's size is a function of the assignment, so the report
    // cannot be built before lowering — a fixture with an invalid cable would now be
    // refused for its cable rather than for the limit it was built to exceed.
    let fan_out = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .node(
            NodeId::new(20),
            IrNodeKind::Gain {
                factor: Gain::new(0.5).expect("finite"),
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SOURCE, PortId::FIRST),
            (NodeId::new(20), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");
    let declares = declaring(declared());
    // `SOUND-INV-027`: two modulation edges into one voice-scope parameter are two Mod
    // Matrix slots per voice, which a profile admitting one refuses. The source is in the
    // global scope, which may broadcast into a voice; the target is the sine's frequency,
    // the one semitone-law control there is.
    let modulated_voice = GraphIr::builder()
        .node(
            NodeId::new(30),
            IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform: LfoWaveform::Sine,
                rate: Hertz::new(2.0).expect("finite"),
                depth: NormalizedValue::FULL,
                phase_offset: PhaseOffset::ZERO,
                polarity: LfoPolarity::Bipolar,
                tempo_sync: None,
                seed: None,
            },
            ExecutionScope::Global,
        )
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).expect("finite"),
                amplitude: Amplitude::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (NodeId::new(30), PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            ModulationDepth::new(ModulationUnit::Semitones, 1.0).expect("finite"),
        )
        .modulate(
            (NodeId::new(30), PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            ModulationDepth::new(ModulationUnit::Semitones, 2.0).expect("finite"),
        )
        .build()
        .expect("readable plan");

    // ADR-0046 clause 1 raised the floor under two of these limits, so the shared
    // fixture's declaration of two no longer exceeds either. The cap cannot go below six
    // (six positive shares), and `max_scheduled_events_in_flight` cannot go below the
    // compiled floor, which is four here. Both rows therefore declare *more* instead of
    // budgeting less; the refusal under test is unchanged.
    let declares_seven_events = declaring(PlanDeclarations {
        events_per_quantum: EventCount::measured(7),
        ..declared()
    });
    let declares_five_in_flight = declaring(PlanDeclarations {
        scheduled_events_in_flight: EventCount::measured(5),
        ..declared()
    });

    let graph = |nodes: u32, edges: u32, fan_out: u32, mod_nodes: u32, note_nodes: u32| {
        let mut groups = Groups::of(host);
        groups.graph = GraphLimits::new(
            count(nodes),
            EdgeCount::limit(edges).expect("positive"),
            FanOut::limit(fan_out).expect("positive"),
            count(mod_nodes),
            count(note_nodes),
        )
        .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    let voices = |low: u32, high: u32, active: u32, held: u32| {
        let mut groups = Groups::of(host);
        groups.voices = VoiceLimits::new(
            VoiceCount::limit(low).expect("positive"),
            VoiceCount::limit(high).expect("positive"),
            VoiceCount::limit(active).expect("positive"),
            HeldNoteCount::limit(held).expect("positive"),
            FrameCount::new(128),
        )
        .expect("a consistent voice range");
        groups.build(host)
    };
    let event_limits = |per_quantum: u32, expansion: u32, in_flight: u32| {
        let mut groups = Groups::of(host);
        let horizon = groups.events.forward_event_horizon();
        groups.events = EventLimits::new(
            events(per_quantum),
            events(expansion),
            events(in_flight),
            horizon,
            QueueCapacities::new(events(1), events(16_384), events(256))
                .expect("the overridden capacities are above zero"),
            minimal_shares(),
        )
        .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    let taps = |limit: u32| {
        let mut groups = Groups::of(host);
        groups.observation = ObservationLimits::new(
            TapCount::limit(limit).expect("positive"),
            FrameCount::new(4_096),
            FrameCount::new(2_048),
        )
        .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    // A mixer node's output is stereo, so the profile that refuses one by count is a
    // stereo one; a mono stream would refuse the plan on its layout before its count.
    let stereo_mixing = |channels: u32, buses: u32, sends: u32| {
        let stereo = profile(256, ChannelLayout::Stereo);
        let mut groups = Groups::of(&stereo);
        groups.mixing = MixingLimits::new(
            MixChannelCount::limit(channels).expect("positive"),
            BusCount::limit(buses).expect("positive"),
            SendCount::limit(sends).expect("positive"),
        )
        .expect("the overridden capacities are above zero");
        groups.build(&stereo)
    };
    let memory = |immutable: u64, mutable: u64, scratch: u64| {
        let bytes = |value: u64| PreparedBytes::limit(value).expect("positive");
        let mut groups = Groups::of(host);
        groups.memory = MemoryLimits::new(bytes(immutable), bytes(mutable), bytes(scratch))
            .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    let script = |values: [u32; 8]| {
        let mut groups = Groups::of(host);
        groups.script = ScriptLimits::new(
            InstructionCount::limit(values[0]).expect("positive"),
            slots(values[1]),
            slots(values[2]),
            slots(values[3]),
            slots(values[4]),
            slots(values[5]),
            slots(values[6]),
            slots(values[7]),
            slots(16),
            slots(16),
        )
        .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    let matrix_slots = |per_voice: u32| {
        let mut groups = Groups::of(host);
        groups.script = ScriptLimits::new(
            InstructionCount::limit(256).expect("positive"),
            slots(32),
            slots(16),
            slots(16),
            slots(64),
            slots(16),
            slots(256),
            slots(4),
            slots(per_voice),
            slots(16),
        )
        .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    let recording = |held: u32, recorded: u32| {
        let mut groups = Groups::of(host);
        groups.recording = RecordingLimits::new(
            HeldNoteCount::limit(held).expect("positive"),
            events(recorded),
        )
        .expect("the overridden capacities are above zero");
        groups.build(host)
    };
    let big = 1_u64 << 20;

    vec![
        (
            ResourceField::MaxNodes,
            silence.clone(),
            graph(1, 64, 64, 32, 32),
        ),
        (
            ResourceField::MaxEdges,
            fan_out.clone(),
            graph(64, 1, 64, 32, 32),
        ),
        (
            ResourceField::MaxFanOutPerPort,
            fan_out,
            graph(64, 64, 1, 32, 32),
        ),
        (
            ResourceField::MaxModGraphNodes,
            declares.clone(),
            graph(64, 64, 64, 1, 32),
        ),
        (
            ResourceField::MaxNoteGraphNodes,
            declares.clone(),
            graph(64, 64, 64, 32, 1),
        ),
        (
            ResourceField::VoicesPerInstrument,
            declares.clone(),
            voices(1, 1, 512, 512),
        ),
        // `P06-S001`: the voice count is derived from the producers and requested only where a
        // voice-scope node exists to instantiate, so the case carries one.
        (
            ResourceField::MaxActiveVoices,
            voiced_declares(),
            voices(1, 128, 1, 512),
        ),
        (
            ResourceField::MaxHeldNotes,
            declares.clone(),
            voices(1, 128, 512, 1),
        ),
        (
            // The **share**, not the cap. A plan's statically knowable per-quantum
            // declaration is compiled work, and ADR-0046 clause 1 gives that class its own
            // entitlement; the cap it partitions is no longer something a plan requests.
            ResourceField::CompiledEventShare,
            declares_seven_events,
            event_limits(6, 128, 4_096),
        ),
        (
            // Two non-compiled producers that each fit alone but not together. Checking one
            // source at a time is not admission — the rule ADR-0046 states for authored
            // envelopes, and it holds for hold entitlements for the same reason.
            ResourceField::ReleaseHoldCapacity,
            declaring(PlanDeclarations {
                note_producers: vec![
                    NoteProducerDeclaration {
                        compiled: false,
                        simultaneous_notes: HeldNoteCount::measured(64),
                        simultaneous_holds: EventCount::measured(24),
                    },
                    NoteProducerDeclaration {
                        compiled: false,
                        simultaneous_notes: HeldNoteCount::measured(64),
                        simultaneous_holds: EventCount::measured(24),
                    },
                ],
                ..declared()
            }),
            {
                let mut groups = Groups::of(host);
                let horizon = groups.events.forward_event_horizon();
                let one = events(1);
                groups.events = EventLimits::new(
                    events(64),
                    events(128),
                    events(4_096),
                    horizon,
                    QueueCapacities::new(one, events(16_384), events(256))
                        .expect("the overridden capacities are above zero"),
                    ProducerShares::new(events(8), one, one, one, one, events(40), events(40))
                        .expect("a valid partition"),
                )
                .expect("the overridden capacities are above zero");
                groups.build(host)
            },
        ),
        (
            // **ADR-0046 clause 5's plan-wide authored aggregate**, and the case is built
            // from **two** sources rather than one on purpose: the record allows two that
            // fit individually to be refused together "unless the compiler proves them
            // mutually exclusive". Each declares three events against a share of five, so
            // neither exceeds alone and the sum does. A version that summed nothing — or
            // that took the maximum — would admit this plan, so the fixture fails if the
            // aggregate is ever weakened to a per-source check.
            ResourceField::AuthoredRuntimeEventShare,
            declaring(PlanDeclarations {
                note_producers: vec![NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(8),
                    simultaneous_holds: events(8),
                }],
                authored_sources: vec![
                    AuthoredSourceDeclaration {
                        producer: ProducerId::new(0),
                        destination_occupancy: events(3),
                        retained_future: EventCount::NONE,
                        simultaneous_holds: events(1),
                    },
                    AuthoredSourceDeclaration {
                        producer: ProducerId::new(0),
                        destination_occupancy: events(3),
                        retained_future: EventCount::NONE,
                        simultaneous_holds: events(1),
                    },
                ],
                ..PlanDeclarations::default()
            }),
            {
                let mut groups = Groups::of(host);
                let horizon = groups.events.forward_event_horizon();
                let one = events(1);
                groups.events = EventLimits::new(
                    events(64),
                    events(128),
                    events(4_096),
                    horizon,
                    QueueCapacities::new(one, events(16_384), events(256))
                        .expect("the overridden capacities are above zero"),
                    ProducerShares::new(
                        events(8),
                        events(5),
                        one,
                        one,
                        one,
                        events(40),
                        events(40),
                    )
                    .expect("a valid partition"),
                )
                .expect("the overridden capacities are above zero");
                groups.build(host)
            },
        ),
        (
            // **ADR-0046 clause 1's internal sum.** Two admitted producers again, for the
            // same reason: the share covers "the sum of every admitted internal producer's
            // declared per-quantum maximum", so a per-producer check would admit this.
            //
            // Clause 2 is what makes one number per producer a complete bound — an internal
            // emission takes effect in the quantum that generates it and may not target a
            // later one — which is why this row needs no destination search of its own.
            ResourceField::InternalEventShare,
            declaring(PlanDeclarations {
                internal_producers: vec![
                    InternalProducerDeclaration::periodic_delay_clear(
                        NodeId::new(100),
                        FrameCount::new(22),
                        FrameCount::new(0),
                    )
                    .unwrap(),
                    InternalProducerDeclaration::periodic_delay_clear(
                        NodeId::new(101),
                        FrameCount::new(22),
                        FrameCount::new(0),
                    )
                    .unwrap(),
                ],
                ..PlanDeclarations::default()
            }),
            {
                let mut groups = Groups::of(host);
                let horizon = groups.events.forward_event_horizon();
                let one = events(1);
                groups.events = EventLimits::new(
                    events(64),
                    events(128),
                    events(4_096),
                    horizon,
                    QueueCapacities::new(one, events(16_384), events(256))
                        .expect("the overridden capacities are above zero"),
                    ProducerShares::new(
                        events(8),
                        one,
                        one,
                        one,
                        events(5),
                        events(40),
                        events(40),
                    )
                    .expect("a valid partition"),
                )
                .expect("the overridden capacities are above zero");
                groups.build(host)
            },
        ),
        (
            // **ADR-0046 clause 1's session snapshot**, which is one number rather than a
            // search: a locate restores every prepared target at once, so the largest
            // catch-up batch over every legal position *is* the plan's prepared-target
            // count, **plus one** for ADR-0050 clause 5's boundary mass release, which the
            // same window charges to this share as a single operation.
            //
            // The share is **two**, not one, and that is what makes the `+1` load-bearing
            // here: a sine has two prepared targets, so a share of one refuses it whether or
            // not the boundary charge is counted, and the fixture would pass with the term
            // dropped. At two, only `2 + 1` exceeds. An independent review found the weaker
            // version.
            //
            // Until this slice the row reported the number and refused nothing, so such a
            // plan compiled and faulted at its **first locate** instead. A share overrun
            // ends the stream, which is a bad way to learn a plan was never admissible.
            ResourceField::SessionEventShare,
            sine.clone(),
            {
                let mut groups = Groups::of(host);
                let horizon = groups.events.forward_event_horizon();
                let one = events(1);
                groups.events = EventLimits::new(
                    events(64),
                    events(128),
                    events(4_096),
                    horizon,
                    QueueCapacities::new(one, events(16_384), events(256))
                        .expect("the overridden capacities are above zero"),
                    ProducerShares::new(events(8), events(8), one, events(2), one, events(40), one)
                        .expect("a valid partition"),
                )
                .expect("the overridden capacities are above zero");
                groups.build(host)
            },
        ),
        (
            ResourceField::MaxNoteExpansionPerTick,
            declares.clone(),
            event_limits(256, 1, 4_096),
        ),
        (
            ResourceField::MaxScheduledEventsInFlight,
            declares_five_in_flight,
            event_limits(256, 128, 4),
        ),
        // `LIMIT-0020`'s successor: V1 publishes meters through a 128-slot array whose
        // `publish()` is an `if let Some(slot)`, so a project with more metered channels
        // lost meters with no signal to anyone. Here it is a refusal.
        // `SOUND-INV-022`: a plan's taps are its nodes' declarations' — two monitors
        // declare two taps, and a profile allowing one refuses the plan by count.
        (ResourceField::MaxObservationTaps, two_monitors(), taps(1)),
        // `SOUND-INV-031`: a plan's mix channels are its `Channel` nodes, counted from the
        // IR — two channels into one sum, and a profile allowing one refuses the plan by
        // count.
        (
            ResourceField::MaxMixChannels,
            two_channels(),
            // A channel's output is stereo, so the profile that refuses it is a stereo
            // one; a mono stream would refuse the plan on its layout before its count.
            {
                let stereo = profile(256, ChannelLayout::Stereo);
                let mut groups = Groups::of(&stereo);
                groups.mixing = MixingLimits::new(
                    MixChannelCount::limit(1).expect("positive"),
                    BusCount::limit(64).expect("positive"),
                    SendCount::limit(16).expect("positive"),
                )
                .expect("the overridden capacities are above zero");
                groups.build(&stereo)
            },
        ),
        // `SOUND-INV-034`: a plan's buses are its bus strips and a channel's sends are the
        // send nodes of its scope, both counted from the IR — one channel with two sends
        // into two buses, and a profile allowing one bus, or one send, refuses the plan by
        // count.
        (
            ResourceField::MaxBuses,
            one_channel_two_sends_two_buses(),
            stereo_mixing(256, 1, 16),
        ),
        (
            ResourceField::MaxSendsPerChannel,
            one_channel_two_sends_two_buses(),
            stereo_mixing(256, 64, 1),
        ),
        (
            ResourceField::PreparedImmutableBytes,
            sine.clone(),
            memory(1, big, big),
        ),
        (
            ResourceField::MutableStateBytes,
            sine.clone(),
            memory(big, 1, big),
        ),
        (ResourceField::BufferScratchBytes, sine, memory(big, big, 1)),
        (
            ResourceField::ScriptHostSlotsPerVoice,
            script_hosts_over_limit(host),
            *host,
        ),
        (
            ResourceField::MaxInstructionsPerProgram,
            declares.clone(),
            script([1, 32, 16, 16, 64, 16, 256, 4]),
        ),
        (
            ResourceField::MaxSourcesPerProgram,
            declares.clone(),
            script([256, 1, 16, 16, 64, 16, 256, 4]),
        ),
        (
            ResourceField::MaxStateSlotsPerProgram,
            declares.clone(),
            script([256, 32, 1, 16, 64, 16, 256, 4]),
        ),
        (
            ResourceField::MaxLocalsPerProgram,
            declares.clone(),
            script([256, 32, 16, 1, 64, 16, 256, 4]),
        ),
        (
            ResourceField::MaxEvalStackDepth,
            declares.clone(),
            script([256, 32, 16, 16, 1, 16, 256, 4]),
        ),
        (
            ResourceField::MaxArraysPerProgram,
            declares.clone(),
            script([256, 32, 16, 16, 64, 1, 256, 4]),
        ),
        (
            ResourceField::MaxArrayElements,
            declares.clone(),
            script([256, 32, 16, 16, 64, 16, 1, 4]),
        ),
        (
            ResourceField::MaxEmitsPerProgram,
            declares.clone(),
            script([256, 32, 16, 16, 64, 16, 256, 1]),
        ),
        (
            ResourceField::ModMatrixSlotsPerVoice,
            modulated_voice,
            matrix_slots(1),
        ),
        (
            ResourceField::MaxHeldNotesPerTake,
            declares.clone(),
            recording(1, 4_096),
        ),
        (
            ResourceField::MaxRecordedEventsPerTake,
            declares,
            recording(32, 1),
        ),
    ]
    .into_iter()
    .chain(sampler_admission::cases(host))
    .collect()
}

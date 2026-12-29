//! Frozen parent compiler row formulas; caller/import names only.
use super::*;

pub(super) fn build_rows_original(
    ir: &GraphIr,
    profile: &HostProfile,
    arena_samples: u64,
    inserted_records: u64,
    tuning_bytes: u64,
    compensation_history: u64,
    paths: Option<&crate::latency::PathLatencies>,
) -> Vec<ResourceRow> {
    let capabilities = profile.capabilities();
    let limits = profile.limits();
    let declarations = ir.declarations();

    let (node_prepared_bytes, node_contributor) = ir.prepared_bytes(inserted_records);
    // `SOUND-INV-021`'s prepared tunings are immutable plan data like a node's prepared
    // record, so they are charged to the same row. The contributor stays the node that set
    // the record width unless the tables outweigh every node's records, in which case no
    // single authored object is responsible and the plan is — which is what `IrObject::Plan`
    // means in this report.
    let program_bytes = crate::producer_programs::declaration_bytes(declarations);
    let prepared_bytes = PreparedBytes::measured(
        node_prepared_bytes
            .get()
            .saturating_add(tuning_bytes)
            .saturating_add(program_bytes),
    );
    let prepared_contributor =
        if tuning_bytes.saturating_add(program_bytes) > node_prepared_bytes.get() {
            IrObject::Plan
        } else {
            node_contributor
        };
    let (mutable_bytes, mutable_contributor) =
        ir.mutable_bytes(inserted_records, capabilities.sample_rate());
    let mutable_bytes =
        PreparedBytes::measured(mutable_bytes.get().saturating_add(compensation_history));
    let (peak_fan_out, fan_out_contributor) = ir.peak_fan_out();
    // The same count the prepared and mutable rows are over: a node with a kernel, plus
    // whatever the compiler inserted. The renderer allocates one state — and one control
    // range — per one of these, so a second formula here could disagree with preparation.
    let declared_note_ranges: Vec<_> = declarations
        .note_producers
        .iter()
        .map(|producer| producer.simultaneous_notes)
        .collect();
    let scratch_bytes = scratch_bytes(
        profile,
        arena_samples,
        ir.state_records(inserted_records),
        declared_note_ranges.iter().copied(),
        ScratchWriteWidths::new(
            crate::render::release_group_writes(ir.max_writes_per_note())
                .fanned_out(ir.sample_positioned_fan_out())
                .widest(crate::quantities::WritesPerNote::at_least(
                    ir.steal_expansion().get().saturating_add(
                        if ir.declarations().stealing.steals() {
                            paths.map_or(0, crate::latency::PathLatencies::voice_groups)
                        } else {
                            0
                        },
                    ),
                )),
            ir.max_writes_per_note(),
        ),
        ir.modulated_sample_positioned_rows(),
        ir.voice_instances(),
    );

    let internal_bound = declarations
        .internal_producers
        .iter()
        .fold(0_u32, |count, producer| {
            count.saturating_add(producer.per_quantum().get())
        });
    let scratch_bytes = PreparedBytes::measured(scratch_bytes.get().saturating_add(
        crate::producer_programs::internal_scratch_bytes(EventCount::measured(internal_bound)),
    ));
    let scratch_bytes = PreparedBytes::measured(
        scratch_bytes.get().saturating_add(
            (declarations.runtime_parameters.len() as u64)
                .saturating_mul(size_of::<EventCount>() as u64),
        ),
    );
    let node_count = NodeCount::measured(u32::try_from(ir.nodes().len()).unwrap_or(u32::MAX));
    // A modulation edge is an edge of the plan (`SOUND-INV-027`): it is walked by the
    // schedule and read every quantum, so it is admitted against the same count.
    let edge_count = EdgeCount::measured(
        u32::try_from(ir.edges().len().saturating_add(ir.modulations().len())).unwrap_or(u32::MAX),
    );
    // `SOUND-INV-022`: the taps a plan carries are its nodes' declarations', and nothing
    // else's — the same walk the lowering makes, so the admitted count is the table's.
    // One row per instance of a voice-scope node (`P06-S001`): a monitor in the voice scope
    // is one signal point per voice, and each is admitted.
    let tap_count = TapCount::measured(
        u32::try_from(ir.nodes().iter().fold(0_usize, |total, node| {
            let per_instance =
                crate::node::declaration(node.kind()).map_or(0, |declared| declared.taps.len());
            let instances = if node.scope() == crate::ir::ExecutionScope::Voice {
                usize::try_from(ir.voice_instances().get()).unwrap_or(usize::MAX)
            } else {
                1
            };
            total.saturating_add(per_instance.saturating_mul(instances))
        }))
        .unwrap_or(u32::MAX),
    );

    let mut rows = Vec::with_capacity(ResourceField::COUNT);

    // Capability rows report what the stream was prepared against. A capability is
    // not a budget a plan spends, so requested and available are the same queried
    // value; the row exists because `HOST-INV-006` covers every field, and because a
    // reader of a refusal needs to see what the plan was measured against.
    rows.push(ResourceRow::new(
        ResourceField::SampleRate,
        ResourceAmount::Rate(capabilities.sample_rate()),
        ResourceAmount::Rate(capabilities.sample_rate()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaximumBlockSize,
        ResourceAmount::Frames(capabilities.maximum_block_size()),
        ResourceAmount::Frames(capabilities.maximum_block_size()),
        IrObject::Plan,
    ));
    // Phase 1's only output operation writes whatever layout the stream has, so this
    // row reports and cannot fail. A plan that declares a layout of its own — and
    // the mismatch that becomes possible with it — arrives with ADR-0002.
    rows.push(ResourceRow::new(
        ResourceField::ChannelLayout,
        ResourceAmount::Layout(capabilities.channel_layout()),
        ResourceAmount::Layout(capabilities.channel_layout()),
        output_object(ir),
    ));
    // The informative form of the rate limit: the prepared rate against the range.
    // Construction already refused a rate outside it, so this row can only report —
    // which is `HOST-INV-007`'s narrowing, made visible in the report.
    rows.push(ResourceRow::new(
        ResourceField::AcceptedSampleRates,
        ResourceAmount::Rate(capabilities.sample_rate()),
        ResourceAmount::RateRange(limits.stream().accepted_sample_rates()),
        IrObject::Plan,
    ));

    rows.push(ResourceRow::new(
        ResourceField::MaxNodes,
        ResourceAmount::Nodes(node_count),
        ResourceAmount::Nodes(limits.graph().max_nodes()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxEdges,
        ResourceAmount::Edges(edge_count),
        ResourceAmount::Edges(limits.graph().max_edges()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxFanOutPerPort,
        ResourceAmount::FanOut(peak_fan_out),
        ResourceAmount::FanOut(limits.graph().max_fan_out_per_port()),
        fan_out_contributor,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxModGraphNodes,
        ResourceAmount::Nodes(declarations.mod_graph_nodes),
        ResourceAmount::Nodes(limits.graph().max_mod_graph_nodes()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxNoteGraphNodes,
        ResourceAmount::Nodes(declarations.note_graph_nodes),
        ResourceAmount::Nodes(limits.graph().max_note_graph_nodes()),
        IrObject::Plan,
    ));

    rows.push(ResourceRow::new(
        ResourceField::VoicesPerInstrument,
        ResourceAmount::Voices(declarations.voices_per_instrument),
        ResourceAmount::VoiceRange(
            limits.voices().minimum_voices_per_instrument(),
            limits.voices().maximum_voices_per_instrument(),
        ),
        IrObject::Plan,
    ));
    // `P06-S001`: the voices a plan renders are derived from its producers' identity ranges
    // — one instance per index — and admitted here as that count, not as a declaration that
    // could disagree with what the renderer instantiates. A plan with no voice-scope node
    // instantiates nothing per voice and requests none.
    let voices = if ir.has_voice_scope() {
        ir.voice_instances()
    } else {
        crate::quantities::VoiceCount::NONE
    };
    rows.push(ResourceRow::new(
        ResourceField::MaxActiveVoices,
        ResourceAmount::Voices(voices),
        ResourceAmount::Voices(limits.voices().max_active_voices()),
        IrObject::Plan,
    ));
    // ADR-0047 clause 3's identity partition covers a **superset** of the hold partition —
    // every note-on needs an occurrence while only some need a hold — so it sums every
    // producer, compiled included. The plan's own `held_notes` is the larger of the two
    // claims it can make about itself, and a producer set that outran it would be a plan
    // disagreeing with itself before any profile was consulted.
    let declared_notes = declarations
        .note_producers
        .iter()
        .fold(0_u64, |total, producer| {
            total.saturating_add(u64::from(producer.simultaneous_notes.get()))
        });
    let held = HeldNoteCount::measured(
        u32::try_from(declared_notes.max(u64::from(declarations.held_notes.get())))
            .unwrap_or(u32::MAX),
    );
    rows.push(ResourceRow::new(
        ResourceField::MaxHeldNotes,
        ResourceAmount::HeldNotes(held),
        ResourceAmount::HeldNotes(limits.voices().max_held_notes()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::RetirementCrossfade,
        ResourceAmount::Frames(limits.voices().retirement_crossfade()),
        ResourceAmount::Frames(limits.voices().retirement_crossfade()),
        IrObject::Plan,
    ));
    // A plan swap retires whatever is sounding, so the request is the plan's own
    // voice count. The budget is derived from `max_active_voices` precisely so this
    // row cannot exceed: a voice cannot be refused retirement.
    rows.push(ResourceRow::new(
        ResourceField::MaxConcurrentRetiringVoices,
        ResourceAmount::Voices(voices),
        ResourceAmount::Voices(limits.voices().max_concurrent_retiring_voices()),
        IrObject::Plan,
    ));

    // The cap itself is now reported rather than requested: no plan asks for it directly,
    // and it cannot be exceeded without a share being exceeded first, since the shares sum
    // to at most the cap.
    rows.push(ResourceRow::new(
        ResourceField::MaxEventsPerQuantum,
        ResourceAmount::Events(limits.events().max_events_per_quantum()),
        ResourceAmount::Events(limits.events().max_events_per_quantum()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxNoteExpansionPerTick,
        ResourceAmount::Events(declarations.note_expansion_per_tick),
        ResourceAmount::Events(limits.events().max_note_expansion_per_tick()),
        IrObject::Plan,
    ));
    // ADR-0046 clause 1's third authored relation: "the plan-wide aggregate maximum of
    // simultaneously retained authored future events fits the headroom above that floor",
    // the floor being `compiled_event_share * max_quanta_per_callback`. The row asks for the
    // **larger** of the plan's own in-flight claim and that floor plus the authored
    // retention, which is the shape [`ResourceField::MaxHeldNotes`] above already uses: two
    // claims a plan makes about one store, and the store must satisfy both. Composing them
    // by addition instead would double-count a plan that already folded its authored sources
    // into its own figure, and refuse a plan that is in fact admissible.
    //
    // The floor is recomputed here rather than read back, because profile construction
    // checks it as a relation and keeps no field for it. A capability that cannot name its
    // own callback extent has already failed construction, so the fallback below is
    // unreachable through a constructed profile; it is a saturating floor rather than an
    // `expect`, because a value this row cannot compute must not panic the compiler.
    let compiled_floor = capabilities
        .max_quanta_per_callback()
        .ok()
        .and_then(|quanta| {
            limits
                .events()
                .shares()
                .compiled_event_share()
                .checked_over(quanta)
        })
        .map_or(0_u64, |floor| u64::from(floor.get()));
    let retained = declarations
        .authored_sources
        .iter()
        .fold(compiled_floor, |total, source| {
            total.saturating_add(u64::from(source.retained_future.get()))
        });
    let in_flight = retained.max(u64::from(declarations.scheduled_events_in_flight.get()));
    rows.push(ResourceRow::new(
        ResourceField::MaxScheduledEventsInFlight,
        events_requested(in_flight),
        ResourceAmount::Events(limits.events().max_scheduled_events_in_flight()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::ForwardEventHorizon,
        ResourceAmount::Frames(limits.events().forward_event_horizon()),
        ResourceAmount::Frames(limits.events().forward_event_horizon()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::CommandQueueCapacity,
        ResourceAmount::Events(limits.events().queues().command_queue_capacity()),
        ResourceAmount::Events(limits.events().queues().command_queue_capacity()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::EventEgressCapacity,
        ResourceAmount::Events(limits.events().queues().event_egress_capacity()),
        ResourceAmount::Events(limits.events().queues().event_egress_capacity()),
        IrObject::Plan,
    ));

    rows.push(ResourceRow::new(
        ResourceField::MaxObservationTaps,
        ResourceAmount::Taps(tap_count),
        ResourceAmount::Taps(limits.observation().max_observation_taps()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::TelemetryRingFrames,
        ResourceAmount::Frames(limits.observation().telemetry_ring_frames()),
        ResourceAmount::Frames(limits.observation().telemetry_ring_frames()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::AnalyzerFftSize,
        ResourceAmount::Frames(limits.observation().analyzer_fft_size()),
        ResourceAmount::Frames(limits.observation().analyzer_fft_size()),
        IrObject::Plan,
    ));

    // `SOUND-INV-031`: the channels a plan renders are its `Channel` nodes, counted from the
    // IR rather than taken from a declaration that could disagree with what is compiled.
    rows.push(ResourceRow::new(
        ResourceField::MaxMixChannels,
        ResourceAmount::MixChannels(compiled_channels(ir)),
        ResourceAmount::MixChannels(limits.mixing().max_mix_channels()),
        IrObject::Plan,
    ));
    // `SOUND-INV-034`: the buses are the plan's bus strips and a channel's sends are the
    // send nodes of its tagged scope, both counted from the IR as the channels are.
    rows.push(ResourceRow::new(
        ResourceField::MaxBuses,
        ResourceAmount::Buses(compiled_buses(ir)),
        ResourceAmount::Buses(limits.mixing().max_buses()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxSendsPerChannel,
        ResourceAmount::Sends(sends_on_the_busiest_channel(ir)),
        ResourceAmount::Sends(limits.mixing().max_sends_per_channel()),
        ir.busiest_send(),
    ));

    rows.extend(sampler_selection::rows(ir, profile));
    rows.push(ResourceRow::new(
        ResourceField::PreparedImmutableBytes,
        ResourceAmount::Bytes(prepared_bytes),
        ResourceAmount::Bytes(limits.memory().prepared_immutable_bytes()),
        prepared_contributor,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MutableStateBytes,
        ResourceAmount::Bytes(mutable_bytes),
        ResourceAmount::Bytes(limits.memory().mutable_state_bytes()),
        mutable_contributor,
    ));
    rows.push(ResourceRow::new(
        ResourceField::BufferScratchBytes,
        ResourceAmount::Bytes(scratch_bytes),
        ResourceAmount::Bytes(limits.memory().buffer_scratch_bytes()),
        IrObject::Plan,
    ));

    push_script_rows_original(&mut rows, ir, profile);

    rows.push(ResourceRow::new(
        ResourceField::MaxHeldNotesPerTake,
        ResourceAmount::HeldNotes(declarations.held_notes_per_take),
        ResourceAmount::HeldNotes(limits.recording().max_held_notes_per_take()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxRecordedEventsPerTake,
        ResourceAmount::Events(declarations.recorded_events_per_take),
        ResourceAmount::Events(limits.recording().max_recorded_events_per_take()),
        IrObject::Plan,
    ));

    let predicted = ir
        .predicted_quantum_cost_ratio(capabilities.sample_rate())
        .unwrap_or(limits.cost().predicted_quantum_cost_ratio());
    rows.push(ResourceRow::new(
        ResourceField::PredictedQuantumCostRatio,
        ResourceAmount::Ratio(predicted),
        ResourceAmount::Ratio(limits.cost().predicted_quantum_cost_ratio()),
        IrObject::Plan,
    ));

    // The declaration is **compiled** work — `PlanDeclarations::events_per_quantum` is
    // statically knowable events, and data-dependent expansion is admitted separately — so
    // it is checked against the compiled producer's share rather than against the cap the
    // six shares partition. Checking it against the cap would admit a plan that exceeds its
    // entitlement and then faults at publication, which ADR-0046 clause 3 forbids: a
    // compiled runtime miss is a producer defect, so an admitted plan must not reach one.
    rows.push(ResourceRow::new(
        ResourceField::CompiledEventShare,
        ResourceAmount::Events(declarations.events_per_quantum),
        ResourceAmount::Events(limits.events().shares().compiled_event_share()),
        IrObject::Plan,
    ));

    // ADR-0046's producer partition. Each row reports the profile's own value on both
    // sides, as the other construction-checked capacities do: a plan does not request a
    // share, so there is no requested amount that could differ. What the rows carry is
    // the partition itself, so a report shows which class a later admission refusal was
    // charged against rather than only the cap it summed to.
    // ADR-0046 clause 5's plan-wide authored aggregate, **summed**. The record allows two
    // sources that fit individually to be rejected together "unless the compiler proves them
    // mutually exclusive"; no such proof exists and none is built here, so every declared
    // source counts. Summing is the conservative direction: it can refuse a plan whose
    // sources never actually coincide, never admit one whose sources do.
    let parameter_authored = declarations
        .runtime_parameters
        .iter()
        .fold(0_u64, |sum, program| {
            sum.saturating_add(u64::from(program.destination_occupancy().get()))
        });
    let authored = declarations
        .authored_sources
        .iter()
        .fold(parameter_authored, |total, source| {
            total.saturating_add(u64::from(source.destination_occupancy.get()))
        });
    rows.push(ResourceRow::new(
        ResourceField::AuthoredRuntimeEventShare,
        events_requested(authored),
        ResourceAmount::Events(limits.events().shares().authored_runtime_event_share()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::LiveEventShare,
        ResourceAmount::Events(limits.events().shares().live_event_share()),
        ResourceAmount::Events(limits.events().shares().live_event_share()),
        IrObject::Plan,
    ));

    // ADR-0051 clause 1's catch-up batch, which `HOST-INV-022` makes the session share's
    // bounded contributor. A locate restores **every** prepared target at once, so the
    // batch's size *is* the plan's addressable-parameter count at every legal locate position
    // — one row per control per node, which is exactly how `parameter_addresses` is lowered
    // below; the per-instance rows behind one address are the renderer's fan-out
    // (`P06-S001`), not rows of the batch. That is why the row has one number to report
    // rather than a worst case to search
    // for, which is what the plan-dependent admission of this share compares. See the note
    // on that row below for the boundary release it is charged alongside.
    // Over the controls that **admit a write**: `SOUND-INV-023`'s not-modulatable control
    // compiles to no target, so the batch has no row for it and the charge must not either.
    let catch_up = ir.nodes().iter().fold(0_u64, |total, node| {
        total.saturating_add(ir.descriptor(node.kind()).map_or(0, |descriptor| {
            descriptor
                .controls
                .iter()
                .filter(|control| control.law.admits_writes())
                .count()
        }) as u64)
    });
    // Plus **one** for ADR-0050 clause 5's boundary mass release, which ADR-0046 clause 6
    // charges to the same share as a single bounded operation rather than as one event per
    // voice. It is published into the same quantum as the batch, so a plan whose catch-up
    // exactly filled the share would overrun at the first seek — and a share overrun is a
    // contract violation that ends the stream, not a load condition it recovers from.
    //
    // Like the compiled row above, this one reports a plan-derived request rather than the
    // profile's value on both sides, **and it is refused**. ADR-0046 clause 1 requires plan
    // admission to check "the maximum destination contribution of one complete eligible
    // session/transport snapshot, including the largest catch-up batch over every legal
    // locate position in that plan", and the paragraph above is why that maximum is one
    // number rather than a search: a locate restores every addressable parameter at once, so
    // the batch's size *is* the address count at every legal position.
    //
    // It did not refuse until this slice. `SessionEventShare` was excluded from
    // `ResourceField::is_admission_checked`, so a plan whose catch-up exceeded the share
    // compiled and faulted at its **first locate** — a share overrun is a contract violation
    // that ends the stream, which is a bad way to learn that a plan was never admissible.
    let session = catch_up.saturating_add(1);
    rows.push(ResourceRow::new(
        ResourceField::SessionEventShare,
        events_requested(session),
        ResourceAmount::Events(limits.events().shares().session_event_share()),
        IrObject::Plan,
    ));

    // ADR-0046 clause 1: "the internal share covers the sum of every **admitted** internal
    // producer's declared per-quantum maximum, which is a complete bound only because clause
    // 2 confines an internal emission to the quantum that generates it". The confinement is
    // why one number per producer suffices; without it a per-quantum rate would say nothing
    // about occupancy at a destination admitted earlier.
    let internal = declarations
        .internal_producers
        .iter()
        .fold(0_u64, |total, producer| {
            total.saturating_add(u64::from(producer.per_quantum().get()))
        });
    rows.push(ResourceRow::new(
        ResourceField::InternalEventShare,
        events_requested(internal),
        ResourceAmount::Events(limits.events().shares().internal_event_share()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::ReleaseEventShare,
        ResourceAmount::Events(limits.events().shares().release_event_share()),
        ResourceAmount::Events(limits.events().shares().release_event_share()),
        IrObject::Plan,
    ));

    // ADR-0046 clause 6's hold partition, summed across the plan's **non-compiled** note-on
    // producers, and emitted here because `ResourceField::ALL` puts it after the release
    // share. Checking one source at a time is not admission: two that each fit can together
    // exceed the capacity, which is the rule the record states for authored envelopes and
    // which holds here for the same reason. A compiled producer contributes nothing — its
    // releases use plan entitlements — and one that declared a hold was already refused.
    let declared_holds = declarations
        .note_producers
        .iter()
        .filter(|producer| !producer.compiled)
        .fold(0_u64, |total, producer| {
            total.saturating_add(u64::from(producer.simultaneous_holds.get()))
        });
    rows.push(ResourceRow::new(
        ResourceField::ReleaseHoldCapacity,
        ResourceAmount::Events(EventCount::measured(
            u32::try_from(declared_holds).unwrap_or(u32::MAX),
        )),
        ResourceAmount::Events(limits.events().shares().release_hold_capacity()),
        IrObject::Plan,
    ));
    rows.push(ResourceRow::new(
        ResourceField::PerformanceIngressCapacity,
        ResourceAmount::Events(limits.events().queues().performance_ingress_capacity()),
        ResourceAmount::Events(limits.events().queues().performance_ingress_capacity()),
        IrObject::Plan,
    ));

    // Configuration only: the graph does not reserve capture storage.
    let capture = limits.recording().capture();
    for (field, amount) in [
        (
            ResourceField::MaxTrackedInputNotes,
            capture
                .map(|value| ResourceAmount::TrackedInputNotes(value.max_tracked_input_notes()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxCaptureSources,
            capture
                .map(|value| ResourceAmount::CaptureSources(value.max_capture_sources()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxCapturePasses,
            capture
                .map(|value| ResourceAmount::CapturePasses(value.max_capture_passes()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxPendingCaptureResults,
            capture
                .map(|value| ResourceAmount::CaptureResults(value.max_pending_capture_results()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxCaptureBytes,
            capture
                .map(|value| ResourceAmount::Bytes(value.max_capture_bytes()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxAudioCaptureFrames,
            capture
                .map(|value| ResourceAmount::Frames(value.max_audio_capture_frames()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxProjectionTicks,
            capture
                .map(|value| ResourceAmount::ProjectionTicks(value.max_projection_ticks()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::CaptureLatenessAllowance,
            capture
                .map(|value| ResourceAmount::Frames(value.capture_lateness_allowance()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
    ] {
        rows.push(ResourceRow::new(field, amount, amount, IrObject::Plan));
    }

    rows
}

/// The per-program script rows, each attributed to the program that peaks.
fn push_script_rows_original(rows: &mut Vec<ResourceRow>, ir: &GraphIr, profile: &HostProfile) {
    let script = profile.limits().script();
    let programs = &ir.declarations().programs;

    /// The peak of one per-program quantity, and the program that reaches it.
    fn peak<T: Copy + Ord>(
        programs: &[crate::ir::IrProgram],
        of: fn(&crate::ir::IrProgram) -> T,
        none: T,
    ) -> (T, IrObject) {
        programs
            .iter()
            .fold((none, IrObject::Plan), |best, program| {
                let value = of(program);
                if value > best.0 {
                    (value, IrObject::Program(program.id()))
                } else {
                    best
                }
            })
    }

    let (instructions, instructions_at) = peak(
        programs,
        crate::ir::IrProgram::instructions,
        InstructionCount::NONE,
    );
    let (sources, sources_at) = peak(programs, crate::ir::IrProgram::sources, SlotCount::NONE);
    let (state, state_at) = peak(programs, crate::ir::IrProgram::state_slots, SlotCount::NONE);
    let (locals, locals_at) = peak(programs, crate::ir::IrProgram::locals, SlotCount::NONE);
    let (stack, stack_at) = peak(
        programs,
        crate::ir::IrProgram::eval_stack_depth,
        SlotCount::NONE,
    );
    let (arrays, arrays_at) = peak(programs, crate::ir::IrProgram::arrays, SlotCount::NONE);
    let (elements, elements_at) = peak(
        programs,
        crate::ir::IrProgram::array_elements,
        SlotCount::NONE,
    );
    let (emits, emits_at) = peak(programs, crate::ir::IrProgram::emits, SlotCount::NONE);

    rows.push(ResourceRow::new(
        ResourceField::MaxInstructionsPerProgram,
        ResourceAmount::Instructions(instructions),
        ResourceAmount::Instructions(script.max_instructions_per_program()),
        instructions_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxSourcesPerProgram,
        ResourceAmount::Slots(sources),
        ResourceAmount::Slots(script.max_sources_per_program()),
        sources_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxStateSlotsPerProgram,
        ResourceAmount::Slots(state),
        ResourceAmount::Slots(script.max_state_slots_per_program()),
        state_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxLocalsPerProgram,
        ResourceAmount::Slots(locals),
        ResourceAmount::Slots(script.max_locals_per_program()),
        locals_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxEvalStackDepth,
        ResourceAmount::Slots(stack),
        ResourceAmount::Slots(script.max_eval_stack_depth()),
        stack_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxArraysPerProgram,
        ResourceAmount::Slots(arrays),
        ResourceAmount::Slots(script.max_arrays_per_program()),
        arrays_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxArrayElements,
        ResourceAmount::Slots(elements),
        ResourceAmount::Slots(script.max_array_elements()),
        elements_at,
    ));
    rows.push(ResourceRow::new(
        ResourceField::MaxEmitsPerProgram,
        ResourceAmount::Slots(emits),
        ResourceAmount::Slots(script.max_emits_per_program()),
        emits_at,
    ));
    // `SOUND-INV-027`: a modulation edge into a voice-scope parameter is one Mod Matrix
    // slot per voice. Installed voice-scope programs consume actual script host slots.
    // Both counts are admitted; the floor between their capacities is validated at
    // profile construction rather than here, as
    // `HOST-INV-017` wants the relation declared once.
    let (voice_slots, voice_slots_at) = ir.voice_modulation_slots();
    rows.push(ResourceRow::new(
        ResourceField::ModMatrixSlotsPerVoice,
        ResourceAmount::Slots(voice_slots),
        ResourceAmount::Slots(script.mod_matrix_slots_per_voice()),
        voice_slots_at,
    ));
    let (script_slots, script_slots_at) = ir.voice_script_slots();
    rows.push(ResourceRow::new(
        ResourceField::ScriptHostSlotsPerVoice,
        ResourceAmount::Slots(script_slots),
        ResourceAmount::Slots(script.script_host_slots_per_voice()),
        script_slots_at,
    ));
}

//! Complete d967b4da constructor; only its associated function name/visibility changes.
use super::*;
impl PreparedRenderer {
    pub(super) fn prepare_mixed_original(
        plan: std::sync::Arc<CompiledPlan>,
        anchor: StreamAnchor,
        epoch: StreamEpoch,
        minter: crate::identity::TableId,
    ) -> Result<Self, CompileError> {
        let quantum = QUANTUM_FRAMES as usize;
        let channels = plan.channel_layout().channels();

        let max_block =
            plan.maximum_block_size()
                .as_usize()
                .ok_or(CompileError::ReportUnitMismatch {
                    field: crate::report::ResourceField::MaximumBlockSize,
                })?;
        let carry_frames_capacity = max_block.saturating_add(quantum);

        // One state per prepared node, built from the prepared record so the two tables
        // are parallel by construction rather than by two counters agreeing.
        // One state per **scheduled step**, from the prepared record the step names: since
        // `P06-S001` a voice-scope node has one prepared record and one state per instance,
        // so the two tables are no longer parallel — the step is what pairs them.
        let steps = plan
            .ops()
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count();
        let mut node_states: Vec<NodeState> = vec![NodeState::Stateless; steps];
        for op in plan.ops() {
            if let PlanOp::Node(step) = op
                && let (Some(prepared), Some(state)) = (
                    plan.prepared_nodes().get(step.prepared().index()),
                    node_states.get_mut(step.node().index()),
                )
            {
                *state = NodeState::initial(prepared);
                if let crate::plan::NodeRole::Local(instance) = step.role() {
                    state.initialize_noise_instance(prepared, instance);
                }
                if let (
                    crate::node::kernels::PreparedNode::Script {
                        program,
                        seed: initial,
                        ..
                    },
                    NodeState::Script {
                        registers,
                        seed,
                        voice,
                        ..
                    },
                ) = (prepared, state)
                {
                    let ordinal = plan
                        .instance_groups()
                        .iter()
                        .filter_map(|first| step.node().index().checked_sub(first.index()))
                        .filter(|offset| *offset < plan.voice_instances().get() as usize)
                        .min()
                        .unwrap_or(0);
                    *voice = crate::script::ScriptVoiceId::new(
                        u32::try_from(ordinal).unwrap_or(u32::MAX),
                    );
                    *seed = initial.for_voice(*voice);
                    if let Some(script) = plan.prepared_scripts().get(program.index()) {
                        registers.reset_for(&script.code, 0, seed.as_u64());
                    } else {
                        registers.reset(0, seed.as_u64());
                    }
                }
            }
        }
        // One slot per target row, from the row itself, for the same reason.
        let parameter_slots: Vec<slot::SlotState> = plan
            .parameter_targets()
            .iter()
            .map(|target| {
                slot::SlotState::prepared(target.law, target.unit, target.smoothing, target.base)
            })
            .collect();
        // One quantum of values per quantum-rate slot, laid out **node by node**, each
        // node's buffers in the order its rows appear in the target table — which is its
        // declaration's control order, since the compiler pushes a node's controls in that
        // order — so a node's ramps are one slice a kernel indexes by control.
        //
        // Grouped by node rather than taken in table order: since `P06-S001` a voice-scope
        // node's rows are pushed control by control across its instances, so in table order
        // the second instance's first control follows the first instance's, and a layout
        // that assumed a node's rows contiguous handed an instance with two quantum-rate
        // controls another instance's buffer. `P07-S001`'s LFO — two such controls, two
        // voices — is what found it: one instance read the other's depth as its rate.
        let records = node_states.len();
        let mut per_node = vec![0_usize; records];
        for target in plan.parameter_targets() {
            if matches!(target.rate, crate::plan::ControlRate::Quantum)
                && let Some(count) = per_node.get_mut(target.node.index())
            {
                *count = count.saturating_add(1);
            }
        }
        let mut ramp_starts = vec![0_usize; records.saturating_add(1)];
        let mut running = 0_usize;
        for (node, count) in per_node.iter().enumerate() {
            running = running.saturating_add(count.saturating_mul(quantum));
            if let Some(next) = ramp_starts.get_mut(node.saturating_add(1)) {
                *next = running;
            }
        }
        let mut placed = vec![0_usize; records];
        let mut ramp_offsets = Vec::with_capacity(parameter_slots.len());
        for target in plan.parameter_targets() {
            match target.rate {
                crate::plan::ControlRate::Quantum => {
                    let node = target.node.index();
                    let start = ramp_starts.get(node).copied().unwrap_or(0);
                    let already = placed.get(node).copied().unwrap_or(0);
                    ramp_offsets.push(start.saturating_add(already.saturating_mul(quantum)));
                    if let Some(count) = placed.get_mut(node) {
                        *count = count.saturating_add(1);
                    }
                }
                crate::plan::ControlRate::Sample => ramp_offsets.push(usize::MAX),
            }
        }
        let ramp_buffers = vec![0.0_f32; running];
        // One owner per scheduled step, including empty buffers for stateless
        // nodes. Unlike an offset table, an owner table needs no terminator.
        let mut history = vec![Box::<[f32]>::default(); records];
        for op in plan.ops() {
            if let PlanOp::Node(step) = op
                && let Some(prepared) = plan.prepared_nodes().get(step.prepared().index())
                && let Some(buffer) = history.get_mut(step.node().index())
            {
                let frames = crate::node::kernels::history_frames(prepared);
                let samples = frames.saturating_mul(step.out_layout().channels());
                *buffer = vec![0.0_f32; samples].into_boxed_slice();
                if !crate::node::initialize_history(prepared, buffer) {
                    return Err(CompileError::InvalidHistoryStorage {
                        record: step.prepared(),
                    });
                }
            }
        }
        // `SOUND-INV-027`: which rows the pre-pass composes, from the steps the lowering
        // built, so the two advance sites cannot both advance one row.
        let mut modulated = vec![false; parameter_slots.len()];
        for op in plan.ops() {
            if let PlanOp::Modulate(step) = op
                && let Some(mark) = modulated.get_mut(step.row())
            {
                *mark = true;
            }
        }
        let voices = plan.voice_instances().get() as usize;
        let prepass_resets = vec![TimedControl::FILL; voices];
        let prepass_marks = vec![PrepassMarks::default(); voices];
        let voice_articulations = vec![VoiceArticulationLane::default(); voices];
        let voice_pitch_buffers =
            vec![crate::articulation::VoicePitchSample::IDENTITY; voices.saturating_mul(quantum)];
        let mut record_instance = vec![u16::MAX; node_states.len()];
        for first in plan.instance_groups() {
            for instance in 0..voices {
                if let Some(entry) = record_instance.get_mut(first.index().saturating_add(instance))
                {
                    *entry = u16::try_from(instance).unwrap_or(u16::MAX);
                }
            }
        }

        // A call renders at most one quantum more than its frame count spans, so this
        // bounds both the per-quantum tally and the event scratch.
        let quanta_per_call = max_block.div_ceil(quantum).saturating_add(1);
        let events_per_quantum = plan.max_events_per_quantum().as_usize().unwrap_or(0);
        // What the widest of this plan's events writes: a note-on's expansion, gate included,
        // or a sample-positioned parameter write fanned out over the instances of the widest
        // group such a write can address (`P06-S001`).
        let writes_per_note =
            usize::try_from(widest_event_writes(&plan).get()).unwrap_or(usize::MAX);
        // A mass release writes the gate and trigger destinations of each ended note.
        // It does not expand a release group, fan a parameter across voices or steal.
        let boundary_writes_per_note = plan.max_writes_per_note().get() as usize;
        // One index entry per scheduled record, from the table the renderer already keeps
        // one state per — so the two cannot be counted differently.

        // The identity partition, which bounds how many notes one activation can end and so
        // how many gate-downs a boundary can owe. Summed from the same declaration both
        // identity halves are sized by.
        let identity_indices: usize = plan
            .note_producer_ranges()
            .iter()
            .map(|range| range.get() as usize)
            .sum();

        let mut output_carry = vec![0.0; carry_frames_capacity.saturating_mul(channels)];
        output_carry.fill(0.0);

        // ADR-0047 clause 3's identity partition, from what admission copied in. A plan with
        // no note-on producers gets an empty partition, which is right: nothing can start a
        // note, so nothing can name an occurrence. The minting half is the control's; this
        // is the registry that answers to it.
        let live_notes =
            crate::identity::LiveNotes::for_ranges(minter, plan.note_producer_ranges())?;

        let has_output = plan
            .ops()
            .iter()
            .any(|op| matches!(op, PlanOp::Output { .. }));
        let has_modulated_sample_rows =
            modulated
                .iter()
                .zip(plan.parameter_targets())
                .any(|(&is_mod, target)| {
                    is_mod && matches!(target.rate, crate::plan::ControlRate::Sample)
                });

        Ok(Self {
            producer_runtime: crate::producer_programs::ProducerRuntime::prepare(
                &plan.producer_programs,
            )?,
            // ADR-0041 clause 13: the arena is one allocation of variable-width regions,
            // sized by the extent the assignment reached rather than by a count of
            // uniform slots.
            buffers: vec![0.0; plan.arena_samples()],
            mixed_partition: None,
            output_carry,
            // Primed: `Q` frames of silence are already available to serve.
            carry_frames: quantum,
            live_notes,
            input_frames: 0,
            input_offset: 0,
            input_carry: vec![0.0; carry_frames_capacity.saturating_mul(channels)],
            node_states,
            script_values: parameter_slots
                .iter()
                .take(if plan.needs_parameter_layers() {
                    parameter_slots.len()
                } else {
                    0
                })
                .map(|slot| crate::script::ParameterLayers {
                    base: slot.base(),
                    automated: slot.automated(),
                    previous: slot.resolved(),
                })
                .collect(),
            parameter_slots,
            ramp_buffers,
            ramp_offsets,
            history,
            ramp_starts,
            modulated,
            delayed_modulations: vec![0.0; plan.delayed_modulation_voices().len()],
            prepass_resets,
            prepass_marks,
            voice_articulations,
            voice_pitch_buffers,
            voice_art_events: vec![TimedArticulation::EMPTY; events_per_quantum],
            voice_art_event_len: 0,
            any_voice_articulation_active: false,
            record_instance,
            has_output,
            has_modulated_sample_rows,
            event_scratch: vec![DueEvent::FILL; events_per_quantum.saturating_mul(quanta_per_call)],
            scratch_len: 0,
            quantum_counts: vec![0; quanta_per_call],
            // ADR-0001 clause 14's storage. One quantum at a time, because an edge is
            // applied inside the quantum it falls in and nothing outlives that. Sized on
            // what a note-on **expands** to since `SOUND-INV-021`, from the plan's own
            // figure, so preparation takes exactly what admission charged.
            timed_controls: vec![
                TimedControl::FILL;
                events_per_quantum
                    .saturating_mul(writes_per_note)
                    .saturating_add(identity_indices.saturating_mul(boundary_writes_per_note))
                    .saturating_add(plan.producer_programs.internal_bound.get() as usize)
                    .saturating_add(plan.modulated_sample_positioned_rows() as usize)
                    .saturating_add(records)
            ],
            // One gate-down per ended note plus, since ADR-0026, one per trigger
            // destination of its scope: bounded by a note's width, which the charge uses.
            adoption_gates: vec![
                TimedControl::FILL;
                identity_indices
                    .saturating_mul(boundary_writes_per_note)
                    .saturating_add(records)
            ],
            adoption_gate_slots: vec![
                0;
                identity_indices
                    .saturating_mul(boundary_writes_per_note)
                    .saturating_add(records)
            ],
            adoption_gate_len: 0,
            control_starts: vec![0; records.saturating_add(1)],
            control_fill: vec![0; records],
            plan,
            epoch,
            anchor,
            clock: SampleTime::ZERO,
            channels,
            diagnostics: DiagnosticsReport::default(),
            #[cfg(feature = "mixed-transfer-rehearsal")]
            rehearsal_usage: rehearsal::RehearsalCounters::default(),
        })
    }
}

thread_local! {
    static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub(super) fn enabled() -> bool {
    ENABLED.with(std::cell::Cell::get)
}
pub(super) fn with_parent<T>(body: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ENABLED.with(|flag| flag.set(false));
        }
    }
    ENABLED.with(|flag| assert!(!flag.replace(true)));
    let _reset = Reset;
    body()
}

//! Frozen 2dbf3658 transfer and tail: names, test visibility and enclosing wrappers adapted.
use super::*;
impl Lowered {
    pub(super) fn into_plan_original(
        self,
        profile: &HostProfile,
        declarations: &PlanDeclarations,
        paths: crate::latency::PathLatencies,
    ) -> CompiledPlan {
        let capabilities = profile.capabilities();
        // A producer's position in the declaration **is** its `ProducerId`, so the ranges are
        // carried in declaration order and nothing else has to agree on a numbering.
        let note_producer_ranges: Vec<_> = declarations
            .note_producers
            .iter()
            .map(|producer| producer.simultaneous_notes)
            .collect();
        // The same order, and the same reason: an entitlement is looked up by `ProducerId`.
        let note_producer_holds: Vec<_> = declarations
            .note_producers
            .iter()
            .map(|producer| producer.simultaneous_holds)
            .collect();
        let authored_sources = declarations.authored_sources.clone();
        // Validation has already refused a second one, so the first is the only one.
        let compiled_note_producer = declarations
            .note_producers
            .iter()
            .position(|producer| producer.compiled)
            .and_then(|index| u16::try_from(index).ok())
            .map(crate::identity::ProducerId::new);
        CompiledPlan::new(
            self.id,
            self.ops,
            self.regions,
            self.prepared_nodes,
            self.node_timings,
            self.non_voice_state_nodes,
            self.authored_state_nodes,
            self.parameter_targets,
            self.parameter_addresses,
            self.taps,
            self.tap_addresses,
            self.channels,
            self.buses,
            self.sends,
            self.note_targets,
            self.note_addresses,
            self.note_magnitudes,
            self.prepared_tunings,
            self.prepared_samples,
            declarations.delay_clock.clone(),
            self.prepared_sampler_maps,
            capabilities.channel_layout(),
            capabilities.sample_rate(),
            capabilities.maximum_block_size(),
            profile.limits().events().max_events_per_quantum(),
            profile.limits().events().shares().compiled_event_share(),
            note_producer_ranges,
            note_producer_holds,
            Vec::new(),
            false,
            authored_sources,
            compiled_note_producer,
            profile.limits().events().forward_event_horizon(),
            paths,
            declarations.stealing,
            self.instance_groups,
            self.instance_group_owners,
            self.sum_groups,
            self.sum_group_owners,
            self.voice_identity_map,
            self.prepass,
            self.delayed_modulation_voices,
        )
    }
}

/// Full parent None arm with only calls redirected to parent bodies.
pub(super) fn prepare_original(
    lowered: Lowered,
    ir: &GraphIr,
    profile: &HostProfile,
    paths: crate::latency::PathLatencies,
    warnings: &mut Vec<CompileWarning>,
) -> Result<CompiledPlan, CompileError> {
    let mut plan = lowered.into_plan_original(profile, ir.declarations(), paths);
    match ir
        .scripts()
        .iter()
        .map(|program| program.prepare_original(ir, &plan))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(scripts) => {
            plan.install_scripts_original(scripts);
            match crate::producer_programs::ProducerPrograms::prepare_original(
                ir.declarations(),
                &plan,
            ) {
                Ok(programs) => {
                    if !programs.internal.is_empty() {
                        warnings.push(CompileWarning::InternalClearCostUnqualified {
                            samples_per_quantum: programs.internal_clear_work,
                        });
                    }
                    plan.producer_programs = programs;
                    let predicted = ir
                        .predicted_quantum_cost_ratio(profile.capabilities().sample_rate())
                        .unwrap_or(profile.limits().cost().predicted_quantum_cost_ratio());
                    plan.set_predicted_quantum_cost_ratio(predicted);
                    Ok(plan)
                }
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

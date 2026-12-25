//! Frozen 2dbf3658 producer preparation/proof/runtime; names, test proof visibility and enclosing impls adapted.
use super::*;
impl ProducerPrograms {
    pub(crate) fn prepare_original(
        declarations: &PlanDeclarations,
        plan: &CompiledPlan,
    ) -> Result<Self, CompileError> {
        if declarations.runtime_parameters.is_empty() && declarations.internal_producers.is_empty()
        {
            return Ok(Self::default());
        }
        // A deliberately narrow influence proof: no control, feedback or script path
        // is permitted beside these first consumers. Audio dependencies below use the
        // last preceding writer, rather than equating reused buffer regions with nodes.
        if !plan.prepared_scripts().is_empty()
            || plan
                .prepared_nodes()
                .iter()
                .any(|node| matches!(node, PreparedNode::Controller { .. }))
            || plan.ops().iter().any(|op| {
                matches!(
                    op,
                    PlanOp::Modulate(_)
                        | PlanOp::FeedbackWrite { .. }
                        | PlanOp::CaptureModulation { .. }
                )
            })
        {
            return Err(refuse(
                "first consumers refuse modulation, feedback and scripts",
            ));
        }
        let mut authored = Vec::new();
        let mut declarations_authored = declarations.runtime_parameters.clone();
        declarations_authored.sort_by_key(RuntimeParameterProgram::id);
        if declarations_authored
            .windows(2)
            .any(|pair| pair[0].id() == pair[1].id())
        {
            return Err(refuse("duplicate runtime program identity"));
        }
        let mut claimed = Vec::new();
        for declaration in declarations_authored {
            let mut slots = Vec::new();
            let mut targets = Vec::new();
            for (index, entry) in declaration.entries().iter().enumerate() {
                let slot = plan
                    .resolve_parameter(entry.node(), entry.parameter())
                    .ok_or_else(|| refuse("runtime target does not resolve"))?;
                let target = plan
                    .parameter_targets()
                    .get(slot.index())
                    .ok_or_else(|| refuse("runtime row missing"))?;
                if target.instances.get() != 1
                    || target.control != TRIM_LEVEL
                    || !matches!(
                        plan.prepared_for_node(target.node),
                        Some(PreparedNode::Trim { .. })
                    )
                {
                    return Err(refuse("runtime target must be a global native Trim level"));
                }
                if !plan.authored_steps().iter().any(|(_, scope, node)| {
                    *scope == ExecutionScope::Global && *node == target.node
                }) {
                    return Err(refuse("runtime target must have Global execution scope"));
                }
                prove_downstream_original(plan, target.node)?;
                // This first consumer admits only nonnegative Trim amplitudes.
                // Amplitude itself also permits negative values (signal inversion).
                if entry.value().as_f32() < 0.0 {
                    return Err(refuse("runtime Trim amplitude is negative"));
                }
                if !slots.contains(&slot) {
                    if claimed.contains(&slot) {
                        return Err(refuse("two runtime programs claim one target"));
                    }
                    targets.push(index);
                }
                slots.push(slot);
            }
            targets.sort_by_key(|index| {
                let entry = declaration.entries()[*index];
                (entry.node(), entry.parameter())
            });
            for index in &targets {
                claimed.push(slots[*index]);
            }
            authored.push(ParameterProgram {
                declaration,
                slots: slots.into_boxed_slice(),
                targets: targets.into_boxed_slice(),
            });
        }
        let mut declarations_internal = declarations.internal_producers.clone();
        declarations_internal.sort_by_key(|declaration| declaration.node());
        if declarations_internal
            .windows(2)
            .any(|pair| pair[0].node() == pair[1].node())
        {
            return Err(refuse("duplicate internal Delay emitter"));
        }
        let mut internal = Vec::new();
        let mut internal_bound = 0_u32;
        let mut internal_clear_work = 0_usize;
        for declaration in declarations_internal {
            if !plan
                .authored_steps()
                .iter()
                .any(|(node, _, _)| *node == declaration.node())
            {
                return Err(refuse("internal target node does not exist"));
            }
            let mut matches = plan.authored_steps().iter().filter(|(node, scope, _)| {
                *node == declaration.node() && *scope == ExecutionScope::Global
            });
            let (_, _, node) = matches
                .next()
                .ok_or_else(|| refuse("internal target is not global"))?;
            if matches.next().is_some()
                || !matches!(
                    plan.prepared_for_node(*node),
                    Some(PreparedNode::Delay { .. })
                )
            {
                return Err(refuse("internal target must be one global native Delay"));
            }
            prove_downstream_original(plan, *node)?;
            internal_bound = internal_bound
                .checked_add(declaration.per_quantum().get())
                .ok_or_else(|| refuse("internal bound overflow"))?;
            let Some(PreparedNode::Delay { line, .. }) = plan.prepared_for_node(*node) else {
                return Err(refuse("internal target must be a native Delay"));
            };
            let writes = line
                .checked_mul(2)
                .and_then(|samples| {
                    samples.checked_mul(usize::try_from(declaration.per_quantum().get()).ok()?)
                })
                .ok_or_else(|| refuse("internal clear work overflow"))?;
            internal_clear_work = internal_clear_work
                .checked_add(writes)
                .ok_or_else(|| refuse("internal clear work overflow"))?;
            internal.push(InternalProgram {
                declaration,
                node: *node,
            });
        }
        Ok(Self {
            authored: authored.into_boxed_slice(),
            internal: internal.into_boxed_slice(),
            internal_bound: EventCount::measured(internal_bound),
            internal_clear_work: crate::quantities::SampleCount::new(internal_clear_work),
        })
    }
}
pub(super) fn prove_downstream_original(
    plan: &CompiledPlan,
    target: NodeSlot,
) -> Result<(), CompileError> {
    let mut affected = Vec::new();
    let mut writers = Vec::new();
    let mut found = false;
    for op in plan.ops() {
        if let PlanOp::Node(step) = op {
            let depends = step.node() == target
                || step.inputs().iter().flatten().any(|input| {
                    writers
                        .iter()
                        .rev()
                        .find(|(buffer, _)| buffer == input)
                        .is_some_and(|(_, node)| affected.contains(node))
                });
            if depends {
                if step.role() != NodeRole::Global {
                    return Err(refuse("producer can influence a voice or shared sum"));
                }
                affected.push(step.node());
            }
            if step.node() == target {
                found = true;
            }
            writers.push((step.out(), step.node()));
        }
    }
    if !found {
        return Err(refuse("producer target missing from schedule"));
    }
    Ok(())
}
impl ProducerRuntime {
    pub(crate) fn prepare_original(programs: &ProducerPrograms) -> Self {
        Self {
            initialized: false,
            authored_observed: false,
            authored_counts: vec![EventCount::NONE; programs.authored.len()].into_boxed_slice(),
            #[cfg(test)]
            authored_limit: None,
            arena: vec![None; programs.internal_bound.get() as usize].into_boxed_slice(),
            length: 0,
            observed: false,
            last_time: None,
            internal_peak: EventCount::NONE,
            combined_peak: EventCount::NONE,
            last_internal: EventCount::NONE,
            external: EventCount::NONE,
            #[cfg(test)]
            suppress_authored: false,
            #[cfg(test)]
            suppress_internal: false,
            #[cfg(test)]
            internal_limit: None,
            #[cfg(test)]
            combined_limit: None,
        }
    }
}

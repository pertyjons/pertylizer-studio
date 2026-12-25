//! Cold proofs and fixed records for the two real mixed load consumers.
use crate::compile::storage::{PreparationStage, StorageContext};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::Finalization);
pub(crate) mod storage;
const RUNTIME_STORAGE: StorageContext = StorageContext::new(PreparationStage::ProducerRuntime);
#[cfg(test)]
mod preparation_original;
#[cfg(test)]
pub(crate) mod storage_tests;
use crate::{
    diagnostics::CompileError,
    ir::{ExecutionScope, InternalProducerDeclaration, PlanDeclarations, RuntimeParameterProgram},
    node::kernels::{PreparedNode, TRIM_LEVEL},
    plan::{CompiledPlan, NodeRole, NodeSlot, ParameterSlot, PlanOp},
    quantities::EventCount,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParameterProgram {
    pub(crate) declaration: RuntimeParameterProgram,
    pub(crate) slots: Box<[ParameterSlot]>,
    /// Entry indices, one per distinct stable target, in stable target order.
    pub(crate) targets: Box<[usize]>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InternalProgram {
    pub(crate) declaration: InternalProducerDeclaration,
    pub(crate) node: NodeSlot,
}
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProducerPrograms {
    pub(crate) authored: Box<[ParameterProgram]>,
    pub(crate) internal: Box<[InternalProgram]>,
    pub(crate) internal_bound: EventCount,
    pub(crate) internal_clear_work: crate::quantities::SampleCount,
}
fn refuse(reason: &'static str) -> CompileError {
    CompileError::ProducerProgram { reason }
}
impl ProducerPrograms {
    pub(crate) fn present(&self) -> bool {
        !self.authored.is_empty() || !self.internal.is_empty()
    }
    pub(crate) fn prepare(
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
        let scheduled = plan
            .ops()
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count();
        let _quote = storage::ProducerStorageQuote::for_declarations(
            declarations,
            crate::compile::storage::PreparationEntries::new(scheduled),
        )?;
        let mut affected = STORAGE.reserve(scheduled, "producer affected nodes")?;
        let mut writers = STORAGE.reserve(scheduled, "producer preceding writers")?;
        let mut authored =
            STORAGE.reserve(declarations.runtime_parameters.len(), "parameter programs")?;
        let mut declarations_authored = STORAGE.reserve(
            declarations.runtime_parameters.len(),
            "parameter declaration references",
        )?;
        for declaration in &declarations.runtime_parameters {
            STORAGE.push(
                &mut declarations_authored,
                declaration,
                "parameter declaration references",
            )?;
        }
        declarations_authored.sort_unstable_by_key(|declaration| declaration.id());
        if declarations_authored
            .windows(2)
            .any(|pair| pair[0].id() == pair[1].id())
        {
            return Err(refuse("duplicate runtime program identity"));
        }
        let entries = declarations
            .runtime_parameters
            .iter()
            .try_fold(0_usize, |n, declaration| {
                n.checked_add(declaration.entries().len())
            })
            .ok_or(crate::compile::storage::PreparationStorageError::Layout {
                stage: PreparationStage::Finalization,
            })?;
        let mut claimed = STORAGE.reserve(entries, "producer claimed targets")?;
        for declaration in declarations_authored {
            let mut slots =
                STORAGE.reserve(declaration.entries().len(), "producer parameter slots")?;
            let mut targets =
                STORAGE.reserve(declaration.entries().len(), "producer target scratch")?;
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
                prove_downstream(plan, target.node, &mut affected, &mut writers)?;
                // This first consumer admits only nonnegative Trim amplitudes.
                // Amplitude itself also permits negative values (signal inversion).
                if entry.value().as_f32() < 0.0 {
                    return Err(refuse("runtime Trim amplitude is negative"));
                }
                if !slots.contains(&slot) {
                    if claimed.contains(&slot) {
                        return Err(refuse("two runtime programs claim one target"));
                    }
                    STORAGE.push(&mut targets, index, "producer target scratch")?;
                }
                STORAGE.push(&mut slots, slot, "producer parameter slots")?;
            }
            targets.sort_unstable_by_key(|index| {
                let entry = declaration.entries()[*index];
                (entry.node(), entry.parameter())
            });
            for index in &targets {
                STORAGE.push(&mut claimed, slots[*index], "producer claimed targets")?;
            }
            let retained_targets = STORAGE.copy(&targets, "producer retained targets")?;
            let declaration = declaration.try_copy_prepared()?;
            STORAGE.push(
                &mut authored,
                ParameterProgram {
                    declaration,
                    slots: slots.into_boxed_slice(),
                    targets: retained_targets.into_boxed_slice(),
                },
                "parameter programs",
            )?;
        }
        let mut declarations_internal = STORAGE.reserve(
            declarations.internal_producers.len(),
            "internal declaration references",
        )?;
        for declaration in &declarations.internal_producers {
            STORAGE.push(
                &mut declarations_internal,
                declaration,
                "internal declaration references",
            )?;
        }
        declarations_internal.sort_unstable_by_key(|declaration| declaration.node());
        if declarations_internal
            .windows(2)
            .any(|pair| pair[0].node() == pair[1].node())
        {
            return Err(refuse("duplicate internal Delay emitter"));
        }
        let mut internal =
            STORAGE.reserve(declarations.internal_producers.len(), "internal programs")?;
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
            prove_downstream(plan, *node, &mut affected, &mut writers)?;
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
            STORAGE.push(
                &mut internal,
                InternalProgram {
                    declaration: *declaration,
                    node: *node,
                },
                "internal programs",
            )?;
        }
        Ok(Self {
            authored: authored.into_boxed_slice(),
            internal: internal.into_boxed_slice(),
            internal_bound: EventCount::measured(internal_bound),
            internal_clear_work: crate::quantities::SampleCount::new(internal_clear_work),
        })
    }
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn same_program(&self, other: &Self) -> bool {
        self.authored.len() == other.authored.len()
            && self.authored.iter().zip(&other.authored).all(|(a, b)| {
                a.declaration == b.declaration
                    && a.slots
                        .iter()
                        .map(|slot| slot.index())
                        .eq(b.slots.iter().map(|slot| slot.index()))
            })
            && self.internal == other.internal
    }
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn writes(&self, slot: ParameterSlot) -> bool {
        self.authored
            .iter()
            .any(|program| program.slots.contains(&slot))
    }
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn heap_bytes(&self) -> u64 {
        let authored = self
            .authored
            .len()
            .saturating_mul(size_of::<ParameterProgram>());
        let internal = self
            .internal
            .len()
            .saturating_mul(size_of::<InternalProgram>());
        self.authored.iter().fold(
            authored.saturating_add(internal) as u64,
            |bytes, program| {
                bytes
                    .saturating_add(
                        program
                            .declaration
                            .entries()
                            .len()
                            .saturating_mul(size_of::<crate::ir::RuntimeParameterEntry>())
                            as u64,
                    )
                    .saturating_add(
                        program
                            .slots
                            .len()
                            .saturating_mul(size_of::<ParameterSlot>())
                            as u64,
                    )
                    .saturating_add(program.targets.len().saturating_mul(size_of::<usize>()) as u64)
            },
        )
    }
}
fn prove_downstream(
    plan: &CompiledPlan,
    target: NodeSlot,
    affected: &mut Vec<NodeSlot>,
    writers: &mut Vec<(crate::plan::BufferSlot, NodeSlot)>,
) -> Result<(), CompileError> {
    affected.clear();
    writers.clear();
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
                STORAGE.push(affected, step.node(), "producer affected nodes")?;
            }
            if step.node() == target {
                found = true;
            }
            STORAGE.push(
                writers,
                (step.out(), step.node()),
                "producer preceding writers",
            )?;
        }
    }
    if !found {
        return Err(refuse("producer target missing from schedule"));
    }
    Ok(())
}
/// Conservative exact-size cold allocation charge, independent of allocator capacity.
pub(crate) fn declaration_bytes(declarations: &PlanDeclarations) -> u64 {
    declarations
        .runtime_parameters
        .iter()
        .fold(0_u64, |bytes, program| {
            bytes
                .saturating_add(size_of::<ParameterProgram>() as u64)
                .saturating_add((program.entries().len() as u64).saturating_mul(
                    (size_of::<crate::ir::RuntimeParameterEntry>()
                        + size_of::<ParameterSlot>()
                        + size_of::<usize>()) as u64,
                ))
        })
        .saturating_add(
            (declarations.internal_producers.len() as u64)
                .saturating_mul(size_of::<InternalProgram>() as u64),
        )
}

impl Default for ProducerPrograms {
    fn default() -> Self {
        Self {
            authored: Box::default(),
            internal: Box::default(),
            internal_bound: EventCount::NONE,
            internal_clear_work: crate::quantities::SampleCount::ZERO,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub(crate) struct InternalEvent {
    pub(crate) node: NodeSlot,
    pub(crate) offset: crate::time::QuantumOffset,
}
#[derive(Debug)]
pub(crate) struct ProducerRuntime {
    pub(crate) initialized: bool,
    pub(crate) authored_observed: bool,
    pub(crate) authored_counts: Box<[EventCount]>,
    #[cfg(test)]
    pub(crate) authored_limit: Option<EventCount>,
    pub(crate) arena: Box<[Option<InternalEvent>]>,
    pub(crate) length: usize,
    pub(crate) observed: bool,
    pub(crate) last_time: Option<crate::time::SampleTime>,
    pub(crate) internal_peak: EventCount,
    pub(crate) combined_peak: EventCount,
    pub(crate) last_internal: EventCount,
    pub(crate) external: EventCount,
    #[cfg(test)]
    pub(crate) suppress_authored: bool,
    #[cfg(test)]
    pub(crate) suppress_internal: bool,
    #[cfg(test)]
    pub(crate) internal_limit: Option<EventCount>,
    #[cfg(test)]
    pub(crate) combined_limit: Option<EventCount>,
}
impl ProducerRuntime {
    pub(crate) fn prepare(
        programs: &ProducerPrograms,
    ) -> Result<Self, crate::compile::storage::PreparationStorageError> {
        let quote = storage::ProducerRuntimeStorageQuote::for_counts(
            crate::compile::storage::PreparationEntries::new(programs.authored.len()),
            programs.internal_bound,
        )?;
        Ok(Self {
            initialized: false,
            authored_observed: false,
            authored_counts: RUNTIME_STORAGE
                .filled(
                    quote.authored.get(),
                    EventCount::NONE,
                    "producer event tallies",
                )?
                .into_boxed_slice(),
            #[cfg(test)]
            authored_limit: None,
            arena: RUNTIME_STORAGE
                .filled(quote.events.get(), None, "producer event arena")?
                .into_boxed_slice(),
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
        })
    }
}
pub(crate) fn internal_scratch_bytes(bound: EventCount) -> u64 {
    u64::from(bound.get()).saturating_mul(
        (size_of::<Option<InternalEvent>>() + size_of::<crate::node::kernels::TimedControl>())
            as u64,
    )
}

#[cfg(test)]
mod tests;

//! Complete parent338a9f9c binder, with only a borrowed argument carrier.
use super::*;
pub(super) struct Inputs<'a> {
    pub(super) ir: &'a GraphIr,
    pub(super) plan_id: crate::plan::PlanId,
    pub(super) node_slots: &'a lookup::NodeBindings<NodeSlot>,
    pub(super) prepared_slots: &'a lookup::NodeBindings<crate::plan::PreparedSlot>,
    pub(super) parameter_targets: &'a [ParameterTarget],
    pub(super) note_addresses: &'a [NoteAddress],
}
impl Inputs<'_> {
    pub(super) fn run(
        &self,
        note_targets: &mut [NoteTarget],
        note_magnitudes: &mut Vec<NoteMagnitudeTarget>,
        prepared_tunings: &mut Vec<crate::tuning::PreparedTuning>,
    ) -> Result<(), CompileError> {
        let Self {
            ir,
            plan_id,
            node_slots,
            prepared_slots,
            parameter_targets,
            note_addresses,
        } = *self;

        let scopes: HashMap<NodeId, crate::ir::ExecutionScope> = ir
            .nodes()
            .iter()
            .map(|node| (node.id(), node.scope()))
            .collect();
        // `P08-S002`: a note's destinations are its **island's** — the nodes of its scope it is
        // connected to — so a whole project's instruments, each its own island in the one voice
        // scope, are bound apart.
        let islands = ir.note_islands();
        // The slot of each (node, control), indexed once: a destination is resolved by one
        // lookup rather than a search over the target table per destination, which an
        // independent review found quadratic in the node count for a scope of many pitch
        // destinations — and lowering runs before the exact budget refusal.
        let slot_of: HashMap<(NodeSlot, crate::node::kernels::ControlIndex), ParameterSlot> =
            parameter_targets
                .iter()
                .enumerate()
                .map(|(index, target)| {
                    (
                        (target.node, target.control),
                        ParameterSlot::new(plan_id, index),
                    )
                })
                .collect();

        // Two playable nodes in one island share one set of destinations, so playing either
        // would move the other's velocity. Checked over the note addresses, which is exactly
        // the set of playable nodes. The invariant states the rule over the voice scope — that
        // is where two instruments land — and the check is over every scope's islands because
        // the reason is: the binding merges within an island, whichever scope it is in.
        let mut played: Vec<(crate::ir::NoteIsland, NodeId)> = Vec::new();
        for address in note_addresses {
            let (Some(scope), Some(island)) = (
                scopes.get(&address.node).copied(),
                islands.get(&address.node).copied(),
            ) else {
                continue;
            };
            if let Some((_, first)) = played.iter().find(|(held, _)| *held == island) {
                return Err(CompileError::AmbiguousNoteScope {
                    first: *first,
                    second: address.node,
                    scope,
                });
            }
            played.push((island, address.node));
        }

        for address in note_addresses {
            let (Some(scope), Some(island)) = (
                scopes.get(&address.node).copied(),
                islands.get(&address.node).copied(),
            ) else {
                continue;
            };
            let start = note_magnitudes.len();
            let mut has_velocity = false;
            // Every node of the island, in the plan's declaration order, so the expansion a note
            // produces is the same list on every admission of one plan.
            for node in ir.nodes() {
                if islands.get(&node.id()).copied() != Some(island) {
                    continue;
                }
                let (Some(descriptor), Some(slot)) =
                    (ir.descriptor(node.kind()), node_slots.get(&node.id()))
                else {
                    continue;
                };
                for spec in &descriptor.controls {
                    let Some(magnitude) = spec.magnitude else {
                        continue;
                    };
                    let tuning = match magnitude {
                        NoteMagnitude::Velocity => {
                            has_velocity = true;
                            None
                        }
                        // ADR-0026 clause 5: an edge, resolved through nothing.
                        NoteMagnitude::KeyNumber
                        | NoteMagnitude::Trigger
                        | NoteMagnitude::Source(_) => None,
                        NoteMagnitude::Pitch => {
                            let Some(tuning) = ir.tuning_of(scope) else {
                                return Err(CompileError::ScopeWithoutTuning {
                                    node: node.id(),
                                    scope,
                                });
                            };
                            // Deduplicated by comparing the tables themselves: `SOUND-INV-021`
                            // charges one prepared table once however many nodes reference it,
                            // so two scopes naming one scale must not become two tables in the
                            // report. **Not by digest** — that is a 64-bit hash, and a collision
                            // would make the second scope resolve every key through the first
                            // scale. Off the audio thread, once per destination.
                            let index = prepared_tunings
                                .iter()
                                .position(|held: &crate::tuning::PreparedTuning| held == tuning)
                                .unwrap_or_else(|| {
                                    prepared_tunings.push(tuning.clone());
                                    prepared_tunings.len() - 1
                                });
                            Some(crate::plan::TuningSlot::new(plan_id, index))
                        }
                    };
                    // Composed through the control's own slot, so a destination a note reaches
                    // is one a `SetParameter` reaches the same way. A magnitude on a control
                    // with no slot is a declaration the tests forbid; refused here, not skipped.
                    let Some(parameter) = slot_of.get(&(*slot, spec.control)).copied() else {
                        return Err(CompileError::DestinationWithoutSlot { node: node.id() });
                    };
                    let prepared = prepared_slots
                        .get(&node.id())
                        .copied()
                        .ok_or(CompileError::MagnitudeWithoutPreparedRecord { node: node.id() })?;
                    note_magnitudes.push(NoteMagnitudeTarget {
                        node: *slot,
                        prepared: crate::plan::NotePreparedBinding::new(plan_id, *slot, prepared),
                        control: spec.control,
                        parameter,
                        magnitude,
                        tuning,
                    });
                }
            }
            if !has_velocity {
                return Err(CompileError::NoteScopeWithoutVelocity {
                    node: address.node,
                    scope,
                });
            }
            if let Some(target) = note_targets.get_mut(address.slot.index()) {
                target.magnitudes = crate::plan::NoteMagnitudeRange::new(
                    start,
                    note_magnitudes.len().saturating_sub(start),
                );
            }
        }
        Ok(())
    }
}

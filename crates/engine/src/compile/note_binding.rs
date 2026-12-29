//! Bounded cold note-magnitude binding; island identity and append order stay authored.
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use super::*;
use crate::node::kernels::ControlIndex;
const STORAGE: StorageContext = StorageContext::new(PreparationStage::NoteBinding);

/// Physical record upper bounds; counts are not node, note, or slot identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteBindingShape {
    parameters: PreparationEntries,
    notes: PreparationEntries,
    magnitudes: PreparationEntries,
    tunings: PreparationEntries,
}
impl NoteBindingShape {
    /// Describe parameter rows, note addresses, authored magnitude controls and scope tunings.
    pub const fn new(
        parameters: PreparationEntries,
        notes: PreparationEntries,
        magnitudes: PreparationEntries,
        tunings: PreparationEntries,
    ) -> Self {
        Self {
            parameters,
            notes,
            magnitudes,
            tunings,
        }
    }
    /// Count borrowed declarations without allocation or musical execution.
    /// Output uses these bounds only after refusing duplicate played islands, so
    /// each authored node/control can append at most once, regardless of voice count.
    pub fn for_graph(
        ir: &GraphIr,
        parameters: PreparationEntries,
        notes: PreparationEntries,
    ) -> Result<Self, PreparationStorageError> {
        let mut magnitudes = 0_usize;
        for node in ir.nodes() {
            let count = ir.descriptor(node.kind()).map_or(0, |descriptor| {
                descriptor
                    .controls
                    .iter()
                    .filter(|spec| spec.magnitude.is_some())
                    .count()
            });
            magnitudes = magnitudes
                .checked_add(count)
                .ok_or(PreparationStorageError::Layout {
                    stage: PreparationStage::NoteBinding,
                })?;
        }
        Ok(Self::new(
            parameters,
            notes,
            PreparationEntries::new(magnitudes),
            PreparationEntries::new(ir.tunings().len()),
        ))
    }
}
/// Conservative requested array backing only; allocator overhead/RSS and other owners are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteBindingStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl NoteBindingStorageQuote {
    /// Check all four backing layouts and their overlap without allocation.
    pub fn for_shape(shape: NoteBindingShape) -> Result<Self, PreparationStorageError> {
        let retained = STORAGE.add(
            STORAGE.bytes::<NoteMagnitudeTarget>(shape.magnitudes.get())?,
            STORAGE.bytes::<crate::tuning::PreparedTuning>(shape.tunings.get())?,
        )?;
        let scratch = STORAGE.add(
            STORAGE.bytes::<ParameterRow>(shape.parameters.get())?,
            STORAGE.bytes::<(crate::ir::NoteIsland, NodeId)>(shape.notes.get())?,
        )?;
        Ok(Self {
            construction: STORAGE.add(retained, scratch)?,
            retained,
        })
    }
    /// Bound simultaneous parameter/island scratch and magnitude/tuning output capacity.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Bound output Vec capacities handed to the plan, including unused records.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}

type ParameterRow = ((NodeSlot, ControlIndex), ParameterSlot);
struct ParameterIndex {
    rows: Vec<ParameterRow>,
}
impl ParameterIndex {
    fn new(
        targets: &[ParameterTarget],
        plan: crate::plan::PlanId,
    ) -> Result<Self, PreparationStorageError> {
        let mut rows = STORAGE.reserve(targets.len(), "note parameter index")?;
        for (index, target) in targets.iter().enumerate() {
            STORAGE.push(
                &mut rows,
                (
                    (target.node, target.control),
                    ParameterSlot::new(plan, index),
                ),
                "note parameter index",
            )?;
        }
        rows.sort_unstable_by_key(|(key, slot)| (*key, slot.index()));
        Ok(Self { rows })
    }
    fn get(&self, key: &(NodeSlot, ControlIndex)) -> Option<&ParameterSlot> {
        let end = self.rows.partition_point(|(held, _)| held <= key);
        self.rows
            .get(end.checked_sub(1)?)
            .filter(|(held, _)| held == key)
            .map(|(_, slot)| slot)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a> {
    pub(super) ir: &'a GraphIr,
    pub(super) plan_id: crate::plan::PlanId,
    pub(super) node_slots: &'a lookup::NodeBindings<NodeSlot>,
    pub(super) prepared_slots: &'a lookup::NodeBindings<crate::plan::PreparedSlot>,
    pub(super) parameter_targets: &'a [ParameterTarget],
    pub(super) note_addresses: &'a [NoteAddress],
}
pub(super) struct Output {
    pub(super) note_magnitudes: Vec<NoteMagnitudeTarget>,
    pub(super) prepared_tunings: Vec<crate::tuning::PreparedTuning>,
    pub(super) fault: Option<CompileError>,
}
impl Inputs<'_> {
    /// SOUND-INV-021: the producer names a played node; admission gathers its
    /// island's declared magnitude destinations in IR order. The caller never
    /// names those destinations, preserving SOUND-INV-016 ownership.
    ///
    /// Duplicate played islands, missing velocity and pitch without scope tuning
    /// retain the old semantic refusal order and partial output. Storage failures
    /// abort the candidate rather than hiding behind an earlier semantic fault.
    pub(super) fn bind(
        self,
        note_targets: &mut [NoteTarget],
    ) -> Result<Output, PreparationStorageError> {
        let mut output = Output {
            note_magnitudes: Vec::new(),
            prepared_tunings: Vec::new(),
            fault: None,
        };
        match self.bind_into(
            note_targets,
            &mut output.note_magnitudes,
            &mut output.prepared_tunings,
        ) {
            Ok(()) => {}
            Err(CompileError::PreparationStorage(error)) => return Err(error),
            Err(error) => output.fault = Some(error),
        }
        Ok(output)
    }
    fn bind_into(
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

        // `P08-S002`: a note's destinations are its **island's** — the nodes of its scope it is
        // connected to — so a whole project's instruments, each its own island in the one voice
        // scope, are bound apart.
        let islands = ir.note_islands();
        // The slot of each (node, control), indexed once: a destination is resolved by one
        // lookup rather than a search over the target table per destination, which an
        // independent review found quadratic in the node count for a scope of many pitch
        // destinations — and lowering runs before the exact budget refusal.
        let slot_of = ParameterIndex::new(parameter_targets, plan_id)?;

        // Two playable nodes in one island share one set of destinations, so playing either
        // would move the other's velocity. Checked over the note addresses, which is exactly
        // the set of playable nodes. The invariant states the rule over the voice scope — that
        // is where two instruments land — and the check is over every scope's islands because
        // the reason is: the binding merges within an island, whichever scope it is in.
        let mut played = STORAGE.reserve(note_addresses.len(), "played note islands")?;
        for address in note_addresses {
            let (Some(scope), Some(island)) = (
                ir.scope_of(address.node),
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
            STORAGE.push(&mut played, (island, address.node), "played note islands")?;
        }

        let shape = NoteBindingShape::for_graph(
            ir,
            PreparationEntries::new(parameter_targets.len()),
            PreparationEntries::new(note_addresses.len()),
        )?;
        *note_magnitudes = STORAGE.reserve(shape.magnitudes.get(), "note magnitude records")?;
        *prepared_tunings = STORAGE.reserve(shape.tunings.get(), "note tuning records")?;

        for address in note_addresses {
            let (Some(scope), Some(island)) = (
                ir.scope_of(address.node),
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
                        | NoteMagnitude::Lane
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
                            let index = if let Some(index) =
                                prepared_tunings.iter().position(|held| held == tuning)
                            {
                                index
                            } else {
                                let index = prepared_tunings.len();
                                STORAGE.push(
                                    prepared_tunings,
                                    tuning.clone(),
                                    "note tuning records",
                                )?;
                                index
                            };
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
                    STORAGE.push(
                        note_magnitudes,
                        NoteMagnitudeTarget {
                            node: *slot,
                            prepared: crate::plan::NotePreparedBinding::new(
                                plan_id, *slot, prepared,
                            ),
                            control: spec.control,
                            parameter,
                            magnitude,
                            tuning,
                        },
                        "note magnitude records",
                    )?;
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
                if target.delivery == crate::plan::NoteGateDelivery::TriggerMagnitude
                    && note_magnitudes
                        .get(start..)
                        .ok_or(CompileError::NoteTriggerBinding { node: address.node })?
                        .iter()
                        .filter(|magnitude| {
                            magnitude.magnitude == NoteMagnitude::Trigger
                                && magnitude.node == target.node
                                && magnitude.control == target.control
                                && magnitude.parameter == target.parameter
                        })
                        .count()
                        != 1
                {
                    return Err(CompileError::NoteTriggerBinding { node: address.node });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

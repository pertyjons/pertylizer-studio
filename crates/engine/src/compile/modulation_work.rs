//! Bounded modulation scratch; schedule operations are a separate owner.
use super::lowering_schedule::Lowering;
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use crate::ir::{GraphIr, IrModulation, NodeId, ParameterId};
use crate::plan::{ModulationStep, PlanOp};
use crate::quantities::PreparedBytes;

const STORAGE: StorageContext = StorageContext::new(PreparationStage::LoweringModulation);

/// Borrowed landing references and deferred operations, including conservative spare rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ModulationWorkShape {
    landing: PreparationEntries,
    deferred: PreparationEntries,
}
impl ModulationWorkShape {
    pub const fn new(landing: PreparationEntries, deferred: PreparationEntries) -> Self {
        Self { landing, deferred }
    }
    /// Count immutable metadata without executing nodes or allocating scratch.
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        let mut deferred = 0;
        for modulation in ir.modulations() {
            let (id, parameter) = modulation.target();
            let target = ir
                .node(id)
                .ok_or_else(|| STORAGE.capacity("modulation target"))?;
            if ir.is_modulation_source(id) {
                continue;
            }
            let matches = ir.descriptor(target.kind()).map_or(0, |descriptor| {
                descriptor
                    .controls
                    .iter()
                    .filter(|spec| spec.parameter == parameter && spec.law.admits_writes())
                    .count()
            });
            let instances = usize::try_from(ir.scope_voice_instances(target.scope()).get())
                .map_err(|_| layout())?;
            deferred = add(deferred, mul(matches, instances)?)?;
        }
        Ok(Self::new(
            PreparationEntries::new(ir.modulations().len()),
            PreparationEntries::new(deferred),
        ))
    }
}
const fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::LoweringModulation,
    }
}
fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}

/// Both full scratch capacities overlap the node walk; neither is retained in the plan.
/// Excludes borrowed IR, inline cursors/headers, schedule storage and allocator overhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ModulationWorkStorageQuote {
    backing: PreparedBytes,
}
impl ModulationWorkStorageQuote {
    pub fn for_shape(shape: ModulationWorkShape) -> Result<Self, PreparationStorageError> {
        Ok(Self {
            backing: STORAGE.add(
                STORAGE.bytes::<&IrModulation>(shape.landing.get())?,
                STORAGE.bytes::<PlanOp>(shape.deferred.get())?,
            )?,
        })
    }
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        Self::for_shape(ModulationWorkShape::for_graph(ir)?)
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.backing
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        PreparedBytes::NONE
    }
}

pub(super) struct Work<'a> {
    pub(super) deferred: Deferred,
    pub(super) landing: Landing<'a>,
}
impl<'a> Work<'a> {
    pub(super) fn new(ir: &'a GraphIr) -> Result<Self, PreparationStorageError> {
        Self::for_shape(ir.modulations(), ModulationWorkShape::for_graph(ir)?)
    }
    fn for_shape(
        modulations: &'a [IrModulation],
        shape: ModulationWorkShape,
    ) -> Result<Self, PreparationStorageError> {
        let _quote = ModulationWorkStorageQuote::for_shape(shape)?;
        Ok(Self {
            deferred: Deferred {
                operations: STORAGE.reserve(shape.deferred.get(), "deferred modulations")?,
            },
            landing: Landing {
                all: modulations,
                rows: STORAGE.reserve(shape.landing.get(), "modulation landing references")?,
            },
        })
    }
}
pub(super) struct Deferred {
    operations: Vec<PlanOp>,
}
impl Deferred {
    pub(super) fn push(&mut self, step: ModulationStep) -> Result<(), PreparationStorageError> {
        STORAGE.push(
            &mut self.operations,
            PlanOp::Modulate(step),
            "deferred modulations",
        )
    }
    pub(super) fn len(&self) -> usize {
        self.operations.len()
    }
    pub(super) fn into_operations(self) -> std::vec::IntoIter<PlanOp> {
        self.operations.into_iter()
    }
}
pub(super) struct Landing<'a> {
    all: &'a [IrModulation],
    rows: Vec<&'a IrModulation>,
}
impl Landing<'_> {
    pub(super) fn select(
        &mut self,
        node: NodeId,
        parameter: ParameterId,
    ) -> Result<(), PreparationStorageError> {
        self.rows.clear();
        for modulation in self.all {
            if modulation.target() == (node, parameter) {
                STORAGE.push(&mut self.rows, modulation, "modulation landing references")?;
            }
        }
        Ok(())
    }
    pub(super) fn rows(&self) -> &[&IrModulation] {
        &self.rows
    }
}

/// Reproduce the old source composition splice with an inline insertion cursor.
/// Its operations occupy the separately quoted schedule array, with no work Vec.
#[must_use]
pub(super) struct OwnInsertions {
    at: usize,
    inserted: usize,
}
impl OwnInsertions {
    pub(super) const fn new(operations: usize, instances: usize) -> Self {
        Self {
            // Preserve the old computed splice point, including its saturation policy.
            at: operations.saturating_sub(instances),
            inserted: 0,
        }
    }
    pub(super) fn insert(
        &mut self,
        state: &mut Lowering,
        step: ModulationStep,
    ) -> Result<(), PreparationStorageError> {
        let at = add(self.at, self.inserted)?;
        let next = add(self.inserted, 1)?;
        state.insert_op(at, PlanOp::Modulate(step))?;
        self.inserted = next;
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests;

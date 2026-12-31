//! A compiled project.
use super::*;

#[derive(Debug)]
pub struct NativeProgram {
    pub(super) snapshot: ProjectSnapshot,
    pub(super) plan: std::sync::Arc<CompiledPlan>,
    pub(super) recipe: std::sync::Arc<settings::Recipe>,
    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) target: Option<NoteSlot>,
    pub(super) notes: AdmittedProjectedNotes<NativeIntent>,
    pub(super) contexts: Vec<PlacementSourceContext>,
    pub(super) authored: BTreeMap<NodeId, CoreNode>,
    pub(super) derived: BTreeMap<DerivedNodeIdentity, CoreNode>,
    pub(super) lowered_nodes: Vec<IrNode>,
    pub(super) lowered_edges: Vec<perty_engine::ir::IrEdge>,
    pub(super) modulations: Vec<LoweredModulation>,
    pub(super) dispositions: Vec<Disposition>,
}

impl NativeProgram {
    pub const fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub fn lowered_edges(&self) -> &[perty_engine::ir::IrEdge] {
        &self.lowered_edges
    }
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }
    pub(crate) const fn recipe(&self) -> &std::sync::Arc<settings::Recipe> {
        &self.recipe
    }
    pub(crate) const fn shared_plan(&self) -> &std::sync::Arc<CompiledPlan> {
        &self.plan
    }
    #[cfg(test)]
    /// A single-instrument note address only. A whole project deliberately has
    /// no implicit live instrument; this is not a live-source admission certificate.
    #[allow(dead_code)]
    pub const fn target(&self) -> Option<NoteSlot> {
        self.target
    }
    pub const fn notes(&self) -> &AdmittedProjectedNotes<NativeIntent> {
        &self.notes
    }
    pub fn contexts(&self) -> &[PlacementSourceContext] {
        &self.contexts
    }
    pub const fn authored(&self) -> &BTreeMap<NodeId, CoreNode> {
        &self.authored
    }
    pub const fn derived(&self) -> &BTreeMap<DerivedNodeIdentity, CoreNode> {
        &self.derived
    }
    pub fn dispositions(&self) -> &[Disposition] {
        &self.dispositions
    }
    pub fn modulations(&self) -> &[LoweredModulation] {
        &self.modulations
    }
    pub fn lowered_nodes(&self) -> &[IrNode] {
        &self.lowered_nodes
    }
}

//! Prevalidated allocation-free plan binding operations.
use super::ScopedParameterRestore;
#[cfg(feature = "mixed-transfer-rehearsal")]
impl ScopedParameterRestore {
    pub(crate) fn apply_plan_bindings<B: crate::plan::binding::ProspectiveBindings>(
        &mut self,
        bindings: B,
    ) {
        match &mut self.0 {
            super::RestoreScope::Mixed { slot, .. }
            | super::RestoreScope::ExclusiveGate { slot, .. } => *slot = bindings.parameter(*slot),
            super::RestoreScope::CrossingGate { note, slot, .. } => {
                *note = bindings.note(*note);
                *slot = bindings.parameter(*slot);
            }
        }
    }
}

impl super::PreparedRenderer {
    pub(crate) fn continuation_partition_matches(
        &self,
        partition: &std::sync::Arc<crate::host::mixed_targets::MixedInstancePartition>,
    ) -> bool {
        self.mixed_partition
            .as_ref()
            .is_some_and(|bound| std::sync::Arc::ptr_eq(bound, partition))
    }
}

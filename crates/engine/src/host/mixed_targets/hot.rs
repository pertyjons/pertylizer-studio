//! Prevalidated allocation-free plan binding operations.
use super::MixedInstancePartition;
use crate::plan::{
    ParameterInstanceSpan, ParameterSlot, binding::ProspectiveBindings,
    continuation::StructuralContinuation,
};
#[cfg(feature = "mixed-transfer-rehearsal")]
impl MixedInstancePartition {
    /// Fixed native continuation changes plan labels, never producer/class geometry.
    pub(crate) fn same_fixed_geometry(&self, other: &Self) -> bool {
        if self.compiled_producer != other.compiled_producer
            || self.live_producer != other.live_producer
            || self.compiled_span != other.compiled_span
            || self.live_span != other.live_span
            || self.compiled_nodes != other.compiled_nodes
            || self.live_nodes != other.live_nodes
            || self.shared_sum_nodes != other.shared_sum_nodes
            || self.global_nodes != other.global_nodes
            || self.restoration_groups.len() != other.restoration_groups.len()
        {
            return false;
        }
        for (old, new) in [
            (&self.compiled_rows, &other.compiled_rows),
            (&self.live_rows, &other.live_rows),
            (&self.shared_sum_rows, &other.shared_sum_rows),
            (&self.global_rows, &other.global_rows),
        ] {
            if old.len() != new.len() {
                return false;
            }
            for (old, new) in old.iter().zip(new) {
                if old.plan() != self.plan || new.plan() != other.plan || old.index() != new.index()
                {
                    return false;
                }
            }
        }
        for (old, new) in self
            .restoration_groups
            .iter()
            .zip(&other.restoration_groups)
        {
            if old.parameter.plan() != self.plan
                || new.parameter.plan() != other.plan
                || old.parameter.index() != new.parameter.index()
                || old.instances != new.instances
            {
                return false;
            }
        }
        true
    }
}

#[cfg(feature = "mixed-transfer-rehearsal")]
impl MixedInstancePartition {
    /// Structural continuation keeps both producers, spans and every producer-owned
    /// node and row class, through the proof's own voice pairs. Each old member must
    /// reach a member of the same class; equal sizes and injective pairs make that a
    /// bijection. Global nodes and rows are outside producer custody: the global
    /// migration law decides those by authored identity.
    pub(crate) fn same_structural_geometry<B: ProspectiveBindings>(
        &self,
        other: &Self,
        structural: &StructuralContinuation,
        bindings: B,
    ) -> bool {
        if self.plan != bindings.old_plan()
            || other.plan != bindings.new_plan()
            || self.compiled_producer != other.compiled_producer
            || self.live_producer != other.live_producer
            || self.compiled_span != other.compiled_span
            || self.live_span != other.live_span
            || self.restoration_groups.len() != other.restoration_groups.len()
        {
            return false;
        }
        let nodes = &structural.voice_nodes;
        for (old, new) in [
            (&self.compiled_nodes, &other.compiled_nodes),
            (&self.live_nodes, &other.live_nodes),
            (&self.shared_sum_nodes, &other.shared_sum_nodes),
        ] {
            if old.len() != new.len() {
                return false;
            }
            for node in old {
                let Ok(index) = nodes.binary_search_by_key(node, |pair| pair.old) else {
                    return false;
                };
                let Some(pair) = nodes.get(index) else {
                    return false;
                };
                if new.binary_search(&pair.new).is_err() {
                    return false;
                }
            }
        }
        let rows = &structural.voice_parameters;
        for (old, new) in [
            (&self.compiled_rows, &other.compiled_rows),
            (&self.live_rows, &other.live_rows),
            (&self.shared_sum_rows, &other.shared_sum_rows),
        ] {
            if old.len() != new.len() {
                return false;
            }
            for row in old {
                let Ok(index) = rows.binary_search_by_key(&row.index(), |pair| pair.old.index())
                else {
                    return false;
                };
                let Some(pair) = rows.get(index) else {
                    return false;
                };
                if pair.old != *row || new.binary_search(&pair.new).is_err() {
                    return false;
                }
            }
        }
        // Restoration groups are addressed by authored group, never by position, and
        // each keeps its exact compiled instance span.
        for group in &self.restoration_groups {
            if !bindings.accepts_parameter(group.parameter)
                || !other.has_restoration(bindings.parameter(group.parameter), group.instances)
            {
                return false;
            }
        }
        true
    }

    /// Whether `slot` is one of this plan's restoration groups with exactly `instances`.
    pub(crate) fn has_restoration(
        &self,
        slot: ParameterSlot,
        instances: ParameterInstanceSpan,
    ) -> bool {
        let groups = &self.restoration_groups;
        let Ok(index) = groups.binary_search_by_key(&slot.index(), |group| group.parameter.index())
        else {
            return false;
        };
        groups
            .get(index)
            .is_some_and(|group| group.parameter == slot && group.instances == instances)
    }

    /// Node, row and restoration records one geometry check visits.
    pub(crate) fn binding_records(&self) -> Option<usize> {
        self.compiled_nodes
            .len()
            .checked_add(self.live_nodes.len())?
            .checked_add(self.shared_sum_nodes.len())?
            .checked_add(self.compiled_rows.len())?
            .checked_add(self.live_rows.len())?
            .checked_add(self.shared_sum_rows.len())?
            .checked_add(self.global_nodes.len())?
            .checked_add(self.global_rows.len())?
            .checked_add(self.restoration_groups.len())
    }
}

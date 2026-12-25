//! Checked note-to-map binding and direct row cut lookup; scanned at runtime.
use super::{CompiledPlan, NoteMagnitudeTarget, ParameterWritePolicy};
impl CompiledPlan {
    pub(crate) fn sampler_note_context(
        &self,
        magnitude: &NoteMagnitudeTarget,
        key: crate::quantities::MidiNote,
        velocity: crate::quantities::Velocity,
    ) -> Option<crate::sample::prepared::SamplerContext> {
        if magnitude.parameter.plan() != self.id
            || magnitude.prepared.plan() != self.id
            || magnitude.prepared.node() != magnitude.node
        {
            return None;
        }
        let parameter = self.parameter_targets.get(magnitude.parameter.index())?;
        if parameter.node != magnitude.node
            || parameter.control != magnitude.control
            || parameter.write_policy != ParameterWritePolicy::NoteContext
        {
            return None;
        }
        if magnitude.magnitude != crate::node::NoteMagnitude::Trigger {
            return None;
        }
        let (crate::node::kernels::PreparedNode::Sampler { map, .. }
        | crate::node::kernels::PreparedNode::NoteSampler { map, .. }) =
            self.prepared_nodes.get(magnitude.prepared.slot().index())?
        else {
            return None;
        };
        if parameter.sampler_map != Some(*map) {
            return None;
        }
        self.sampler_map_resources()
            .select_context(*map, key, velocity)
    }
    pub(crate) fn sampler_cut_for_row(
        &self,
        row: usize,
    ) -> Option<crate::sample::prepared::SamplerContext> {
        let target = self.parameter_targets.get(row)?;
        let map = target.sampler_map?;
        // Includes ordinary companion samplers whose OneShot tails would
        // otherwise outlive a cut of the island's direct sampler address.
        let direct = target.sampler_cut == super::SamplerTransportCut::DirectIsland;
        if !direct
            && (target.write_policy != ParameterWritePolicy::NoteContext
                || !self.sampler_map_resources().uses_selection(map))
        {
            return None;
        }

        Some(crate::sample::prepared::SamplerContext::cut(map))
    }
}

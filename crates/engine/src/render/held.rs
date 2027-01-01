//! Dials in the hand. The owner of the renderer calls this between two quanta, and nothing is
//! allocated.
use super::PreparedRenderer;
use crate::{
    ir::{NodeId, ParameterId},
    node::driven,
    quantities::ParameterValue,
};

impl PreparedRenderer {
    /// Plays on with a dial in the hand at `value`, over what a lane writes and under what
    /// modulates it. `None` lets the dial go, and so does [`Self::adopt_settings`]. Returns
    /// whether the plan has the setting.
    ///
    /// `parameter` is one of [`driven::fields`].
    pub(crate) fn hold_setting(
        &mut self,
        node: NodeId,
        parameter: ParameterId,
        value: Option<ParameterValue>,
    ) -> bool {
        let (Some(control), Some(step)) = (driven::control_of(parameter), self.plan.step_of(node))
        else {
            return false;
        };
        let record = step.prepared().index();
        let (Some(stored), Some(held)) = (
            self.plan.prepared_nodes().get(record),
            self.held.get_mut(record),
        ) else {
            return false;
        };
        if let Some(slot) = self.plan.resolve_parameter(node, parameter) {
            let target = self.plan.parameter_targets().get(slot.index());
            let voices = target.map_or(0, |target| target.instances.get() as usize);
            let rows = self.parameter_slots.iter_mut().skip(slot.index());
            for row in rows.take(voices) {
                row.hold(value);
            }
            return true;
        }
        let Some(value) = value.or_else(|| driven::hot::base(stored, control)) else {
            return false;
        };
        let base = self.plan.sample_rate();
        let rate = step.processing_rate.effective(base).unwrap_or(base);
        let from = held.as_ref().unwrap_or(stored);
        if let Some(moved) = driven::hot::record(from, rate, core::iter::once((control, value))) {
            *held = Some(moved);
        }
        true
    }
}

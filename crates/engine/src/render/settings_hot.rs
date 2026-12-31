//! The exchange of settings between two quanta.
use super::PreparedRenderer;
use crate::{
    plan::ControlRate,
    settings::{SettingsUpdate, StaleSettings},
};

impl PreparedRenderer {
    pub(crate) fn plays(&self, update: &SettingsUpdate) -> bool {
        update.replaces(&self.plan)
    }

    /// Play on with the values of `update`. Nothing is allocated, and the plan left behind
    /// is not freed here, because `update` takes it.
    pub(crate) fn adopt_settings(
        &mut self,
        update: &mut SettingsUpdate,
    ) -> Result<(), StaleSettings> {
        if !self.plays(update) {
            return Err(StaleSettings);
        }
        core::mem::swap(&mut self.plan, &mut update.exchanged);
        // Every slot, because a held value can also hide a setting that did not change.
        let targets = self.plan.parameter_targets().iter();
        for (row, (target, slot)) in targets.zip(self.parameter_slots.iter_mut()).enumerate() {
            if target.rate != ControlRate::Quantum {
                continue;
            }
            slot.set_base(target.base);
            if let Some(values) = self.script_values.get_mut(row) {
                values.base = slot.base();
                values.automated = slot.automated();
            }
        }
        for record in update.states.iter().copied() {
            if let Some(state) = self.node_states.get_mut(record) {
                state.settings_changed();
            }
        }
        Ok(())
    }
}

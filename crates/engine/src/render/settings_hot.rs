//! The exchange of settings between two quanta.
use super::PreparedRenderer;
use crate::settings::{SettingsUpdate, StaleSettings};

impl PreparedRenderer {
    /// Play on with the values of `update`. Nothing is allocated, and the plan left behind
    /// is not freed here, because `update` takes it.
    pub(crate) fn adopt_settings(
        &mut self,
        update: &mut SettingsUpdate,
    ) -> Result<(), StaleSettings> {
        if !update.replaces(&self.plan) {
            return Err(StaleSettings);
        }
        core::mem::swap(&mut self.plan, &mut update.exchanged);
        for row in update.rows.iter().copied() {
            let Some(target) = self.plan.parameter_targets().get(row) else {
                continue;
            };
            if let Some(slot) = self.parameter_slots.get_mut(row) {
                slot.set_base(target.base);
                if let Some(values) = self.script_values.get_mut(row) {
                    values.base = slot.base();
                    values.automated = slot.automated();
                }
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

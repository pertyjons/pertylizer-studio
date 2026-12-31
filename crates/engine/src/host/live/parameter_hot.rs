//! Fixed-slot parameter publication, separate from performance ingress.
use super::{LiveInputError, LiveInputStream, UpdateStatus, UpdateVersion};
use crate::{plan::ParameterSlot, quantities::ParameterValue};

impl LiveInputStream {
    /// Returns the superseded pending version, if any. Versions never reset in a plan.
    pub fn update_parameter(
        &mut self,
        slot: ParameterSlot,
        version: UpdateVersion,
        value: ParameterValue,
    ) -> Result<Option<UpdateVersion>, LiveInputError> {
        if self.closed {
            return Err(LiveInputError::Closed);
        }
        let index = self
            .parameter_indices
            .get(slot.index())
            .copied()
            .flatten()
            .ok_or(LiveInputError::Identity)?;
        let cell = self
            .parameters
            .get_mut(index)
            .ok_or(LiveInputError::Identity)?;
        if cell.slot != slot {
            return Err(LiveInputError::Identity);
        }
        if cell.version.is_some_and(|prior| version <= prior) {
            return Err(LiveInputError::Identity);
        }
        if !cell.unit.admits(value) {
            return Err(LiveInputError::Configuration);
        }
        let replaced = cell.pending.map(|(version, _)| version);
        cell.pending = Some((version, value));
        cell.version = Some(version);
        Ok(replaced)
    }
    pub(super) fn cancel_pending_parameters(&mut self) {
        for cell in &mut self.parameters {
            if let Some((version, _)) = cell.pending.take() {
                cell.cancelled = Some(version);
            }
        }
    }
    pub(super) fn cancel_parameters(&mut self) {
        self.cancel_pending_parameters();
        for cell in &mut self.parameters {
            if let Some(version) = cell.staged.take() {
                cell.cancelled = Some(version);
            }
        }
    }
    pub fn parameter_status(&self, slot: ParameterSlot) -> Option<UpdateStatus> {
        let index = self
            .parameter_indices
            .get(slot.index())
            .copied()
            .flatten()?;
        let cell = self.parameters.get(index)?;
        if cell.slot != slot {
            return None;
        }
        let latest = cell.version?;
        Some(if cell.cancelled == Some(latest) {
            UpdateStatus::Cancelled(latest)
        } else if cell.applied == Some(latest) {
            UpdateStatus::Applied(latest)
        } else {
            UpdateStatus::Pending(latest)
        })
    }
    pub fn applied_parameter(&self, slot: ParameterSlot) -> Option<UpdateVersion> {
        let index = self
            .parameter_indices
            .get(slot.index())
            .copied()
            .flatten()?;
        let cell = self.parameters.get(index)?;
        if cell.slot != slot {
            return None;
        }
        cell.applied
    }
}

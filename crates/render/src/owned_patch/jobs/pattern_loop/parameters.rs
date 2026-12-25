//! Live parameter values.
use super::*;

pub(super) fn next_param_version(
    current: Option<UpdateVersion>,
) -> Result<UpdateVersion, JobError> {
    let next = current
        .map_or(0, UpdateVersion::as_u64)
        .checked_add(1)
        .ok_or(JobError::Limit("pattern loop parameter version"))?;
    UpdateVersion::new(next).map_err(rendering)
}

impl PatternLoopPlayback {
    fn active_params(&self) -> &LiveParameterTable {
        match &self.pending_replacement {
            Some(pending) if pending.fading => &pending.params,
            _ => &self.params,
        }
    }

    pub fn live_targets(&self) -> impl Iterator<Item = &LiveParameterTarget> {
        self.active_params().targets()
    }

    pub fn parameter_warning(&self) -> Option<&str> {
        match &self.pending_replacement {
            Some(pending) if pending.fading => pending.param_warning.as_deref(),
            _ => self.param_warning.as_deref(),
        }
    }

    pub fn set_parameter(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError> {
        if let Some(pending) = self.pending_replacement.as_mut() {
            if pending.fading {
                let (slots, param_value) = pending.params.validate_value(target, value)?;
                let version = next_param_version(self.version)?;
                for &slot in slots {
                    let _superseded = pending
                        .stream
                        .update_parameter(slot, version, param_value)
                        .map_err(rendering)?;
                }
                self.version = Some(version);
                pending.active_overrides.insert(target.clone(), param_value);
                return Ok(version);
            }
            let (incumbent_slots, incumbent_value) = self.params.validate_value(target, value)?;
            let next_validated = if pending.params.entry(target).is_some() {
                Some(pending.params.validate_value(target, value)?)
            } else {
                None
            };
            let version = next_param_version(self.version)?;
            for &slot in incumbent_slots {
                let _superseded = self
                    .stream
                    .update_parameter(slot, version, incumbent_value)
                    .map_err(rendering)?;
            }
            // Advance monotonic version immediately once incumbent accepts the update so a
            // failure on the successor can never cause version reuse.
            self.version = Some(version);
            self.active_overrides
                .insert(target.clone(), incumbent_value);
            if let Some((next_slots, next_value)) = next_validated {
                for &slot in next_slots {
                    let _superseded = pending
                        .stream
                        .update_parameter(slot, version, next_value)
                        .map_err(rendering)?;
                }
                pending.active_overrides.insert(target.clone(), next_value);
            }
            return Ok(version);
        }

        let (slots, param_value) = self.params.validate_value(target, value)?;
        let version = next_param_version(self.version)?;
        for &slot in slots {
            let _superseded = self
                .stream
                .update_parameter(slot, version, param_value)
                .map_err(rendering)?;
        }
        self.version = Some(version);
        self.active_overrides.insert(target.clone(), param_value);
        Ok(version)
    }

    pub fn applied_parameter(&self, target: &LiveParameterTarget) -> Option<UpdateVersion> {
        let (table, stream) = match &self.pending_replacement {
            Some(pending) if pending.fading => (&pending.params, &pending.stream),
            _ => (&self.params, &self.stream),
        };
        let entry = table.entry(target)?;
        let mut earliest: Option<UpdateVersion> = None;
        for &slot in &entry.slots {
            let applied = stream.applied_parameter(slot)?;
            earliest = Some(match earliest {
                Some(current) => current.min(applied),
                None => applied,
            });
        }
        earliest
    }
}

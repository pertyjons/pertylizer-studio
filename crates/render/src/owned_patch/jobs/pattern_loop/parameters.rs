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
    pub fn live_targets(&self) -> impl Iterator<Item = &LiveParameterTarget> {
        self.params.targets()
    }

    pub fn parameter_warning(&self) -> Option<&str> {
        self.param_warning.as_deref()
    }

    pub fn set_parameter(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError> {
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
        let entry = self.params.entry(target)?;
        let mut earliest: Option<UpdateVersion> = None;
        for &slot in &entry.slots {
            let applied = self.stream.applied_parameter(slot)?;
            earliest = Some(match earliest {
                Some(current) => current.min(applied),
                None => applied,
            });
        }
        earliest
    }
}

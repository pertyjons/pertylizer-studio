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
        dial: Dial,
    ) -> Result<UpdateVersion, JobError> {
        let version = next_param_version(self.version)?;
        (self.params).write(&mut self.stream, target, value, dial, version)?;
        if let Some(entry) = self.params.entry(target) {
            self.automation
                .hold(&entry.slots, matches!(dial, Dial::Held));
        }
        self.version = Some(version);
        Ok(version)
    }

    pub fn applied_parameter(&self, target: &LiveParameterTarget) -> Option<UpdateVersion> {
        self.params.applied(&self.stream, target)
    }
}

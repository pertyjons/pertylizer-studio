//! Live parameters and filter cutoff.
use super::*;

/// Which filter controls to resolve before the first input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutoffControls {
    /// Render without a live parameter lane.
    Disabled,
    /// Play even if some or all filter controls are unavailable.
    Available,
    /// Fail preparation unless this exact filter is controllable.
    Required(NodeId),
}

impl Audition {
    /// Authored IDs only. Resolved slots stay private to their compiled plan.
    pub fn cutoff_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.params
            .targets()
            .filter_map(LiveParameterTarget::cutoff_node)
    }

    pub fn cutoff_warning(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    /// All live-controllable quantum-rate parameter targets resolved on this preview plan.
    pub fn live_targets(&self) -> impl Iterator<Item = &LiveParameterTarget> {
        self.params.targets()
    }

    pub fn has_live_target(&self, target: &LiveParameterTarget) -> bool {
        self.params.entry(target).is_some()
    }

    /// Publish any resolved quantum-rate parameter without recompiling the patch.
    pub fn set_parameter(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError> {
        let (slots, param_value) = self.params.validate_value(target, value)?;
        let next = self
            .version
            .map_or(0, UpdateVersion::as_u64)
            .checked_add(1)
            .ok_or(JobError::Limit("preview parameter version"))?;
        let version = UpdateVersion::new(next).map_err(rendering)?;
        for &slot in slots {
            let _superseded = self
                .stream
                .update_parameter(slot, version, param_value)
                .map_err(rendering)?;
        }
        self.version = Some(version);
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

    /// Publish at the next control quantum without recompiling the patch.
    pub fn set_cutoff(
        &mut self,
        node: NodeId,
        frequency: Frequency,
    ) -> Result<UpdateVersion, JobError> {
        let target = LiveParameterTarget::filter_cutoff(node);
        if self.params.entry(&target).is_none() {
            return Err(JobError::Execution {
                stage: JobStage::Rendering,
                message: format!("Live cutoff unavailable for filter {}", node.as_u64()),
            });
        }
        let value = ParameterValue::new(frequency.as_hertz().as_f32()).map_err(rendering)?;
        self.set_parameter(&target, value)
    }

    pub fn applied_cutoff(&self, node: NodeId) -> Option<UpdateVersion> {
        self.applied_parameter(&LiveParameterTarget::filter_cutoff(node))
    }
}

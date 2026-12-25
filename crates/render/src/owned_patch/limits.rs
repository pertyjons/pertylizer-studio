//! Mix policy and compiler limits.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixPolicy {
    FloatHeadroom,
    V1Saturation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourcePassCount(usize);

impl SourcePassCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NativeLimits {
    pub passes: SourcePassCount,
    pub graph_nodes: NodeCount,
    pub graph_edges: EdgeCount,
    pub source: NoteTransformLimits,
    pub clock: NoteClockSegmentCount,
    pub projection: ProjectionLimits,
    pub notes: ExactNoteBuildLimits,
    pub pcm: PreparedBytes,
    pub pcm_profile: perty_project::assets::PcmPreparationProfile,
}

pub(super) fn check_pcm_profile(host: HostProfile, limits: &NativeLimits) -> Result<()> {
    if sampler_core_bridge::preparation_profile(host)? != limits.pcm_profile {
        return Err(
            sampler_core_bridge::BridgeError::Unsupported("compiler PCM profile mismatch").into(),
        );
    }
    Ok(())
}

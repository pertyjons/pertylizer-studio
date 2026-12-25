//! Status and reports returned to subscribers.
use super::*;

/// Failure returned when configuring or updating a [`LiveObservationHub`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ObservationHubError {
    /// Requested authored target does not exist in the current compiled plan's [`ObservationMap`].
    #[error("observation target is unavailable in the active plan: {0:?}")]
    TargetUnavailable(ObservationTarget),
    /// Requested authored target is already subscribed on this hub.
    #[error("observation target is already subscribed: {0:?}")]
    AlreadySubscribed(ObservationTarget),
    /// Supplied [`ObservationMap`] or [`TelemetryConsumer`] does not match the supplied [`CompiledPlan`].
    #[error("observation plan mismatch: expected {expected}, actual {actual}")]
    PlanMismatch { expected: PlanId, actual: PlanId },
    /// Transport ring frame count cannot be represented as a stereo scratch buffer in memory.
    #[error("telemetry ring size {frames:?} is not representable as a scratch buffer")]
    RingUnrepresentable { frames: FrameCount },
    /// Underlying lock-free telemetry transport refused the subscription.
    #[error(transparent)]
    Telemetry(#[from] TelemetryRefused),
    /// Invalid off-thread level meter configuration.
    #[error(transparent)]
    Analysis(#[from] AnalysisError),
}

/// Cumulative transport status and loss accounting for one subscribed [`ObservationTarget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TargetTelemetryStatus {
    pub plan: PlanId,
    pub generation: ObservationGeneration,
    pub metadata: TapMetadata,
    pub decimation: Decimation,
    pub ended: bool,
    pub frames_read: FrameCount,
    pub dropped_frames: FrameCount,
    pub behind_frames: FrameCount,
}

/// Point-in-time stereo level reading and telemetry status for one [`ObservationTarget`].
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct TargetMeterSnapshot {
    pub target: ObservationTarget,
    pub reading: LevelReading,
    pub status: TargetTelemetryStatus,
}

/// Outcome of subscribing to all mixer track, return, and master buses in an [`ObservationMap`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
pub struct MixerSubscriptionReport {
    pub subscribed: Vec<ObservationTarget>,
    pub skipped_capacity: Vec<ObservationTarget>,
}

/// Outcome of reconciling a [`LiveObservationHub`] after a running structural plan replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PlanSyncReport {
    pub plan: PlanId,
    pub retained: Vec<ObservationTarget>,
    pub ended: Vec<ObservationTarget>,
    pub subscribed: Vec<ObservationTarget>,
    pub skipped_capacity: Vec<ObservationTarget>,
}

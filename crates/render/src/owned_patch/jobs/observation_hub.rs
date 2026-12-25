//! Off-thread multi-target live observation and mixer metering hub (`ADR-0027`, `HOST-INV-019`).
//!
//! Wraps a lock-free [`TelemetryConsumer`] together with an [`ObservationMap`] so callers
//! (Mixer per-track/return/master meters, Analyze views, or headless telemetry tools) can
//! subscribe by stable authored [`ObservationTarget`] rather than compiled [`TapSlot`] indices.
//!
//! Key guarantees:
//! - **Tap-slot deduplication:** Multiple targets aliased to the same compiled [`TapSlot`]
//!   (e.g. two instrument tracks bound to one instrument channel) share a single underlying
//!   [`TelemetryHandle`] so transport slots are never wasted and every alias receives the
//!   exact same rendered frames.
//! - **Transactional plan-swap reconciliation (`sync_plan`):** Verifies the transport has
//!   handed off to `new_plan`, preserves surviving tap handles across structural live
//!   replacements, deduplicates any merged tap slots without leaking handles, reports ended
//!   and capacity-skipped targets distinctly, and can subscribe newly added mixer buses.
//! - **Explicit loss accounting (`HOST-INV-019`):** Accumulates every dropped frame reported
//!   by [`TelemetryRead::dropped`] per target alongside latest backlog (`behind_frames`).
//! - **Zero audio impact (`P05-R002`):** Runs strictly off the audio thread and never mutates
//!   project documents or rendered audio samples.
mod meters;
mod report;
mod subscribe;
mod sync;
pub use report::{
    MixerSubscriptionReport, ObservationHubError, PlanSyncReport, TargetMeterSnapshot,
    TargetTelemetryStatus,
};

use super::observation::{ObservationMap, ObservationTarget};
use crate::analysis::{AnalysisError, LevelMeterAnalyzer, LevelMeterConfig, LevelReading};
use perty_engine::{
    observe::{
        Decimation, ObservationGeneration, TapMetadata, TelemetryConsumer, TelemetryHandle,
        TelemetryRead, TelemetryRefused,
    },
    plan::{CompiledPlan, PlanId, TapSlot},
    quantities::ChannelLayout,
    time::FrameCount,
};
use std::collections::BTreeMap;
use thiserror::Error;

/// Canonical `Ord` wrapper around [`TapSlot`] so slot maps stay strictly typed by `(plan, index)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TapSlotKey(TapSlot);

impl TapSlotKey {
    const fn slot(self) -> TapSlot {
        self.0
    }
}

impl Ord for TapSlotKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.0.plan().as_u64(), self.0.index()).cmp(&(other.0.plan().as_u64(), other.0.index()))
    }
}

impl PartialOrd for TapSlotKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

struct SharedSlotHandle {
    handle: TelemetryHandle,
    decimation: Decimation,
    ref_count: usize,
}

struct TargetEntry {
    slot: Option<TapSlot>,
    meter: LevelMeterAnalyzer,
    status: TargetTelemetryStatus,
}

/// Off-thread multi-target telemetry consumer and per-track/bus stereo meter bank.
#[must_use]
pub struct LiveObservationHub {
    consumer: TelemetryConsumer,
    plan_id: PlanId,
    map: ObservationMap,
    meter_config: LevelMeterConfig,
    /// One shared `TelemetryHandle` per distinct compiled `TapSlot` in the active plan.
    slot_handles: BTreeMap<TapSlotKey, SharedSlotHandle>,
    /// Per-authored-target meter and loss state in canonical key order.
    targets: BTreeMap<ObservationTarget, TargetEntry>,
    /// Preallocated interleaved read scratch (`ring_frames * 2`), reused across every poll.
    scratch: Vec<f32>,
}

impl LiveObservationHub {
    /// Construct a hub bound to `consumer`, `plan`, and `map` using `meter_config` for all
    /// subscribed target meters.
    pub fn new(
        consumer: TelemetryConsumer,
        plan: &CompiledPlan,
        map: ObservationMap,
        meter_config: LevelMeterConfig,
    ) -> Result<Self, ObservationHubError> {
        if map.plan_id() != plan.id() {
            return Err(ObservationHubError::PlanMismatch {
                expected: plan.id(),
                actual: map.plan_id(),
            });
        }
        let consumer_plan = consumer.active_plan();
        if consumer_plan != plan.id() {
            return Err(ObservationHubError::PlanMismatch {
                expected: plan.id(),
                actual: consumer_plan,
            });
        }
        // Validate meter config up front so later subscriptions cannot fail unexpectedly.
        let _ = LevelMeterAnalyzer::new(meter_config)?;
        let ring_frames_fc = consumer.ring_frames();
        let ring_frames = ring_frames_fc
            .as_usize()
            .filter(|&frames| frames > 0)
            .ok_or(ObservationHubError::RingUnrepresentable {
                frames: ring_frames_fc,
            })?;
        let scratch_len =
            ring_frames
                .checked_mul(2)
                .ok_or(ObservationHubError::RingUnrepresentable {
                    frames: ring_frames_fc,
                })?;
        Ok(Self {
            consumer,
            plan_id: plan.id(),
            map,
            meter_config,
            slot_handles: BTreeMap::new(),
            targets: BTreeMap::new(),
            scratch: vec![0.0_f32; scratch_len],
        })
    }

    pub const fn active_plan(&self) -> PlanId {
        self.plan_id
    }

    pub fn observation_map(&self) -> &ObservationMap {
        &self.map
    }

    /// Number of occupied lock-free transport slots (deduplicated across aliased targets).
    pub fn active_slot_count(&self) -> usize {
        self.consumer.active_count()
    }

    pub fn slot_capacity(&self) -> usize {
        self.consumer.slot_capacity()
    }

    pub fn subscribed_targets(&self) -> impl Iterator<Item = &ObservationTarget> {
        self.targets.keys()
    }
}

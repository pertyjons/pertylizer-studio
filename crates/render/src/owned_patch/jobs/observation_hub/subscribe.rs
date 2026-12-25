//! Adds and removes observed targets.
use super::*;

impl LiveObservationHub {
    /// Subscribe to a single authored [`ObservationTarget`] on `plan` with `decimation`.
    ///
    /// If another subscribed target already owns the same compiled [`TapSlot`], this target
    /// shares that underlying transport handle without consuming an extra slot.
    pub fn subscribe(
        &mut self,
        plan: &CompiledPlan,
        target: ObservationTarget,
        decimation: Decimation,
    ) -> Result<(), ObservationHubError> {
        if plan.id() != self.plan_id {
            return Err(ObservationHubError::PlanMismatch {
                expected: self.plan_id,
                actual: plan.id(),
            });
        }
        if self.targets.contains_key(&target) {
            return Err(ObservationHubError::AlreadySubscribed(target));
        }
        let slot = self
            .map
            .resolve(&target)
            .ok_or_else(|| ObservationHubError::TargetUnavailable(target.clone()))?;
        let metadata = self
            .map
            .metadata(&target)
            .ok_or_else(|| ObservationHubError::TargetUnavailable(target.clone()))?;
        let meter = LevelMeterAnalyzer::new(self.meter_config)?;

        let slot_key = TapSlotKey(slot);
        if let Some(shared) = self.slot_handles.get_mut(&slot_key) {
            shared.ref_count += 1;
        } else {
            let handle = self.consumer.subscribe(plan, slot, decimation)?;
            self.slot_handles.insert(
                slot_key,
                SharedSlotHandle {
                    handle,
                    decimation,
                    ref_count: 1,
                },
            );
        }

        let effective_decimation = self
            .slot_handles
            .get(&slot_key)
            .map_or(decimation, |s| s.decimation);
        let status = TargetTelemetryStatus {
            plan: self.plan_id,
            generation: self.consumer.generation(),
            metadata,
            decimation: effective_decimation,
            ended: false,
            frames_read: FrameCount::ZERO,
            dropped_frames: FrameCount::ZERO,
            behind_frames: FrameCount::ZERO,
        };
        self.targets.insert(
            target,
            TargetEntry {
                slot: Some(slot),
                meter,
                status,
            },
        );
        Ok(())
    }

    /// Unsubscribe `target`, releasing its underlying transport slot once no aliased target
    /// still references it.
    pub fn unsubscribe(&mut self, target: &ObservationTarget) -> bool {
        let Some(entry) = self.targets.remove(target) else {
            return false;
        };
        if let Some(slot) = entry.slot {
            self.release_slot_ref(TapSlotKey(slot));
        }
        true
    }

    /// Subscribe to every mixer bus target present in the active [`ObservationMap`]:
    /// all `TrackChannel`s, `ReturnBus`es, and `MasterBus` (in canonical order).
    ///
    /// Targets that cannot fit in the remaining transport slot capacity are reported in
    /// [`MixerSubscriptionReport::skipped_capacity`] instead of failing already-subscribed buses.
    pub fn subscribe_mixer_buses(
        &mut self,
        plan: &CompiledPlan,
        decimation: Decimation,
    ) -> Result<MixerSubscriptionReport, ObservationHubError> {
        if plan.id() != self.plan_id {
            return Err(ObservationHubError::PlanMismatch {
                expected: self.plan_id,
                actual: plan.id(),
            });
        }
        let candidates: Vec<ObservationTarget> = self
            .map
            .targets()
            .filter(|&(target, _)| {
                matches!(
                    target,
                    ObservationTarget::TrackChannel { .. }
                        | ObservationTarget::ReturnBus { .. }
                        | ObservationTarget::MasterBus { .. }
                )
            })
            .map(|(target, _)| target.clone())
            .collect();

        let mut report = MixerSubscriptionReport::default();
        for target in candidates {
            if self.targets.contains_key(&target) {
                continue;
            }
            match self.subscribe(plan, target.clone(), decimation) {
                Ok(()) => report.subscribed.push(target),
                Err(ObservationHubError::Telemetry(TelemetryRefused::PoolFull { .. })) => {
                    report.skipped_capacity.push(target);
                }
                Err(err) => return Err(err),
            }
        }
        Ok(report)
    }

    fn release_slot_ref(&mut self, slot_key: TapSlotKey) {
        if let Some(shared) = self.slot_handles.get_mut(&slot_key) {
            shared.ref_count = shared.ref_count.saturating_sub(1);
            if shared.ref_count == 0
                && let Some(removed) = self.slot_handles.remove(&slot_key)
            {
                // Returning `false` only occurs if already retired/unsubscribed; safe on release.
                let _already_retired_or_freed = self.consumer.unsubscribe(removed.handle);
            }
        }
    }
}

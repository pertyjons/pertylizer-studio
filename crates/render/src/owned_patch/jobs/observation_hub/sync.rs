//! Moves subscriptions to a new plan.
use super::*;

impl LiveObservationHub {
    /// Reconcile subscribed targets after a structural live plan replacement
    /// (`ArrangementPlayback::replace_running` or `PatternLoopPlayback::replace_running`).
    ///
    /// Verifies that `new_map` and the underlying [`TelemetryConsumer`] both match `new_plan`
    /// before mutating any state. Surviving tap handles stay attached across the transport's
    /// atomic `ObservationMap::remap_slot` handoff, duplicate remappings are deduplicated
    /// cleanly, removed targets are marked `ended = true`, and capacity-skipped targets are
    /// reported strictly in `skipped_capacity` (never duplicated in `ended`).
    pub fn sync_plan(
        &mut self,
        new_plan: &CompiledPlan,
        new_map: ObservationMap,
        subscribe_new_mixer_buses: Option<Decimation>,
    ) -> Result<PlanSyncReport, ObservationHubError> {
        if new_map.plan_id() != new_plan.id() {
            return Err(ObservationHubError::PlanMismatch {
                expected: new_plan.id(),
                actual: new_map.plan_id(),
            });
        }
        let consumer_plan = self.consumer.active_plan();
        if consumer_plan != new_plan.id() {
            return Err(ObservationHubError::PlanMismatch {
                expected: new_plan.id(),
                actual: consumer_plan,
            });
        }

        // Remap surviving handles according to `ObservationMap::remap_slot` and collect
        // unmapped or collapsed duplicate handles for clean pool release.
        let mut remapped_handles: BTreeMap<TapSlotKey, SharedSlotHandle> = BTreeMap::new();
        let mut stale_handles: Vec<TelemetryHandle> = Vec::new();
        let old_handles = std::mem::take(&mut self.slot_handles);
        for (old_key, shared) in old_handles {
            if let Some(dest) = self.map.remap_slot(old_key.slot(), &new_map) {
                let dest_key = TapSlotKey(dest);
                if let std::collections::btree_map::Entry::Vacant(slot) =
                    remapped_handles.entry(dest_key)
                {
                    slot.insert(SharedSlotHandle {
                        handle: shared.handle,
                        decimation: shared.decimation,
                        ref_count: 0,
                    });
                } else {
                    // Two old slots collapsed onto one destination slot: keep the first handle
                    // and retire the duplicate so no consumer pool slot leaks.
                    stale_handles.push(shared.handle);
                }
            } else {
                stale_handles.push(shared.handle);
            }
        }
        // Release slots that did not survive handoff; `unsubscribe` returning `false` means
        // the transport already retired that slot, which is harmless during cleanup.
        for handle in stale_handles {
            let _already_retired_or_freed = self.consumer.unsubscribe(handle);
        }

        self.map = new_map;
        self.plan_id = new_plan.id();

        let mut retained = Vec::new();
        let mut ended = Vec::new();
        let mut needs_fresh_subscribe: Vec<(ObservationTarget, TapSlot, Decimation)> = Vec::new();

        for (target, entry) in &mut self.targets {
            if let Some(next_slot) = self.map.resolve(target) {
                let next_key = TapSlotKey(next_slot);
                if let Some(shared) = remapped_handles.get_mut(&next_key) {
                    shared.ref_count += 1;
                    entry.slot = Some(next_slot);
                    entry.status.plan = self.plan_id;
                    entry.status.generation = self.consumer.generation();
                    if let Some(meta) = self.map.metadata(target) {
                        entry.status.metadata = meta;
                    }
                    entry.status.ended = false;
                    retained.push(target.clone());
                } else {
                    // Target exists in `new_map` on a slot not carried by handoff (e.g. a
                    // TrackChannel rebound to a different instrument); subscribe it freshly below.
                    let dec = entry.status.decimation;
                    entry.slot = None;
                    needs_fresh_subscribe.push((target.clone(), next_slot, dec));
                }
            } else {
                entry.slot = None;
                entry.status.plan = self.plan_id;
                entry.status.generation = self.consumer.generation();
                entry.status.ended = true;
                ended.push(target.clone());
            }
        }

        // Prune any remapped handle whose ref_count stayed zero (all targets unmapped from it).
        remapped_handles.retain(|_, shared| {
            if shared.ref_count == 0 {
                // Returning `false` only occurs if already unsubscribed; safe during pruning.
                let _already_retired_or_freed = self.consumer.unsubscribe(shared.handle);
                false
            } else {
                true
            }
        });
        self.slot_handles = remapped_handles;

        let mut skipped_capacity = Vec::new();
        for (target, next_slot, decimation) in needs_fresh_subscribe {
            let next_key = TapSlotKey(next_slot);
            let attached = if let Some(shared) = self.slot_handles.get_mut(&next_key) {
                shared.ref_count += 1;
                true
            } else {
                match self.consumer.subscribe(new_plan, next_slot, decimation) {
                    Ok(handle) => {
                        self.slot_handles.insert(
                            next_key,
                            SharedSlotHandle {
                                handle,
                                decimation,
                                ref_count: 1,
                            },
                        );
                        true
                    }
                    Err(TelemetryRefused::PoolFull { .. }) => {
                        skipped_capacity.push(target.clone());
                        false
                    }
                    Err(err) => return Err(ObservationHubError::Telemetry(err)),
                }
            };
            if let Some(entry) = self.targets.get_mut(&target) {
                entry.status.plan = self.plan_id;
                entry.status.generation = self.consumer.generation();
                if attached {
                    entry.slot = Some(next_slot);
                    if let Some(meta) = self.map.metadata(&target) {
                        entry.status.metadata = meta;
                    }
                    entry.status.ended = false;
                    retained.push(target);
                } else {
                    // Reported exclusively in `skipped_capacity` (not `ended`) because the
                    // target still exists in `new_map` but could not obtain a pool slot.
                    entry.slot = None;
                    entry.status.ended = true;
                }
            }
        }

        let mut subscribed = Vec::new();
        if let Some(decimation) = subscribe_new_mixer_buses {
            let mixer_report = self.subscribe_mixer_buses(new_plan, decimation)?;
            subscribed.extend(mixer_report.subscribed);
            skipped_capacity.extend(mixer_report.skipped_capacity);
        }

        Ok(PlanSyncReport {
            plan: self.plan_id,
            retained,
            ended,
            subscribed,
            skipped_capacity,
        })
    }
}

//! How far rendering runs ahead of the device.
use super::*;

/// Adaptive render-ahead controller separating fast startup preload from steady-state
/// headroom. Bounded strictly within `[startup_target, max_target]` where
/// `max_target <= CAPACITY - BLOCK_FRAMES` so a single published block never overflows.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::playback) struct RenderAheadPolicy {
    pub(super) period: FrameCount,
    pub(super) startup_target: FrameCount,
    pub(super) steady_target: FrameCount,
    pub(super) max_target: FrameCount,
    pub(super) low_water_events: EventCount,
    pub(super) healthy_streak: u32,
    pub(super) last_missing: FrameCount,
}

impl RenderAheadPolicy {
    pub(super) fn for_period(period: FrameCount) -> Result<Self, JobError> {
        let startup_target = preload(period)?;
        let cap = FrameCount::new(CAPACITY.as_u64().saturating_sub(BLOCK_FRAMES.as_u64()));
        let desired_max = FrameCount::new(
            period
                .as_u64()
                .saturating_mul(MAX_AHEAD_PERIODS)
                .max(startup_target.as_u64()),
        );
        let max_target = desired_max.min(cap).max(startup_target);
        Ok(Self {
            period,
            startup_target,
            steady_target: startup_target,
            max_target,
            low_water_events: EventCount::NONE,
            healthy_streak: 0,
            last_missing: FrameCount::ZERO,
        })
    }

    pub(super) const fn startup_target(self) -> FrameCount {
        self.startup_target
    }

    pub(super) const fn steady_target(self) -> FrameCount {
        self.steady_target
    }

    #[cfg(test)]
    pub(super) const fn low_water_events(self) -> EventCount {
        self.low_water_events
    }

    pub(super) fn observe_block(
        &mut self,
        playing: bool,
        render_elapsed: Duration,
        block_period: Duration,
        queued_before_publish: FrameCount,
        total_missing: FrameCount,
    ) {
        let underran = total_missing > self.last_missing;
        self.last_missing = total_missing;
        let low_water = playing && queued_before_publish < self.period;
        let budget_ns = block_period.as_nanos();
        let elapsed_ns = render_elapsed.as_nanos();
        let slow_block =
            budget_ns > 0 && elapsed_ns.saturating_mul(10) >= budget_ns.saturating_mul(7);

        if underran || low_water || slow_block {
            if underran || low_water {
                self.low_water_events =
                    EventCount::measured(self.low_water_events.get().saturating_add(1));
            }
            self.healthy_streak = 0;
            let step = if underran {
                BLOCK_FRAMES.as_u64().saturating_mul(2)
            } else {
                BLOCK_FRAMES.as_u64()
            };
            let raised = self
                .steady_target
                .as_u64()
                .saturating_add(step)
                .min(self.max_target.as_u64());
            self.steady_target = FrameCount::new(raised);
            return;
        }

        let comfortable = budget_ns > 0 && elapsed_ns.saturating_mul(2) < budget_ns;
        // Allow up to two nominal periods of callback-size jitter below `steady_target`
        // (while never dropping below one period) so variable-size audio callbacks can
        // recover back to low startup latency once production is sustained and healthy.
        let floor = FrameCount::new(
            self.steady_target
                .as_u64()
                .saturating_sub(self.period.as_u64().saturating_mul(2))
                .max(self.period.as_u64()),
        );
        if playing && comfortable && queued_before_publish >= floor {
            self.healthy_streak = self.healthy_streak.saturating_add(1);
            if self.healthy_streak >= HEALTHY_STEP_DOWN_BLOCKS
                && self.steady_target > self.startup_target
            {
                let lowered = self
                    .steady_target
                    .as_u64()
                    .saturating_sub(BLOCK_FRAMES.as_u64())
                    .max(self.startup_target.as_u64());
                self.steady_target = FrameCount::new(lowered);
                self.healthy_streak = 0;
            }
        } else {
            self.healthy_streak = 0;
        }
    }
}

//! Detects underruns while playing.
use super::*;

/// Periodic underrun and render-budget tracker on the cold arrangement producer thread.
pub(super) struct UnderrunMonitor {
    pub(super) period: Duration,
    pub(super) next_sample: Instant,
    pub(super) last_sample: Instant,
    pub(super) last_missing: FrameCount,
    pub(super) active_underrun: bool,
    pub(super) render_elapsed: Duration,
    pub(super) render_blocks: u32,
}

impl UnderrunMonitor {
    pub(super) fn new(now: Instant, period: Duration) -> Self {
        Self {
            period,
            next_sample: now + UNDERRUN_SAMPLE_INTERVAL,
            last_sample: now,
            last_missing: FrameCount::ZERO,
            active_underrun: false,
            render_elapsed: Duration::ZERO,
            render_blocks: 0,
        }
    }

    pub(super) fn record_render(&mut self, elapsed: Duration) {
        self.render_elapsed += elapsed;
        self.render_blocks = self.render_blocks.saturating_add(1);
    }

    pub(super) fn poll(
        &mut self,
        now: Instant,
        total_missing: FrameCount,
    ) -> Option<UnderrunReport> {
        if now < self.next_sample {
            return None;
        }
        let delta_missing = total_missing
            .as_u64()
            .saturating_sub(self.last_missing.as_u64());
        let elapsed_ns = now.saturating_duration_since(self.last_sample).as_nanos();
        let report = if delta_missing > 0 && elapsed_ns > 0 {
            self.active_underrun = true;
            let missing_per_sec = u128::from(delta_missing)
                .saturating_mul(1_000_000_000)
                .saturating_add(elapsed_ns / 2)
                .checked_div(elapsed_ns)
                .map_or(0, |rate| u64::try_from(rate).unwrap_or(u64::MAX));
            let budget_ns = u128::from(self.render_blocks).saturating_mul(self.period.as_nanos());
            let render_budget = self
                .render_elapsed
                .as_nanos()
                .saturating_mul(10)
                .saturating_add(budget_ns / 2)
                .checked_div(budget_ns)
                .map(|ratio| RenderBudgetTenths::new(u32::try_from(ratio).unwrap_or(u32::MAX)));
            Some(UnderrunReport {
                missing: total_missing,
                active: Some(ActiveUnderrun {
                    missing_per_second: FrameCount::new(missing_per_sec),
                    render_budget,
                }),
            })
        } else if self.active_underrun {
            self.active_underrun = false;
            Some(UnderrunReport {
                missing: total_missing,
                active: None,
            })
        } else {
            None
        };
        self.last_missing = total_missing;
        self.last_sample = now;
        self.render_elapsed = Duration::ZERO;
        self.render_blocks = 0;
        self.next_sample = now + UNDERRUN_SAMPLE_INTERVAL;
        report
    }
}

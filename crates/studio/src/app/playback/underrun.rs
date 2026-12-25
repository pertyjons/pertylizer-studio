//! Render budget and underrun messages.
use super::*;

/// Measured render time relative to the real-time block budget, in tenths of real-time
/// (for example `138` represents `13.8×` the real-time block budget).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(in crate::app) struct RenderBudgetTenths(u32);

impl RenderBudgetTenths {
    pub(in crate::app) const fn new(tenths: u32) -> Self {
        Self(tenths)
    }

    pub(in crate::app) const fn whole(self) -> u32 {
        self.0 / 10
    }

    pub(in crate::app) const fn tenths(self) -> u32 {
        self.0 % 10
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct ActiveUnderrun {
    pub missing_per_second: FrameCount,
    pub render_budget: Option<RenderBudgetTenths>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct UnderrunReport {
    pub missing: FrameCount,
    pub active: Option<ActiveUnderrun>,
}

pub(super) fn format_underrun(report: UnderrunReport) -> String {
    match report.active {
        Some(ActiveUnderrun {
            missing_per_second,
            render_budget: Some(budget),
        }) => format!(
            "Audio underrun · Rendering at {}.{}× budget · {} missing frames/s ({} total)",
            budget.whole(),
            budget.tenths(),
            missing_per_second.as_u64(),
            report.missing.as_u64(),
        ),
        Some(ActiveUnderrun {
            missing_per_second,
            render_budget: None,
        }) => format!(
            "Audio underrun · {} missing frames/s ({} total)",
            missing_per_second.as_u64(),
            report.missing.as_u64(),
        ),
        None => format!(
            "Audio underrun · {} missing frames",
            report.missing.as_u64()
        ),
    }
}

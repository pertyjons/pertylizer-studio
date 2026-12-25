//! Time axis.
use super::*;

/// Time axis display unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub enum TimeUnit {
    Seconds,
    Milliseconds,
    Samples,
    Beats,
}

/// Linear time axis supporting seconds, milliseconds, samples, or beats.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct TimeScale {
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) unit: TimeUnit,
}

impl TimeScale {
    /// Construct a time scale spanning `[start, end]` in `unit`.
    pub fn new(start: f64, end: f64, unit: TimeUnit) -> Result<Self, VizError> {
        if !start.is_finite() || !end.is_finite() || start >= end {
            return Err(VizError::InvalidBounds {
                field: "time_scale",
            });
        }
        Ok(Self { start, end, unit })
    }

    pub const fn start(self) -> f64 {
        self.start
    }

    pub const fn end(self) -> f64 {
        self.end
    }

    pub const fn unit(self) -> TimeUnit {
        self.unit
    }

    /// Map time value to normalized `[0.0, 1.0]`.
    #[must_use]
    pub fn time_to_norm(self, value: f64) -> f32 {
        if !value.is_finite() {
            return 0.0;
        }
        ((value - self.start) / (self.end - self.start)).clamp(0.0, 1.0) as f32
    }

    /// Map normalized `[0.0, 1.0]` back to domain time units.
    #[must_use]
    pub fn norm_to_time(self, norm: f32) -> f64 {
        let n = f64::from(norm.clamp(0.0, 1.0));
        self.start + n * (self.end - self.start)
    }

    /// Format a time value with its unit suffix.
    #[must_use]
    pub fn format_value(self, value: f64) -> String {
        match self.unit {
            TimeUnit::Seconds => format!("{value:.2} s"),
            TimeUnit::Milliseconds => format!("{value:.1} ms"),
            TimeUnit::Samples => format!("{value:.0} smp"),
            TimeUnit::Beats => format!("{value:.2} beat"),
        }
    }

    /// Generate `divisions + 1` evenly spaced time ticks.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn ticks(self, divisions: usize) -> Vec<AxisTick> {
        let count = divisions.max(1);
        let mut out = Vec::with_capacity(count + 1);
        for i in 0..=count {
            let norm = (i as f64 / count as f64) as f32;
            let val = self.norm_to_time(norm);
            out.push(AxisTick {
                norm,
                major: i == 0 || i == count || i % 2 == 0,
                label: self.format_value(val),
            });
        }
        out
    }
}

//! Linear axis.
use super::*;

/// Linear numeric scale (bipolar amplitude, phase correlation, normalized parameters).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LinearScale {
    pub(super) min: f64,
    pub(super) max: f64,
}

impl LinearScale {
    /// Standard bipolar `[-1.0, +1.0]` audio amplitude scale.
    pub const BIPOLAR: Self = Self {
        min: -1.0,
        max: 1.0,
    };

    /// Standard unipolar `[0.0, 1.0]` normalized scale.
    pub const UNIT: Self = Self { min: 0.0, max: 1.0 };

    /// Validate strictly ordered finite `[min, max]` bounds.
    pub fn new(min: f64, max: f64) -> Result<Self, VizError> {
        if !min.is_finite() || !max.is_finite() || min >= max {
            return Err(VizError::InvalidBounds {
                field: "linear_scale",
            });
        }
        Ok(Self { min, max })
    }

    pub const fn min(self) -> f64 {
        self.min
    }

    pub const fn max(self) -> f64 {
        self.max
    }

    /// Map domain value into `[0.0, 1.0]` (clamped).
    #[must_use]
    pub fn domain_to_norm(self, value: f64) -> f32 {
        if !value.is_finite() {
            return 0.0;
        }
        ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0) as f32
    }

    /// Map normalized `[0.0, 1.0]` coordinate back to domain units.
    #[must_use]
    pub fn norm_to_domain(self, norm: f32) -> f64 {
        let n = f64::from(norm.clamp(0.0, 1.0));
        self.min + n * (self.max - self.min)
    }

    /// Generate `steps + 1` evenly spaced ticks.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn ticks(self, steps: usize) -> Vec<AxisTick> {
        let count = steps.max(1);
        let mut out = Vec::with_capacity(count + 1);
        for i in 0..=count {
            let norm = (i as f64 / count as f64) as f32;
            let val = self.norm_to_domain(norm);
            let label = if val.abs() < 1e-9 {
                "0".to_owned()
            } else {
                format!("{val:+.2}")
            };
            out.push(AxisTick {
                norm,
                major: i == 0 || i == count || (count.is_multiple_of(2) && i == count / 2),
                label,
            });
        }
        out
    }
}

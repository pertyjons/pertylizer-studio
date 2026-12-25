//! Decibel axis.
use super::*;

/// Decibel / LUFS vertical amplitude scale (e.g. `-96..+6 dB` or `-60..0 dB`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct DecibelScale {
    pub(super) min_db: f64,
    pub(super) max_db: f64,
}

impl DecibelScale {
    /// Standard spectrum analyzer range (`-96..0 dB`).
    pub const SPECTRUM: Self = Self {
        min_db: -96.0,
        max_db: 0.0,
    };

    /// Standard mixer / peak meter range (`-60..+6 dB`).
    pub const METER: Self = Self {
        min_db: -60.0,
        max_db: 6.0,
    };

    /// Standard A/B delta spectrum range (`-24..+24 dB`).
    pub const DELTA: Self = Self {
        min_db: -24.0,
        max_db: 24.0,
    };

    /// Validate finite ordered `[min_db, max_db]` bounds.
    pub fn new(min_db: f64, max_db: f64) -> Result<Self, VizError> {
        if !min_db.is_finite() || !max_db.is_finite() || min_db >= max_db {
            return Err(VizError::InvalidBounds {
                field: "decibel_scale",
            });
        }
        Ok(Self { min_db, max_db })
    }

    pub const fn min_db(self) -> f64 {
        self.min_db
    }

    pub const fn max_db(self) -> f64 {
        self.max_db
    }

    /// Map dB value to normalized `[0.0, 1.0]` (`0.0` = `min_db`, `1.0` = `max_db`).
    #[must_use]
    pub fn db_to_norm(self, db: f64) -> f32 {
        if !db.is_finite() {
            return 0.0;
        }
        ((db - self.min_db) / (self.max_db - self.min_db)).clamp(0.0, 1.0) as f32
    }

    /// Map normalized `[0.0, 1.0]` coordinate back to dB.
    #[must_use]
    pub fn norm_to_db(self, norm: f32) -> f64 {
        let n = f64::from(norm.clamp(0.0, 1.0));
        self.min_db + n * (self.max_db - self.min_db)
    }

    /// Generate clean dB ticks spaced by `step_db` (e.g. `12.0` or `6.0`).
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn ticks(self, step_db: f64) -> Vec<AxisTick> {
        let step = if step_db.is_finite() && step_db > 0.0 {
            step_db
        } else {
            12.0
        };
        let first = (self.min_db / step).ceil() * step;
        let mut out = Vec::new();
        let mut db = first;
        while db <= self.max_db + 1e-6 && out.len() < 64 {
            let label = if db.abs() < 1e-6 {
                "0 dB".to_owned()
            } else {
                format!("{db:+.0} dB")
            };
            out.push(AxisTick {
                norm: self.db_to_norm(db),
                major: (db / (step * 2.0)).fract().abs() < 1e-6 || db.abs() < 1e-6,
                label,
            });
            db += step;
        }
        out
    }

    /// Format a dB hover readout (e.g. `"-12.4 dB"`).
    #[must_use]
    pub fn format_readout(self, norm: f32) -> String {
        format!("{:+.1} dB", self.norm_to_db(norm))
    }
}

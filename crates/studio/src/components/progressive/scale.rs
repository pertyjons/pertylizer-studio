//! Logarithmic travel for wide ranges.

/// A dial's logarithmic scale, and the value from which it is drawn warm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LogScale {
    pub(super) low: f64,
    pub(super) high: f64,
    pub(super) warm: f64,
}

impl LogScale {
    /// `None` unless `0 < low <= warm <= high` and `low < high`, all finite.
    pub fn new(low: f32, high: f32, warm: f32) -> Option<Self> {
        let (low, high, warm) = (f64::from(low), f64::from(high), f64::from(warm));
        (low > 0.0 && high.is_finite() && low < high && (low..=high).contains(&warm))
            .then_some(Self { low, high, warm })
    }

    fn span(&self) -> f64 {
        (self.high / self.low).ln()
    }

    /// The value at a position. Positions outside 0..=1 extend the scale.
    pub fn value(&self, position: f32) -> f32 {
        let value = self.low * (self.span() * f64::from(position)).exp();
        // Bounded to the finite f32 range first, so the conversion only rounds.
        value.clamp(f64::from(f32::MIN_POSITIVE), f64::from(f32::MAX)) as f32
    }

    /// The position of a value on the extended scale. A value of zero or
    /// below has none, and rests at the start.
    pub fn position(&self, value: f32) -> f32 {
        let value = f64::from(value);
        if value.is_nan() || value <= 0.0 {
            return 0.0;
        }
        ((value / self.low).ln() / self.span()) as f32
    }

    /// Where the warm part of the track begins.
    pub(super) fn warm(&self) -> f32 {
        self.position(self.warm as f32)
    }
}

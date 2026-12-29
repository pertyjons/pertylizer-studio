//! Logarithmic travel for wide ranges.
use pert_ui::{
    NormalizedValue, ParameterError, ParameterMapping, ParameterSpec, component::RuntimeError,
};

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

    /// The way of a gesture that starts at a value `within` a parameter, whose range
    /// has to share more than a point with the scale. The module fields see to that.
    pub fn travel(
        &self,
        start: f32,
        within: &ParameterSpec<f32>,
    ) -> Result<Travel, ParameterError> {
        let mut low = (self.low as f32).max(within.minimum());
        let mut high = (self.high as f32).min(within.maximum());
        if start > 0.0 {
            (low, high) = (low.min(start), high.max(start));
        }
        let turn = self.span() / (f64::from(high) / f64::from(low)).ln();
        Ok(Travel {
            spec: ParameterSpec::new("travel", low, high, low)?
                .with_mapping(ParameterMapping::Logarithmic)?,
            turn: turn as f32,
            // Adding zero turns -0 into 0.
            first: if start > 0.0 { low } else { start + 0.0 },
        })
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

/// The way one gesture can go: the scale, widened to a start outside it, so that a drag
/// from a typed value never jumps. pert-ui's own specification rounds what the gesture
/// sets, as on its knob.
pub(crate) struct Travel {
    spec: ParameterSpec<f32>,
    /// The share of the way that the dial's whole turn covers.
    turn: f32,
    /// What the beginning of the way sets: zero for a gesture that starts there, which
    /// has no place on a logarithmic scale.
    first: f32,
}

impl Travel {
    /// How far along the way a value lies. Zero rests at the start.
    pub fn position(&self, value: f32) -> Result<f32, ParameterError> {
        Ok(self.spec.normalize(&self.contain(value))?.get())
    }

    /// The value that a step by a share of the dial's turn reaches.
    pub fn step(&self, value: f32, turns: f32) -> Result<f32, ParameterError> {
        self.spec.offset(self.contain(value), turns * self.turn)
    }

    /// Where a drag by a share of the dial's turn leads from a position, and the value
    /// there. The drag can tell shares `pixel` apart.
    pub fn drag(&self, from: f32, turns: f32, pixel: f32) -> Result<(f32, f32), RuntimeError> {
        let position = (from + turns * self.turn).clamp(0.0, 1.0);
        if position == 0.0 {
            return Ok((position, self.first));
        }
        let at = NormalizedValue::try_from(position)?;
        Ok((position, self.spec.value_at(at, pixel * self.turn)))
    }

    fn contain(&self, value: f32) -> f32 {
        value.clamp(self.spec.minimum(), self.spec.maximum())
    }
}

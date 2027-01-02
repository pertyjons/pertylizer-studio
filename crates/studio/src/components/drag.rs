//! One axis of a captured gesture, in the editor's own units.
#[derive(Clone, Copy)]
pub(crate) struct DragAxis {
    previous: f32,
    value: f64,
}

impl DragAxis {
    pub(crate) fn new(pointer: f32, value: impl Into<f64>) -> Self {
        Self {
            previous: pointer,
            value: value.into(),
        }
    }

    /// Keep sub-step precision and discard travel beyond either stop. Only new
    /// movement uses the current sensitivity, even when Shift changes mid-drag.
    pub(crate) fn advance(
        &mut self,
        pointer: f32,
        units_per_pixel: f64,
        fine: bool,
        limits: (f64, f64),
    ) -> f64 {
        let pixels = f64::from(pointer) - f64::from(self.previous);
        self.previous = pointer;
        let delta = pixels * units_per_pixel * if fine { 0.1 } else { 1. };
        self.value = (self.value + delta).clamp(limits.0, limits.1);
        self.value
    }

    pub(crate) fn level(&mut self, y: f32, height: f32, fine: bool) -> f32 {
        self.advance(y, -1. / f64::from(height), fine, (0., 1.)) as f32
    }
}

/// A selection edge may be grabbed a few pixels off centre. An ordinary
/// drag still reaches the first or last frame at the edge of the view.
pub(crate) struct EdgeDrag {
    axis: DragAxis,
    follows_pointer: bool,
}

impl EdgeDrag {
    pub(crate) fn new(x: f32, value: f64) -> Self {
        Self {
            axis: DragAxis::new(x, value),
            follows_pointer: true,
        }
    }

    pub(crate) fn resize(&mut self, x: f32, width: f32, fine: bool, limits: (f64, f64)) -> f64 {
        let stride = (limits.1 - limits.0) / f64::from(width);
        if self.follows_pointer && x != self.axis.previous {
            if fine {
                self.follows_pointer = false;
            } else if x <= 0. || x >= width {
                self.axis.value = if x <= 0. { limits.0 } else { limits.1 };
                self.axis.previous = x;
                self.follows_pointer = false;
            }
        }
        let value = self.axis.advance(x, stride, fine, limits);
        if value == limits.0 || value == limits.1 {
            self.follows_pointer = false;
        }
        value
    }
}

#[cfg(test)]
mod tests;

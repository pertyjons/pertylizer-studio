//! The native value types editors hold between updates and through a drag.
//!
//! A dial's pert-ui parameter carries a plain `f32`, because pert-ui cannot
//! know Pertylizer's units. An editor converts at that edge, once on reading
//! and once on writing, so the times, levels and curves it keeps are the
//! types the document stores and cannot be confused with one another or
//! leave their domain.
use super::Slot;
use crate::document::app_error;
use pert_ui::RuntimeError;
use pert_ui::component::UpdateContext;
use perty_core::units::{Gain, Seconds};
use perty_project::native::{AuthoredSeconds, CurveShape, SignedAmplitude, TimeMultiplier};
use perty_project::sampling::{SamplingError, UnitValue};
use perty_project::values::{LinearGain, ValueError};
use std::marker::PhantomData;

/// A native value a dial shows as a plain number.
pub(super) trait Native: Copy {
    type Error: std::fmt::Display;
    fn from_control(value: f32) -> Result<Self, Self::Error>;
    /// The number the dial shows and the document's token encodes.
    fn control(self) -> f32;
}

impl Native for AuthoredSeconds {
    type Error = ValueError;
    fn from_control(value: f32) -> Result<Self, Self::Error> {
        let seconds = Seconds::new(value).map_err(|_| ValueError::Range)?;
        Self::try_from(seconds)
    }
    fn control(self) -> f32 {
        self.as_seconds().as_f32()
    }
}

impl Native for UnitValue {
    type Error = SamplingError;
    fn from_control(value: f32) -> Result<Self, Self::Error> {
        Self::try_from(value)
    }
    fn control(self) -> f32 {
        self.as_normalized().as_f32()
    }
}

impl Native for CurveShape {
    type Error = ValueError;
    fn from_control(value: f32) -> Result<Self, Self::Error> {
        Self::try_from(value)
    }
    fn control(self) -> f32 {
        self.as_f32()
    }
}

impl Native for TimeMultiplier {
    type Error = ValueError;
    fn from_control(value: f32) -> Result<Self, Self::Error> {
        Self::try_from(value)
    }
    fn control(self) -> f32 {
        self.as_f32()
    }
}

impl Native for SignedAmplitude {
    type Error = ValueError;
    fn from_control(value: f32) -> Result<Self, Self::Error> {
        let gain = Gain::new(value).map_err(|_| ValueError::Range)?;
        Self::try_from(gain)
    }
    fn control(self) -> f32 {
        self.as_gain().as_f32()
    }
}

impl Native for LinearGain {
    type Error = ValueError;
    fn from_control(value: f32) -> Result<Self, Self::Error> {
        let gain = Gain::new(value).map_err(|_| ValueError::Range)?;
        Self::try_from(gain)
    }
    fn control(self) -> f32 {
        self.as_gain().as_f32()
    }
}

/// Whether two values differ, as the document would store them.
pub(super) fn differs<N: Native>(before: N, after: N) -> bool {
    before.control().to_bits() != after.control().to_bits()
}

/// A native value from a number an editor computed, such as a dragged time
/// already kept inside the field's range.
pub(super) fn native<N: Native>(path: &str, value: f32) -> Result<N, RuntimeError> {
    N::from_control(value)
        .map_err(|error| app_error(format!("{path}: {value} is out of range: {error}").into()))
}

/// A dial's field, read and written as its native type.
#[derive(Clone)]
pub(super) struct Typed<N> {
    pub slot: Slot<f32>,
    native: PhantomData<N>,
}

impl<N: Native> Typed<N> {
    pub fn new(slot: Slot<f32>) -> Self {
        Self {
            slot,
            native: PhantomData,
        }
    }

    /// What the field holds now. A value outside the type is reported rather
    /// than replaced; the document admits none.
    pub fn read(&self, cx: &mut UpdateContext) -> Result<N, RuntimeError> {
        native(&self.slot.path, self.slot.read(cx)?)
    }

    pub fn write(&self, value: N) -> Result<(String, String), RuntimeError> {
        self.slot.write(&value.control())
    }

    /// The largest value the field's dial admits now, typed values included.
    pub fn maximum(&self) -> Result<N, RuntimeError> {
        native(&self.slot.path, self.slot.bound.parameter.spec()?.maximum())
    }

    /// A value the editor computed, checked against the type.
    pub fn value(&self, raw: f32) -> Result<N, RuntimeError> {
        native(&self.slot.path, raw)
    }
}

/// A stepper's field read as a native index or count, such as an MSEG slot.
pub(super) fn index<N>(slot: &Slot<i64>, cx: &mut UpdateContext) -> Result<N, RuntimeError>
where
    N: TryFrom<u8>,
    N::Error: std::fmt::Display,
{
    let raw = slot.read(cx)?;
    u8::try_from(raw)
        .map_err(|error| error.to_string())
        .and_then(|byte| N::try_from(byte).map_err(|error| error.to_string()))
        .map_err(|error| app_error(format!("{}: {raw} is out of range: {error}", slot.path).into()))
}

#[cfg(test)]
mod tests;

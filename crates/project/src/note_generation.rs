//! Finite generator trigger windows, separate from playback/window admission.

use crate::{notes::TickSpan, occurrence::LocalNoteTick};
use thiserror::Error;

/// Half-open signed local trigger window. Downstream events may lie outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct GeneratorWindow {
    start: LocalNoteTick,
    end: LocalNoteTick,
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("generator window end precedes its start")]
pub struct GeneratorWindowError;

impl GeneratorWindow {
    pub fn new(start: LocalNoteTick, end: LocalNoteTick) -> Result<Self, GeneratorWindowError> {
        if end < start {
            return Err(GeneratorWindowError);
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> LocalNoteTick {
        self.start
    }
    pub const fn end(self) -> LocalNoteTick {
        self.end
    }
    pub(crate) fn first_boundary(self, step: TickSpan) -> Option<LocalNoteTick> {
        if step.as_u64() == 0 || self.start == self.end {
            return None;
        }
        let step = i128::from(step.as_u64());
        let remainder = self.start.get().rem_euclid(step);
        let offset = if remainder == 0 { 0 } else { step - remainder };
        // Overflow means the next boundary lies beyond every representable end.
        let first = self.start.get().checked_add(offset)?;
        (first < self.end.get()).then_some(LocalNoteTick::new(first))
    }
}

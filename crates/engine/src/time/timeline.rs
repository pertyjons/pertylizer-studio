//! The plan positions visible to one fixed render quantum.

use super::{FrameCount, PlanPosition, QUANTUM_FRAMES, QuantumOffset};

#[derive(Debug, Clone, Copy)]
enum Mapping<'a> {
    Linear(Option<PlanPosition>),
    Mapped(&'a [PlanPosition; QUANTUM_FRAMES as usize]),
    Held(Option<PlanPosition>),
}

/// A kernel's plan timeline, independent of the callback's output partition.
/// A mapped quantum can visit a position several times without splitting DSP work.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct QuantumTimeline<'a> {
    pub(crate) rate: crate::oversampling::InstrumentRate,
    delay_clock: Option<&'a crate::tempo::TempoMap>,
    pitch_articulation: &'a [crate::articulation::VoicePitchSample],
    mapping: Mapping<'a>,
}

impl<'a> QuantumTimeline<'a> {
    /// A linear quantum, or no position where the stream anchor does not reach it.
    pub const fn linear(start: Option<PlanPosition>) -> Self {
        Self {
            rate: crate::oversampling::InstrumentRate::Base,
            delay_clock: None,
            pitch_articulation: &[],
            mapping: Mapping::Linear(start),
        }
    }

    /// Explicit positions for every frame. This kernel input does not change an
    /// engine anchor, publish events, mint notes or enable transport looping.
    pub const fn mapped(positions: &'a [PlanPosition; QUANTUM_FRAMES as usize]) -> Self {
        Self {
            rate: crate::oversampling::InstrumentRate::Base,
            delay_clock: None,
            pitch_articulation: &[],
            mapping: Mapping::Mapped(positions),
        }
    }

    /// A stopped transport's quantum: every frame stands at `position`, and none
    /// visits it. This kernel input does not change an engine anchor either.
    pub(crate) const fn held(position: Option<PlanPosition>) -> Self {
        Self {
            rate: crate::oversampling::InstrumentRate::Base,
            delay_clock: None,
            pitch_articulation: &[],
            mapping: Mapping::Held(position),
        }
    }

    pub(crate) const fn with_delay_clock(
        mut self,
        map: Option<&'a crate::tempo::TempoMap>,
    ) -> Self {
        self.delay_clock = map;
        self
    }

    pub(crate) const fn with_pitch_articulation(
        mut self,
        samples: &'a [crate::articulation::VoicePitchSample],
    ) -> Self {
        self.pitch_articulation = samples;
        self
    }

    /// Whether this voice carries active per-note glide or vibrato in this quantum.
    #[inline]
    pub(crate) const fn has_pitch_articulation(self) -> bool {
        !self.pitch_articulation.is_empty()
    }

    /// Base-rate pitch articulation sample for `frame` (accounting for oversampling).
    #[inline]
    pub(crate) fn pitch_sample(
        self,
        frame: usize,
    ) -> Option<crate::articulation::VoicePitchSample> {
        if self.pitch_articulation.is_empty() {
            return None;
        }
        let base_frame = frame / self.rate.factor();
        self.pitch_articulation.get(base_frame).copied()
    }
    pub(crate) fn beat_period(self, frame: usize, rate: f32) -> Option<f64> {
        let offset = QuantumOffset::new(u16::try_from(frame / self.rate.factor()).ok()?).ok()?;
        Some(self.delay_clock?.period_at_frame(
            self.position_at(offset)?,
            rate / f32::from(self.rate.multiplier()),
        ))
    }
    pub(crate) fn beat_position(self, frame: usize, rate: f32) -> Option<f64> {
        let factor = self.rate.factor();
        let offset = QuantumOffset::new(u16::try_from(frame / factor).ok()?).ok()?;
        let subframe =
            f64::from(u16::try_from(frame % factor).ok()?) / f64::from(self.rate.multiplier());
        Some(self.delay_clock?.beats_at_frame(
            self.position_at(offset)?,
            subframe,
            rate / f32::from(self.rate.multiplier()),
        ))
    }
    /// The position at a validated quantum offset, if representable.
    pub fn position_at(self, offset: QuantumOffset) -> Option<PlanPosition> {
        match self.mapping {
            Mapping::Linear(start) => start?
                .checked_add(FrameCount::new(u64::from(offset.as_u16())))
                .ok(),
            Mapping::Mapped(positions) => positions.get(usize::from(offset.as_u16())).copied(),
            Mapping::Held(position) => position,
        }
    }

    pub(crate) const fn mapped_positions(
        self,
    ) -> Option<&'a [PlanPosition; QUANTUM_FRAMES as usize]> {
        match self.mapping {
            Mapping::Linear(_) | Mapping::Held(_) => None,
            Mapping::Mapped(positions) => Some(positions),
        }
    }

    /// Whether the transport stands still for this quantum, so no frame plays the
    /// position it reports. A mapped quantum that repeats a position still plays it.
    pub(crate) const fn is_held(self) -> bool {
        matches!(self.mapping, Mapping::Held(_))
    }
}

#[cfg(test)]
mod tests;

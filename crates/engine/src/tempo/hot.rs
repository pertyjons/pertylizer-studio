//! Bounded allocation-free queries over an immutable admitted tempo map.
use super::{
    BarBeats, BarChange, Bpm, EXACT_INTEGER_LIMIT, MusicalTick, PlanPosition, Segment,
    TICKS_PER_QUARTER, TempoError, TempoMap,
};
impl TempoMap {
    /// The plan position of a musical tick.
    ///
    /// The single rounding: the stored prefix and the offset inside the segment are
    /// summed in seconds and rounded once, half away from zero. Rounding each boundary and
    /// adding integers would instead accrue up to half a frame per tempo change.
    pub fn position_of(&self, tick: MusicalTick) -> Result<PlanPosition, TempoError> {
        if tick.as_u64() > EXACT_INTEGER_LIMIT {
            return Err(TempoError::PositionNotExactlyRepresentable { tick });
        }
        let segment = self.segment_for(tick);
        let seconds = segment.start_seconds + segment_seconds(&segment, tick.as_u64());
        let frames = seconds * f64::from(self.sample_rate.as_f32());

        // Bounded by the same `2^53` the tick is, and for the same reason: past it a
        // position is no longer one identifiable frame.
        #[allow(
            clippy::cast_precision_loss,
            reason = "the limit is a power of two and exact in f64"
        )]
        let limit = EXACT_INTEGER_LIMIT as f64;
        if !frames.is_finite() || frames < 0.0 || frames > limit {
            return Err(TempoError::PositionNotExactlyRepresentable { tick });
        }

        // `round` is round-half-away-from-zero, as the tests require. Truncation would
        // bias every position early, and a listener hears a uniform early bias as a drag.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the finite, non-negative, in-range value was just checked"
        )]
        Ok(PlanPosition::new(frames.round() as u64))
    }

    /// Quarter-note period at an elapsed time. On a linear-period ramp,
    /// integrating the beat length makes its square linear in elapsed seconds.
    pub(crate) fn period_at_frame(&self, position: PlanPosition, rate: f32) -> f64 {
        let frame = position.as_u64() as f64;
        let hz = f64::from(rate);
        let seconds = frame / hz;
        let index = self
            .segments
            .partition_point(|segment| (segment.start_seconds * hz).round() <= frame)
            .saturating_sub(1);
        let Some(segment) = self.segments.get(index) else {
            return 60.0 / Bpm::DEFAULT.as_f64();
        };
        let initial = 60.0 / segment.bpm.as_f64();
        let (Some(end), Some(next)) = (segment.ramp, self.segments.get(index + 1)) else {
            return initial;
        };
        let fraction = ((seconds - segment.start_seconds)
            / (next.start_seconds - segment.start_seconds))
            .clamp(0.0, 1.0);
        let final_period = 60.0 / end.end_bpm.as_f64();
        (initial * (1.0 - fraction).sqrt()).hypot(final_period * fraction.sqrt())
    }

    /// Continuous musical beats elapsed at `position` using the map's validated sample rate.
    /// Exact inverse of [`TempoMap::position_of`] on both step and linear-period ramp segments.
    #[must_use]
    pub fn beats_at(&self, position: PlanPosition) -> f64 {
        self.beats_at_frame(position, 0.0, self.sample_rate().as_f32())
    }

    /// Continuous musical beats elapsed at an audio frame plus optional oversampled subframe
    /// offset (`0.0 <= subframe_fraction < 1.0`). Exact inverse of [`segment_seconds`] on both
    /// step and linear-period ramp segments (`b = 2 * dt / (p0 + p(b))`).
    pub(crate) fn beats_at_frame(
        &self,
        position: PlanPosition,
        subframe_fraction: f64,
        rate: f32,
    ) -> f64 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "plan positions are bounded within 2^53 frames"
        )]
        let frame = position.as_u64() as f64 + subframe_fraction;
        let hz = f64::from(rate);
        let seconds = frame / hz;
        let index = self
            .segments
            .partition_point(|segment| (segment.start_seconds * hz).round() <= frame)
            .saturating_sub(1);
        let Some(segment) = self.segments.get(index) else {
            return seconds * Bpm::DEFAULT.as_f64() / 60.0;
        };
        #[allow(
            clippy::cast_precision_loss,
            reason = "segment start_tick is bounded by EXACT_INTEGER_LIMIT"
        )]
        let start_beats = segment.start_tick as f64 / f64::from(TICKS_PER_QUARTER);
        let dt = (seconds - segment.start_seconds).max(0.0);
        let initial = 60.0 / segment.bpm.as_f64();
        let (Some(end), Some(next)) = (segment.ramp, self.segments.get(index + 1)) else {
            return start_beats + dt / initial;
        };
        let fraction = ((seconds - segment.start_seconds)
            / (next.start_seconds - segment.start_seconds))
            .clamp(0.0, 1.0);
        let final_period = 60.0 / end.end_bpm.as_f64();
        let current_period =
            (initial * (1.0 - fraction).sqrt()).hypot(final_period * fraction.sqrt());
        start_beats + (2.0 * dt) / (initial + current_period)
    }

    /// How much of its bar has passed at a beat, from zero to one.
    pub(crate) fn bar_phase(&self, beats: f64) -> f64 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "the ticks are bounded by EXACT_INTEGER_LIMIT"
        )]
        let start = |bar: &BarChange| bar.at.as_u64() as f64 / f64::from(TICKS_PER_QUARTER);
        let next = self.bars.partition_point(|bar| start(bar) <= beats);
        match next.checked_sub(1).and_then(|last| self.bars.get(last)) {
            Some(bar) => bar.length.phase(beats - start(bar)),
            None => BarBeats::FOUR_FOUR.phase(beats),
        }
    }

    /// The segment governing `tick`.
    ///
    /// Reverse linear: maps are short, and the same scan answers `tempo_at` and
    /// `position_of` so the two cannot disagree about which segment a tick is in.
    pub(super) fn segment_for(&self, tick: MusicalTick) -> Segment {
        let ticks = tick.as_u64();
        for segment in self.segments.iter().rev() {
            if ticks >= segment.start_tick {
                return *segment;
            }
        }
        // The first segment starts at tick zero, so no tick precedes it. Returning it keeps
        // the function total rather than relying on that argument at an index.
        self.segments.first().copied().unwrap_or(Segment {
            start_tick: 0,
            bpm: Bpm::DEFAULT,
            start_seconds: 0.0,
            ramp: None,
        })
    }
}
/// Seconds from a segment's start to `tick`.
///
/// `SOUND-INV-019`. Four operations and nothing else, which is what the rule requires of
/// the conversion law. A step contributes `beats * 60 / bpm`; a ramp adds ADR-0049's
/// quadratic term, which is the integral of a period moving linearly across the
/// segment.
///
/// **The bit-identity comes from `linear` being one value rather than two.** Both
/// laws need it, and computing it once is what makes an equal-endpoint ramp — whose
/// quadratic term is then a signed zero — produce the step's own answer bit for bit. A
/// second copy of the expression could disagree with the first by a rounding; the sharing,
/// not any particular order, is the property under test.
///
/// **The rounded conversion is not guaranteed monotone.** The step law is non-decreasing by composition — every operation
/// in it is monotone in its argument — and an accelerating ramp's is not: its exact function
/// is a positive linear term minus a positive quadratic one, so adjacent ticks can convert to
/// decreasing positions once the position's own rounding exceeds the per-tick increment.
///
/// A **monotone** rewriting does exist, and it is not adopted for a measured reason rather
/// than an unexamined one. Writing the rising case relative to the segment's end,
/// `S(B) - [p1 * u + (p0 - p1) * u * u / (2B)]` with `u = B - beats`, makes the bracket
/// non-increasing and the whole expression non-decreasing by composition. It also subtracts
/// two large quantities near `beats = 0`, where the accepted form is exact: over random
/// ramps that cancellation put the segment's own start as much as 128 seconds *before* its
/// prefix, which is a backwards step of its own and a far larger error than the one it
/// removes. The record carries both halves of that trade.
///
/// Inversions are constructible, and the record deliberately puts **no figure** on where
/// they start: every bound written here was refuted by a better search, and a threshold that
/// keeps moving is not a threshold. What is true and stable is the shape of the domain — a
/// position decades of audio out, together with a tempo ratio in the thousands. Nothing
/// musical approaches either.
///
/// `full` is positive by construction: [`TempoMap::new`] refuses changes that do not ascend,
/// so a ramp segment spans at least one tick and the division has no zero case to guard.
/// `beats <= full` likewise holds by construction — a tick at or past a ramp's end belongs to
/// the next segment, and the stored prefix is this function evaluated at exactly that
/// boundary.
pub(super) fn segment_seconds(segment: &Segment, tick: u64) -> f64 {
    let beats = beats_from(segment.start_tick, tick);
    let linear = beats * 60.0 / segment.bpm.as_f64();
    let Some(end) = segment.ramp else {
        return linear;
    };
    let period = 60.0 / segment.bpm.as_f64();
    let end_period = 60.0 / end.end_bpm.as_f64();
    let full = beats_from(segment.start_tick, end.end_tick);
    linear + (end_period - period) * beats * beats / (2.0 * full)
}

/// Beats from `start_tick` to `tick`, never negative.
///
/// One expression rather than three: [`TempoMap::position_of`], [`TempoMap::tempo_at`] and
/// [`segment_seconds`] all ask the same question, and three copies of a conversion are
/// three chances for one of them to disagree about what a beat is.
pub(super) fn beats_from(start_tick: u64, tick: u64) -> f64 {
    #[allow(
        clippy::cast_precision_loss,
        reason = "the tick is bounded by EXACT_INTEGER_LIMIT before any conversion"
    )]
    let ticks = tick.saturating_sub(start_tick) as f64;
    ticks / f64::from(TICKS_PER_QUARTER)
}

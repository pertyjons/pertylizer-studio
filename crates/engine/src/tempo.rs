//! The tempo map: musical time to plan position, and nothing else.
//!
//! ADR-0032 makes anchoring the only place plan time and engine time meet, so
//! this module has **no** `SampleTime` in its API. It converts a musical position into a
//! [`PlanPosition`], and the session scheduler's anchor is what turns that into an engine
//! time — the master plan's "the tempo map produces plan positions; it never produces
//! engine times", enforced by the type rather than by convention.
//!
//! # A ramp interpolates the beat's length, not the tempo number
//!
//! `SOUND-INV-019`, from ADR-0049.
//! V1 ramps tempo linearly in tick space, which makes elapsed time the integral of
//! `60/bpm` over a linear `bpm` — a logarithm. **ADR-0032 forbids that**: the
//! conversion law "must be expressible in operations whose results are identical on every
//! supported target — the four IEEE-754 arithmetic operations, comparison, and rounding",
//! because "a tempo ramp implemented through a transcendental function would make the
//! frame a note lands on depend on the platform's libm, which the determinism digest
//! cannot tolerate".
//!
//! A first draft of this module ported V1's `ln_1p` formula faithfully and was wrong for
//! exactly that reason. ADR-0049 takes the other way the rule leaves open: the **period**
//! — seconds per beat — is what moves linearly, so elapsed time is a quadratic the four
//! operations express exactly. The cost is delivered timing, and it is real rather than
//! nominal: the reference corpus's `tempo-map-arrangement` ramps 90 to 180 BPM over two
//! beats, which lasts 1.000 s here against V1's 0.924 s, and everything after it moves by
//! that difference. Phase 4's A/B owns that as an intentional difference with its own
//! comparison category, the way ADR-0042's envelope shape is.
//!
//! **A ramp shares the step's linear term rather than recomputing it**, which is what makes
//! an equal-endpoint ramp bit-identical to a step and removes V1's `1e-5` near-flat branch
//! instead of reproducing it. Sharing is the property; the particular order is not. Writing
//! the term as `period * beats` instead rounds differently in about a third of argument
//! pairs, but four million random musical `(tempo, tick)` pairs produced no case where the
//! two orders reached different frames, so this module does not claim the order is
//! load-bearing.
//!
//! # One rounding, and where the error lives
//!
//! The rule also says musical time is "rounded to a frame exactly once", using
//! round-half-away-from-zero. [`TempoMap::position_of`] therefore accumulates **seconds**
//! in `f64` — the stored per-segment prefix plus the offset inside the segment — and
//! rounds that sum once. It does not round each boundary and add integers, which would
//! accumulate up to half a frame per tempo change.
//!
//! What does accumulate is `f64` addition over the prefix, and the honest bound is small
//! rather than absent: `f64` carries about 16 significant digits, so a ten-minute plan's
//! 600-second prefix accrues on the order of `1e-12` seconds over any plausible number of
//! changes, which is around `5e-8` frames. The rounding decision it could flip is the one
//! where the exact position already sits within `5e-8` of a half-frame.

use thiserror::Error;

use crate::quantities::SampleRate;
use crate::time::PlanPosition;

pub mod projection;

/// Ticks in one quarter note.
///
/// V1's value, and matching it is the point: Phase 4 lowers existing projects through this
/// map, and a different resolution would silently move every note it converted.
pub const TICKS_PER_QUARTER: u32 = 960;

/// The largest tick and the largest plan position this map will convert.
///
/// `2^53` is where `f64` stops representing consecutive integers, so beyond it two distinct
/// ticks convert to one position and two distinct positions become one number. The map
/// refuses rather than answering: a silent collapse of sample identity is the one failure a
/// timing law must not have. At 48 kHz and 960 ticks per quarter this bound is thousands of
/// years in either unit, so nothing musical reaches it.
const EXACT_INTEGER_LIMIT: u64 = 1 << 53;

/// A musical position, in ticks from the start of the plan.
///
/// **Not `synth_sequencer::Tick`.** V2 owns its own quantities, and ADR-0032
/// refused reusing a name whose other meaning is one import away. Not a [`PlanPosition`]
/// either: that is frames, this is musical time, and the whole purpose of this module is
/// that converting between them takes a tempo map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct MusicalTick(u64);

impl MusicalTick {
    /// The start of the plan.
    pub const ZERO: Self = Self(0);

    /// A position, in ticks.
    pub const fn new(ticks: u64) -> Self {
        Self(ticks)
    }

    /// The raw tick count.
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for MusicalTick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tick {}", self.0)
    }
}

pub use perty_core::units::Bpm;

/// One tempo change on the plan's timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct TempoChange {
    tick: MusicalTick,
    bpm: Bpm,
    ramp: bool,
}

impl TempoChange {
    /// A change that steps to `bpm` at `tick` and holds until the next change.
    pub const fn step(tick: MusicalTick, bpm: Bpm) -> Self {
        Self {
            tick,
            bpm,
            ramp: false,
        }
    }

    /// A change that starts at `bpm` and ramps toward the **next** change's tempo.
    ///
    /// ADR-0049, and V1's declaration kept unchanged so that Phase 4's lowering
    /// translates nothing: the ramp reaches the next change's tempo exactly at that
    /// change, and a ramp with no change after it is a step at `bpm` rather than a ramp
    /// toward an invented destination.
    pub const fn ramp(tick: MusicalTick, bpm: Bpm) -> Self {
        Self {
            tick,
            bpm,
            ramp: true,
        }
    }

    /// Where the change takes effect.
    pub const fn tick(self) -> MusicalTick {
        self.tick
    }

    /// The tempo it establishes.
    pub const fn bpm(self) -> Bpm {
        self.bpm
    }

    /// Whether it ramps toward the next change rather than holding.
    pub const fn is_ramp(self) -> bool {
        self.ramp
    }
}

/// The length of a bar in quarter notes.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct BarBeats(f64);

impl BarBeats {
    /// A bar of 4/4.
    pub const FOUR_FOUR: Self = Self(4.0);

    /// A positive and finite length.
    pub fn new(beats: f64) -> Result<Self, crate::quantities::QuantityError> {
        use crate::quantities::QuantityError;
        let quantity = "BarBeats";
        let value = beats as f32;
        if !beats.is_finite() {
            return Err(QuantityError::NotFinite { quantity, value });
        }
        if beats <= 0.0 {
            return Err(QuantityError::NotPositive { quantity, value });
        }
        Ok(Self(beats))
    }

    /// How much of its bar has passed after `beats`, from zero to one.
    pub(crate) fn phase(self, beats: f64) -> f64 {
        (beats / self.0).rem_euclid(1.0)
    }
}

/// Bars of another length from a place in the song. A new bar begins there.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct BarChange {
    /// Where the first of them begins.
    pub at: MusicalTick,
    /// How long they are.
    pub length: BarBeats,
}

/// Why a tempo map could not be built, or could not answer.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum TempoError {
    /// A tempo unit refused construction (non-finite, non-positive, or non-finite beat period).
    #[error(transparent)]
    Unit(#[from] perty_core::units::UnitError),

    /// Changes of tempo or bars were not in ascending tick order, or repeated a tick.
    ///
    /// Refused rather than sorted: two changes at one tick have no defined order, and
    /// sorting here would pick one silently.
    #[error("change {index} at {tick} does not follow {previous}")]
    ChangesOutOfOrder {
        /// Position in the supplied list.
        index: usize,
        /// The change's tick.
        tick: MusicalTick,
        /// The tick it had to follow.
        previous: MusicalTick,
    },

    /// A tick or the position it maps to is past exact `f64` integer range.
    ///
    /// Refused rather than answered approximately: past `2^53` two distinct ticks convert
    /// to one position, and a timing law that silently merges two samples is worse than one
    /// that says it cannot.
    #[error("tick {tick} or its position is past the exact conversion range")]
    PositionNotExactlyRepresentable {
        /// The position asked for.
        tick: MusicalTick,
    },
}

/// One segment's start, so a query adds a stored prefix rather than re-walking the map.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Segment {
    start_tick: u64,
    bpm: Bpm,
    /// Seconds from the plan's start to this segment's start. Computed once, in `f64`, and
    /// never rounded — the rule rounds once, at the query.
    start_seconds: f64,
    /// Where a ramp is heading, when this segment ramps.
    ///
    /// `None` is a step, and it is also what a declared ramp becomes when no change
    /// follows it: ADR-0049 refuses to invent a destination tempo, so the
    /// distinction disappears here rather than being carried and re-decided at every
    /// query.
    ramp: Option<RampEnd>,
}

/// The far end of a ramp segment.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RampEnd {
    end_tick: u64,
    end_bpm: Bpm,
}

/// Refuses changes that do not ascend, or that lie past exact conversion.
fn check_order(ticks: impl Iterator<Item = MusicalTick>) -> Result<(), TempoError> {
    let mut previous: Option<MusicalTick> = None;
    for (index, tick) in ticks.enumerate() {
        if let Some(previous) = previous
            && tick <= previous
        {
            return Err(TempoError::ChangesOutOfOrder {
                index,
                tick,
                previous,
            });
        }
        if tick.as_u64() > EXACT_INTEGER_LIMIT {
            return Err(TempoError::PositionNotExactlyRepresentable { tick });
        }
        previous = Some(tick);
    }
    Ok(())
}

/// A plan's tempo and bars over musical time.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct TempoMap {
    segments: Vec<Segment>,
    /// In order. Bars are in 4/4 before the first change.
    bars: Vec<BarChange>,
    sample_rate: SampleRate,
}

impl TempoMap {
    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }
    pub(crate) fn bytes_held(&self) -> usize {
        self.segments.capacity() * size_of::<Segment>()
            + self.bars.capacity() * size_of::<BarChange>()
    }
    /// Heap payload retained by a shared plan clock, including the two Arc counters.
    pub(crate) fn shared_clock_bytes(&self) -> Option<u64> {
        u64::try_from(self.bytes_held())
            .ok()?
            .checked_add(u64::try_from(size_of::<(usize, usize, Self)>()).ok()?)
    }

    /// Build a map from an initial tempo and the changes that follow it.
    ///
    /// The initial tempo governs from tick zero. A change at tick zero replaces it rather
    /// than following it, so a song whose first change is at the start has one segment and
    /// no empty leading one.
    pub fn new(
        initial: Bpm,
        changes: &[TempoChange],
        sample_rate: SampleRate,
    ) -> Result<Self, TempoError> {
        check_order(changes.iter().map(|change| change.tick()))?;

        let mut points = Vec::with_capacity(changes.len() + 1);
        if changes.first().map(|change| change.tick()) != Some(MusicalTick::ZERO) {
            points.push(TempoChange::step(MusicalTick::ZERO, initial));
        }
        points.extend_from_slice(changes);
        let mut segments = Vec::with_capacity(points.len());
        let mut seconds = 0.0_f64;
        for (index, point) in points.iter().enumerate() {
            let next = points.get(index + 1);
            // ADR-0049. A ramp needs a change after it to have a destination at
            // all, so the last point is a step whatever it declared.
            let ramp = match (point.is_ramp(), next) {
                (true, Some(next)) => Some(RampEnd {
                    end_tick: next.tick().as_u64(),
                    end_bpm: next.bpm(),
                }),
                _ => None,
            };
            let segment = Segment {
                start_tick: point.tick().as_u64(),
                bpm: point.bpm(),
                start_seconds: seconds,
                ramp,
            };
            segments.push(segment);
            if let Some(next) = next {
                // The rule: the prefix is this same expression evaluated at the segment's
                // own end, never a separately derived trapezoid, so a boundary cannot
                // disagree with a query just inside the segment.
                seconds += segment_seconds(&segment, next.tick().as_u64());
            }
        }

        Ok(Self {
            segments,
            bars: Vec::new(),
            sample_rate,
        })
    }

    /// The same tempo with these bars. Without any, every bar is in 4/4.
    pub fn with_bars(mut self, changes: Vec<BarChange>) -> Result<Self, TempoError> {
        check_order(changes.iter().map(|change| change.at))?;
        self.bars = changes;
        Ok(self)
    }

    /// The tempo in force at a tick, for a report or a display.
    ///
    /// ADR-0049: inside a ramp this is the **reciprocal of the interpolated
    /// period**, not a straight line between the two declared tempi. What moves linearly
    /// is the beat's length, so the tempo curve is a hyperbola, and a display that drew a
    /// ramp as a straight line between two BPM values would be drawing something the
    /// engine does not play.
    ///
    /// **The reciprocal stays inside the declared endpoints, and it takes two clamps to
    /// guarantee it.** [`Bpm::new`]'s period check gives both endpoint periods as finite and
    /// positive — before it, a ramp toward a tempo below `60 / f64::MAX` produced an infinite
    /// period and a `NaN` tempo here, bypassing the constructor entirely, which an independent
    /// review found. The interpolated period is clamped to `[low, high]`, and the reciprocal
    /// `60.0 / period` is then clamped to `[min_bpm, max_bpm]` so a 1-ULP reciprocal rounding
    /// overshoot (for example `60.0 / (60.0 / bpm)` near `f64::MAX`) never exceeds the
    /// declared ramp endpoints. The resolved value is passed through [`Bpm::try_from`] with
    /// an unreachable `segment.bpm` fallback because `perty_core::units::Bpm` exposes no
    /// unchecked constructor.
    pub fn tempo_at(&self, tick: MusicalTick) -> Bpm {
        let segment = self.segment_for(tick);
        let Some(end) = segment.ramp else {
            return segment.bpm;
        };
        let beats = beats_from(segment.start_tick, tick.as_u64());
        let period = 60.0 / segment.bpm.as_f64();
        let end_period = 60.0 / end.end_bpm.as_f64();
        let full = beats_from(segment.start_tick, end.end_tick);
        // **A weighted combination clamped to the endpoint periods, followed by clamping the
        // reciprocal to `[min_bpm, max_bpm]`**, keeps the reported tempo inside the declared
        // endpoints even when `60.0 / (60.0 / bpm)` rounds by 1 ULP. Three simpler forms
        // failed before: `p0 + (p1 - p0) * beats / full` overflows to infinity for a ramp
        // toward a very slow tempo and reports zero; forming the fraction first leaves a
        // subtraction that cancels to exactly zero for a 6000-to-1e100 BPM ramp at
        // `fraction == 1.0` and reports infinity; and the weighted form alone can round one
        // unit in the last place below the endpoint period, whose reciprocal then overflows
        // for a tempo near `f64::MAX`. An independent review found each in turn.
        //
        // Neither clamp repairs a wrong value — both enforce where the convex combination
        // mathematically lies (`p(beta)` between `p0` and `p1`, and `60 / p(beta)` between
        // `min_bpm` and `max_bpm`), removing rounding overshoot before `Bpm::try_from`.
        let fraction = beats / full;
        let weighted = period * (1.0 - fraction) + end_period * fraction;
        let low = period.min(end_period);
        let high = period.max(end_period);
        let min_bpm = segment.bpm.as_f64().min(end.end_bpm.as_f64());
        let max_bpm = segment.bpm.as_f64().max(end.end_bpm.as_f64());
        let resolved = (60.0 / weighted.clamp(low, high)).clamp(min_bpm, max_bpm);
        Bpm::try_from(resolved).unwrap_or(segment.bpm)
    }

    /// How many segments the map holds, for a test that has to know the shape it built.
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }
}

#[cfg(test)]
mod tests;

mod hot;
use hot::{beats_from, segment_seconds};

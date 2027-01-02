//! The bars of a song: where they begin, and which beat a time is in.
use super::{Meter, MeterChange};
use crate::automation::SongTick;

const WHOLE_NOTE: u128 = 4 * SongTick::TICKS_PER_QUARTER as u128;

/// The bars that the meters of a song make. Each change of meter starts a new bar, so the
/// bar before it can be short.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct SongBars {
    first: Part,
    later: Vec<Part>,
}

/// Bars of the same meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Part {
    start: u64,
    /// How many bars come before it.
    bars: u64,
    meter: Meter,
}

/// One bar, which ends where the next one starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SongBar {
    /// How many bars come before it.
    pub index: u64,
    pub start: SongTick,
    pub end: SongTick,
    pub meter: Meter,
}

/// A time as whole bars, whole beats of that bar and the ticks that are left. They count
/// from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SongPlace {
    pub bar: u64,
    pub beat: u64,
    pub ticks: u64,
}

impl Part {
    /// Where a number of beats has passed.
    fn after(&self, beats: u128) -> u64 {
        let denominator = u128::from(self.meter.denominator.as_u16());
        let ticks = beats.saturating_mul(WHOLE_NOTE).div_ceil(denominator);
        u64::try_from(ticks).map_or(u64::MAX, |ticks| self.start.saturating_add(ticks))
    }

    fn beats_per_bar(&self) -> u128 {
        u128::from(self.meter.numerator.as_u16())
    }

    /// The whole beats that have passed at a time.
    fn beats(&self, at: u64) -> u128 {
        let ticks = u128::from(at.saturating_sub(self.start));
        ticks * u128::from(self.meter.denominator.as_u16()) / WHOLE_NOTE
    }
}

impl SongBars {
    /// The bars of a song that starts in `start` and goes over to these meters in order.
    pub fn new(start: Meter, changes: &[MeterChange]) -> Self {
        let mut first = Part {
            start: 0,
            bars: 0,
            meter: start,
        };
        let mut later = Vec::new();
        for point in changes {
            let start = point.at.as_u64();
            if start == 0 {
                first.meter = point.meter;
                continue;
            }
            let last = later.last().unwrap_or(&first);
            // A bar that the change cuts off counts too.
            let begun = last.beats(start - 1) / last.beats_per_bar() + 1;
            let bars = last.bars.saturating_add(whole(begun));
            later.push(Part {
                start,
                bars,
                meter: point.meter,
            });
        }
        Self { first, later }
    }

    /// The part that holds a place, and where the next one starts.
    fn part(&self, starts: impl Fn(&Part) -> bool) -> (&Part, u64) {
        let next = self.later.partition_point(starts);
        let part = next.checked_sub(1).and_then(|last| self.later.get(last));
        let end = self.later.get(next).map_or(u64::MAX, |part| part.start);
        (part.unwrap_or(&self.first), end)
    }

    fn part_at(&self, at: SongTick) -> (&Part, u64) {
        self.part(|part| part.start <= at.as_u64())
    }

    /// The bar with this many bars before it.
    #[must_use]
    pub fn bar(&self, index: u64) -> SongBar {
        let (part, end) = self.part(|part| part.bars <= index);
        let edge = |bars: u64| {
            let beats = u128::from(bars) * part.beats_per_bar();
            SongTick::new(part.after(beats).min(end))
        };
        let bars = index.saturating_sub(part.bars);
        SongBar {
            index,
            start: edge(bars),
            end: edge(bars.saturating_add(1)),
            meter: part.meter,
        }
    }

    /// The bar that a time is in.
    #[must_use]
    pub fn at(&self, at: SongTick) -> SongBar {
        self.bar(self.place(at).bar)
    }

    /// The first bar that does not begin before a time.
    #[must_use]
    pub fn first_from(&self, at: SongTick) -> SongBar {
        let bar = self.at(at);
        if bar.start < at {
            self.bar(bar.index + 1)
        } else {
            bar
        }
    }

    #[must_use]
    pub fn place(&self, at: SongTick) -> SongPlace {
        let (part, _) = self.part_at(at);
        let beats = part.beats(at.as_u64());
        SongPlace {
            bar: part
                .bars
                .saturating_add(whole(beats / part.beats_per_bar())),
            beat: whole(beats % part.beats_per_bar()),
            ticks: at.as_u64().saturating_sub(part.after(beats)),
        }
    }

    /// The first beat after a time.
    pub fn next_beat(&self, at: SongTick) -> SongTick {
        let (part, end) = self.part_at(at);
        SongTick::new(part.after(part.beats(at.as_u64()) + 1).min(end))
    }

    /// The bars that have passed at a time, where a part of a bar is a fraction.
    #[must_use]
    pub fn position(&self, at: SongTick) -> f64 {
        let bar = self.at(at);
        let [from, at, to] = [bar.start, at, bar.end].map(|tick| tick.as_u64() as f64);
        bar.index as f64 + (at - from) / (to - from).max(1.)
    }

    /// The time where a number of bars has passed.
    pub fn time(&self, position: f64) -> SongTick {
        let bar = self.bar(position.max(0.).floor() as u64);
        let length = bar.end.as_u64().saturating_sub(bar.start.as_u64());
        let within = position.max(0.).fract() * length as f64;
        SongTick::new(bar.start.as_u64().saturating_add(within.round() as u64))
    }
}

/// Bars of 4/4 all the way, which a pattern is measured in.
impl Default for SongBars {
    fn default() -> Self {
        Self::new(Meter::FOUR_FOUR, &[])
    }
}

/// Saturates, which needs a time far outside any song.
fn whole(count: u128) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;

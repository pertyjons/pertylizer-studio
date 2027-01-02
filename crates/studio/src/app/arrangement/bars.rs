//! Bars on the timeline. A column of its grid is a whole note, so a bar of 3/4 is narrower
//! than one of 4/4.
use crate::{
    app::phrase::BAR,
    components::interval::{Geometry, RulerCell},
};
use perty_project::{automation::SongTick, transport::SongBars};

/// Where a time lies in the grid.
pub(in crate::app) fn column(ticks: u64) -> f64 {
    ticks as f64 / BAR.as_u64() as f64
}

/// Where a time lies in the window.
pub(super) fn x(g: Geometry, at: SongTick) -> f32 {
    g.x(column(at.as_u64()))
}

/// The time at a place in the grid, rounded down.
pub(in crate::app) fn time(column: f64) -> SongTick {
    // The grid has at most u32::MAX columns.
    SongTick::new((column.max(0.) * BAR.as_u64() as f64).floor() as u64)
}

/// The time at `x` in the window.
pub(super) fn time_at(g: Geometry, x: f32) -> SongTick {
    // The edge of a bar belongs to it, also where a pixel is less exact than a tick.
    time(g.column(x + 0.001))
}

/// The bars in view. Without room to tell them apart, some are left out.
pub(in crate::app) fn cells(bars: &SongBars, g: Geometry) -> Vec<RulerCell> {
    const LEAST: f64 = 3.;
    let (first, count) = g.window();
    let least = LEAST / f64::from(g.width());
    let mut cells = Vec::new();
    let mut bar = bars.at(time(first));
    while column(bar.start.as_u64()) < first + count {
        let [start, end] = [bar.start, bar.end].map(|at| column(at.as_u64()));
        cells.push(RulerCell {
            start,
            end,
            beat: 1. / f64::from(bar.meter.denominator.as_u16()),
            label: format!("Bar {}", bar.index + 1),
        });
        bar = bars.first_from(bar.end.max(time(start + least)));
    }
    cells
}

/// A time as bar, beat and tick. Bars and beats count from one.
pub(in crate::app) fn label(bars: &SongBars, at: SongTick) -> String {
    let place = bars.place(at);
    format!("{}.{}.{:03}", place.bar + 1, place.beat + 1, place.ticks)
}

/// Where something starts and ends, and how long it is.
pub(in crate::app) fn interval(bars: &SongBars, start: SongTick, length: u64) -> String {
    let end = SongTick::new(start.as_u64().saturating_add(length));
    let (from, to) = (bars.place(start), bars.place(end));
    let duration = if (from.beat, from.ticks) == (to.beat, to.ticks) {
        let bars = to.bar - from.bar;
        format!("{bars} bar{}", if bars == 1 { "" } else { "s" })
    } else {
        format!("{length} ticks")
    };
    format!(
        "{} → {}  ·  {duration}",
        label(bars, start),
        label(bars, end)
    )
}

/// A time as far into the bar `to` as `at` is into its own. In a bar that is too short for
/// that, it is the start.
pub(super) fn carried(bars: &SongBars, at: SongTick, to: u64) -> SongTick {
    let (within, to) = (at.as_u64() - bars.at(at).start.as_u64(), bars.bar(to));
    let moved = SongTick::new(to.start.as_u64().saturating_add(within));
    if moved < to.end { moved } else { to.start }
}

/// A number of bars as it is read and typed. Six decimals tell every tick of a bar apart.
pub(in crate::app) fn number(bars: f64) -> String {
    ((bars * 1e6).round() / 1e6).to_string()
}

#[cfg(test)]
mod tests;

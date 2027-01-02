//! The meter of the song, in a row of changes that each begin a bar.
mod paint;
use super::{
    changes::{Actions, Change, Row, Step},
    *,
};
use crate::{app::roll::inspector::Kind, document::Error};
use pert_ui::MenuItem;
use perty_project::transport::{Meter, MeterChange, SongBars, Transport};

/// The meters that the menu offers. Others can be typed.
const COMMON: [(u16, u16); 9] = [
    (2, 4),
    (3, 4),
    (4, 4),
    (5, 4),
    (6, 4),
    (5, 8),
    (6, 8),
    (7, 8),
    (12, 8),
];

pub(in crate::app) fn label(meter: Meter) -> String {
    let (beats, unit) = (meter.numerator.as_u16(), meter.denominator.as_u16());
    format!("{beats}/{unit}")
}

/// A meter as it is typed, such as 7/8. Its beats are whole numbers of ticks.
pub(in crate::app) fn parse(text: &str) -> Result<Meter, Error> {
    let read = || {
        let (beats, unit) = text.split_once('/')?;
        let (beats, unit): (u16, u16) = (beats.trim().parse().ok()?, unit.trim().parse().ok()?);
        ((1..=64).contains(&beats) && unit <= 64 && unit.is_power_of_two()).then_some((beats, unit))
    };
    let (beats, unit) = read().ok_or("Use 1–64 beats of 1, 2, 4, 8, 16, 32 or 64, such as 7/8")?;
    Ok(Meter {
        numerator: beats.try_into()?,
        denominator: unit.try_into()?,
    })
}

impl Change for MeterChange {
    const KIND: Kind = Kind::Meter;
    const FIELD: &'static str = "music-meter-beats";
    const ROW: f32 = 22.;
    const STEP: Step = Step::Bar;
    /// The meter stands to the right of its bar line.
    const REACH: (f32, f32) = (4., 32.);
    const PINNED: bool = true;

    fn at(&self) -> SongTick {
        self.at
    }
    fn move_to(&mut self, at: SongTick) {
        self.at = at;
    }
    fn all(transport: &Transport) -> Vec<Self> {
        transport.meter_points()
    }
    fn edit(points: Vec<Self>) -> Op {
        Op::SetMeterPoints(points)
    }
    fn heard(points: &[Self], at: SongTick) -> Result<Self, Error> {
        let last = points.iter().rev().find(|point| point.at <= at);
        let meter = last.ok_or("The song has no meter")?.meter;
        Ok(Self { at, meter })
    }
    /// Those of the song without this change, which makes bars of its own.
    fn bars(points: &[Self], index: usize, song: &SongBars) -> SongBars {
        let mut others = points.to_vec();
        if index == 0 || index >= others.len() {
            return song.clone();
        }
        others.remove(index);
        SongBars::new(others[0].meter, &others)
    }
    fn tuning(&self) -> Option<(f64, (f64, f64))> {
        None
    }
    fn tune(&mut self, _: f64) {}
    fn label(&self) -> String {
        label(self.meter)
    }
    fn row(timeline: &Timeline) -> &Row<Self> {
        &timeline.meter
    }
    fn row_mut(timeline: &mut Timeline) -> &mut Row<Self> {
        &mut timeline.meter
    }
    fn top(_: &Timeline) -> f32 {
        TOP
    }
}

/// The menu of the chosen meter.
pub(super) fn menu(actions: &Actions<MeterChange>) -> Vec<MenuItem> {
    let meters = COMMON.map(|(beats, unit)| {
        let actions = actions.clone();
        let text = format!("{beats}/{unit}");
        MenuItem::new(text.clone(), text.clone(), move |_| {
            let meter = parse(&text).map_err(pert_ui::ApplicationError::from)?;
            actions.change(|point| point.meter = meter)
        })
    });
    actions.menu(MenuItem::submenu("meters", "Meter", meters.into()))
}

#[cfg(test)]
mod tests;

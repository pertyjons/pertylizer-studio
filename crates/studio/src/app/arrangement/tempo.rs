//! The tempo of the song, in a row of points.
mod paint;
use super::{
    changes::{self, Actions, Change, Row, Step},
    *,
};
use crate::{app::roll::inspector::Kind, document::Error};
use pert_ui::MenuItem;
use perty_project::transport::{SongBars, TempoBpm, TempoChange, TempoShape, Transport};

/// What a tempo can be set to. A project can have another one, which stays until it is edited.
pub(in crate::app) fn range(own: TempoBpm) -> (f64, f64) {
    let own = own.as_f64();
    (own.min(20.), own.max(999.))
}

/// A tempo as it is read, with at most two decimals.
pub(in crate::app) fn label(tempo: TempoBpm) -> String {
    ((tempo.as_f64() * 100.).round() / 100.).to_string()
}

pub(in crate::app) const SHAPES: [(TempoShape, &str); 2] = [
    (TempoShape::Step, "Step"),
    (TempoShape::LinearPeriod, "Ramp"),
];

impl Change for TempoChange {
    const KIND: Kind = Kind::Tempo;
    const FIELD: &'static str = "music-tempo-bpm";
    const ROW: f32 = 46.;
    const STEP: Step = Step::Beat;
    const REACH: (f32, f32) = (7., 7.);
    const TUNED: bool = true;
    const PINNED: bool = false;

    fn at(&self) -> SongTick {
        self.at
    }
    fn move_to(&mut self, at: SongTick) {
        self.at = at;
    }
    fn all(transport: &Transport) -> Vec<Self> {
        transport.tempo_points()
    }
    fn edit(points: Vec<Self>) -> Op {
        Op::SetTempoPoints(points)
    }
    /// The tempo at a place, and how it goes on from there.
    fn heard(points: &[Self], at: SongTick) -> Result<Self, Error> {
        let next = points.partition_point(|point| point.at <= at);
        let last = points[..next].last().ok_or("The song has no tempo")?;
        let (bpm, shape) = match (last.shape, points.get(next)) {
            (TempoShape::LinearPeriod, Some(end)) => {
                let [from, at, to] = [last.at, at, end.at].map(|tick| tick.as_u64() as f64);
                let tempo = last.bpm.on_ramp(end.bpm, (at - from) / (to - from))?;
                (tempo, last.shape)
            }
            _ => (last.bpm, TempoShape::Step),
        };
        Ok(Self { at, bpm, shape })
    }
    fn bars(_: &[Self], _: usize, song: &SongBars) -> SongBars {
        song.clone()
    }
    /// A pixel is one beat per minute, also outside the row.
    fn tune(&mut self, from: &Self, up: f32) {
        let (least, most) = range(from.bpm);
        let tempo = from.bpm.as_f64() + f64::from(up).round();
        if let Ok(bpm) = TempoBpm::try_from(tempo.clamp(least, most)) {
            self.bpm = bpm;
        }
    }
    fn label(&self) -> String {
        format!("{} BPM", label(self.bpm))
    }
    fn row(timeline: &Timeline) -> &Row<Self> {
        &timeline.tempo
    }
    fn row_mut(timeline: &mut Timeline) -> &mut Row<Self> {
        &mut timeline.tempo
    }
    fn top(timeline: &Timeline) -> f32 {
        TOP + timeline.meter.height()
    }
}

/// The menu of the chosen tempo.
pub(super) fn menu(tempo: &Actions<TempoChange>) -> Vec<MenuItem> {
    let shapes = SHAPES.map(|(shape, name)| {
        let tempo = tempo.clone();
        MenuItem::new(name, name, move |_| {
            tempo.change(|point| point.shape = shape)
        })
    });
    tempo.menu(MenuItem::submenu(
        "tempo-shape",
        "To the next tempo",
        shapes.into(),
    ))
}

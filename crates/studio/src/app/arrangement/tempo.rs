//! The tempo of the song, in a row of points that is hidden until it is asked for.
mod gesture;
mod paint;
use super::*;
use crate::{components::interval::Geometry, document::Error};
use pert_ui::{ContextMenuController, MenuItem};
use perty_project::transport::{TempoBpm, TempoChange, TempoShape, TransportError};
use std::{cell::OnceCell, rc::Rc};

/// The height of the row.
pub(in crate::app) const ROW: f32 = 46.;

/// The key of the tempo in Inspector.
const TEMPO_FIELD: &str = "music-tempo-bpm";

const REMOVED: &str = "Tempo change removed";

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

pub(in crate::app) fn points(snapshot: &ProjectSnapshot) -> Vec<TempoChange> {
    snapshot.document().data().transport.tempo_points()
}

pub(in crate::app) fn find(snapshot: &ProjectSnapshot, at: SongTick) -> Result<TempoChange, Error> {
    let found = points(snapshot).into_iter().find(|point| point.at == at);
    found.ok_or_else(|| REMOVED.into())
}

/// The edit that changes the point at `at`. It can also give it another place.
pub(in crate::app) fn changed(
    snapshot: &ProjectSnapshot,
    at: SongTick,
    edit: impl FnOnce(&mut TempoChange),
) -> Result<Op, Error> {
    let mut points = points(snapshot);
    let point = points.iter_mut().find(|point| point.at == at);
    let point = point.ok_or(REMOVED)?;
    edit(point);
    let to = point.at;
    if points.iter().filter(|point| point.at == to).count() > 1 {
        return Err("Another tempo change is there".into());
    }
    points.sort_by_key(|point| point.at);
    Ok(Op::SetTempoPoints(points))
}

fn removed(snapshot: &ProjectSnapshot, at: SongTick) -> Result<Op, Error> {
    if at == SongTick::new(0) {
        return Err("The song keeps the tempo that it starts with".into());
    }
    let mut points = points(snapshot);
    points.retain(|point| point.at != at);
    Ok(Op::SetTempoPoints(points))
}

/// The tempo at a place, and how it goes on from there.
fn heard(points: &[TempoChange], at: SongTick) -> Result<(TempoBpm, TempoShape), TransportError> {
    let next = points.partition_point(|point| point.at <= at);
    // The first point is at the start of the song.
    let last = points[..next].last().ok_or(TransportError::ChangeOrder)?;
    match (last.shape, points.get(next)) {
        (TempoShape::LinearPeriod, Some(end)) => {
            let [from, at, to] = [last.at, at, end.at].map(|tick| tick.as_u64() as f64);
            let tempo = last.bpm.on_ramp(end.bpm, (at - from) / (to - from))?;
            Ok((tempo, last.shape))
        }
        _ => Ok((last.bpm, TempoShape::Step)),
    }
}

/// Where a point lies across the timeline.
fn x(g: Geometry, point: &TempoChange) -> f32 {
    g.x(bars(point.at.as_u64()))
}

/// What the row, its menu and its keys do with the chosen point.
#[derive(Clone)]
pub(super) struct Tempo {
    pub marks: marks::Marks,
    pub shown: Signal<bool>,
    /// Opens the menu, which lies around the timeline.
    pub opener: Rc<OnceCell<ContextMenuController>>,
}

impl Tempo {
    fn change(&self, edit: impl FnOnce(&mut TempoChange)) -> Result<(), RuntimeError> {
        if let Some(at) = self.marks.inspector.chosen_tempo()? {
            (self.marks).apply(|snapshot| changed(snapshot, at, edit))?;
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<(), RuntimeError> {
        if let Some(at) = self.marks.inspector.chosen_tempo()?
            && self.marks.apply(|snapshot| removed(snapshot, at))?
        {
            self.marks.inspector.leave_mark()?;
        }
        Ok(())
    }

    /// Opens Inspector at the number.
    pub fn edit(&self, cx: &EventContext) -> Result<(), RuntimeError> {
        match self.marks.inspector.chosen_tempo()? {
            Some(at) => self.marks.edit_field(cx, page_key(at), TEMPO_FIELD),
            None => Ok(()),
        }
    }

    pub fn menu(&self) -> Vec<MenuItem> {
        let (named, gone) = (self.clone(), self.clone());
        let shapes = SHAPES.map(|(shape, name)| {
            let tempo = self.clone();
            MenuItem::new(name, name, move |_| {
                tempo.change(|point| point.shape = shape)
            })
        });
        vec![
            MenuItem::new("edit-tempo", "Edit tempo…", move |cx| named.edit(cx)),
            MenuItem::submenu("tempo-shape", "To the next tempo", shapes.into()),
            MenuItem::separator(),
            MenuItem::new("remove-tempo", "Remove tempo change", move |_| {
                gone.remove()
            }),
        ]
    }
}

pub(in crate::app) fn page_key(at: SongTick) -> String {
    format!("tempo-inspector-{}", at.as_u64())
}

/// The row in the timeline.
pub(super) struct Row {
    pub actions: Tempo,
    pub chosen_signal: ReadSignal<Option<SongTick>>,
    pub chosen: Option<SongTick>,
    pub shown: bool,
    pub points: Vec<TempoChange>,
    pub drag: Option<gesture::Drag>,
}

impl Row {
    pub fn new(actions: Tempo) -> Result<Self, RuntimeError> {
        Ok(Self {
            chosen_signal: actions.marks.inspector.tempo_signal()?,
            chosen: None,
            shown: false,
            points: Vec::new(),
            drag: None,
            actions,
        })
    }

    /// The height that it takes from the tracks.
    pub const fn height(&self) -> f32 {
        if self.shown { ROW } else { 0. }
    }
}

#[cfg(test)]
mod tests;

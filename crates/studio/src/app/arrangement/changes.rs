//! What the tempo and the meter share: each has a row of changes above the tracks, which is
//! hidden until it is asked for. The first one is at the start of the song.
mod gesture;
use super::*;
use crate::{app::roll::inspector::Kind, components::interval::Geometry, document::Error};
use gesture::Drag;
use pert_ui::{ContextMenuController, MenuItem};
use perty_project::transport::{SongBars, Transport};
use std::{cell::OnceCell, marker::PhantomData, rc::Rc};

#[cfg(test)]
pub(super) use gesture::{place, take};

/// A tempo or a meter that begins at a place in the song.
pub(in crate::app) trait Change: Copy + PartialEq + 'static {
    const KIND: Kind;
    /// The key of its value in Inspector.
    const FIELD: &'static str;
    /// The height of its row.
    const ROW: f32;
    const STEP: Step;
    /// How far to the left and to the right of it a press still takes it.
    const REACH: (f32, f32);
    /// Whether the one that is heard at the left edge stands there when it begins out of view.
    const PINNED: bool;

    fn at(&self) -> SongTick;
    fn move_to(&mut self, at: SongTick);
    fn all(transport: &Transport) -> Vec<Self>;
    fn edit(points: Vec<Self>) -> Op;
    /// A change at `at` that alters nothing yet.
    fn heard(points: &[Self], at: SongTick) -> Result<Self, Error>;
    /// The bars that the change at `index` is placed by.
    fn bars(points: &[Self], index: usize, song: &SongBars) -> SongBars;
    /// The value that a drag up or down changes, one for each pixel, and its limits.
    fn tuning(&self) -> Option<(f64, (f64, f64))>;
    fn tune(&mut self, value: f64);
    fn label(&self) -> String;
    fn row(timeline: &Timeline) -> &Row<Self>;
    fn row_mut(timeline: &mut Timeline) -> &mut Row<Self>;
    /// Where its row begins.
    fn top(timeline: &Timeline) -> f32;
}

/// Where a change can begin.
#[derive(Clone, Copy)]
pub(in crate::app) enum Step {
    Beat,
    Bar,
}

impl Step {
    /// The start of the beat or the bar that `at` is in.
    pub fn start(self, bars: &SongBars, at: SongTick) -> SongTick {
        match self {
            Self::Beat => SongTick::new(at.as_u64() - bars.place(at).ticks),
            Self::Bar => bars.at(at).start,
        }
    }

    fn next(self, bars: &SongBars, at: SongTick) -> SongTick {
        match self {
            Self::Beat => bars.next_beat(at),
            Self::Bar => bars.at(at).end,
        }
    }

    /// Where a press at `at` puts a new one: at the nearest beat, or in the bar there.
    pub fn pressed(self, bars: &SongBars, at: SongTick) -> SongTick {
        match self {
            Self::Beat => self.nearest(bars, at),
            Self::Bar => self.start(bars, at),
        }
    }

    pub fn nearest(self, bars: &SongBars, at: SongTick) -> SongTick {
        let (start, next) = (self.start(bars, at), self.next(bars, at));
        if at.as_u64() - start.as_u64() < next.as_u64() - at.as_u64() {
            start
        } else {
            next
        }
    }
}

pub(in crate::app) fn points<C: Change>(snapshot: &ProjectSnapshot) -> Vec<C> {
    C::all(&snapshot.document().data().transport)
}

fn index<C: Change>(points: &[C], at: SongTick) -> Result<usize, Error> {
    let found = points.iter().position(|point| point.at() == at);
    found.ok_or_else(|| format!("{} change removed", C::KIND.title()).into())
}

pub(in crate::app) fn find<C: Change>(s: &ProjectSnapshot, at: SongTick) -> Result<C, Error> {
    let points = points(s);
    Ok(points[index(&points, at)?])
}

/// The edit that changes the one at `at`. It can also give it another place.
pub(in crate::app) fn changed<C: Change>(
    snapshot: &ProjectSnapshot,
    at: SongTick,
    edit: impl FnOnce(&mut C),
) -> Result<Op, Error> {
    let mut points = points(snapshot);
    let index = index(&points, at)?;
    edit(&mut points[index]);
    let to = points[index].at();
    if points.iter().filter(|point| point.at() == to).count() > 1 {
        return Err(format!("Another {} change is there", C::KIND.name()).into());
    }
    points.sort_by_key(C::at);
    Ok(C::edit(points))
}

fn removed<C: Change>(snapshot: &ProjectSnapshot, at: SongTick) -> Result<Op, Error> {
    if at == SongTick::new(0) {
        let name = C::KIND.name();
        return Err(format!("The song keeps the {name} that it starts with").into());
    }
    let mut points = points::<C>(snapshot);
    points.retain(|point| point.at() != at);
    Ok(C::edit(points))
}

/// The bar that is typed for the change at `at`.
pub(in crate::app) fn typed<C: Change>(
    snapshot: &ProjectSnapshot,
    at: SongTick,
    read: impl Fn(&SongBars) -> Result<SongTick, Error>,
) -> Result<SongTick, Error> {
    let transport = &snapshot.document().data().transport;
    // The bar that it has now.
    if read(&transport.bars())? == at {
        return Ok(at);
    }
    let points = C::all(transport);
    let bars = C::bars(&points, index(&points, at)?, &transport.bars());
    let to = read(&bars)?;
    if matches!(C::STEP, Step::Bar) && Step::Bar.start(&bars, to) != to {
        return Err("Use a whole bar".into());
    }
    Ok(to)
}

/// Where one can be taken.
fn stands<C: Change>(g: Geometry, points: &[C], index: usize) -> f32 {
    let at = |index| points.get(index).map(|point: &C| bars::x(g, point.at()));
    let (x, left) = (at(index).unwrap_or(f32::MIN), g.body.x());
    // With room for it before the next one.
    let heard = C::PINNED && at(index + 1).is_none_or(|next| next > left + C::REACH.1);
    if heard { x.max(left) } else { x }
}

/// What the row, its menu and its keys do with the chosen change.
#[derive(Clone)]
pub(super) struct Actions<C> {
    pub marks: marks::Marks,
    pub shown: Signal<bool>,
    /// Opens the menu, which lies around the timeline.
    pub opener: Rc<OnceCell<ContextMenuController>>,
    of: PhantomData<C>,
}

impl<C: Change> Actions<C> {
    pub fn new(ui: &Runtime, marks: &marks::Marks) -> Self {
        // A song with changes shows them from the start.
        let changes = points::<C>(&marks.owner.borrow().core.snapshot()).len() > 1;
        Self {
            marks: marks.clone(),
            shown: ui.signal(changes),
            opener: Rc::default(),
            of: PhantomData,
        }
    }

    fn chosen(&self) -> Result<Option<SongTick>, RuntimeError> {
        self.marks.inspector.chosen_change(C::KIND)
    }

    pub fn change(&self, edit: impl FnOnce(&mut C)) -> Result<(), RuntimeError> {
        if let Some(at) = self.chosen()? {
            (self.marks).apply(|snapshot| changed(snapshot, at, edit))?;
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<(), RuntimeError> {
        if let Some(at) = self.chosen()?
            && self.marks.apply(|snapshot| removed::<C>(snapshot, at))?
        {
            self.marks.inspector.leave_mark()?;
        }
        Ok(())
    }

    /// Opens Inspector at the value.
    pub fn edit(&self, cx: &EventContext) -> Result<(), RuntimeError> {
        match self.chosen()? {
            Some(at) => self.marks.edit_field(cx, C::KIND.page(at), C::FIELD),
            None => Ok(()),
        }
    }

    /// The menu with these values to choose from.
    pub fn menu(&self, values: MenuItem) -> Vec<MenuItem> {
        let (named, gone) = (self.clone(), self.clone());
        let name = C::KIND.name();
        vec![
            MenuItem::new(
                format!("edit-{name}"),
                format!("Edit {name}…"),
                move |cx| named.edit(cx),
            ),
            values,
            MenuItem::separator(),
            MenuItem::new(
                format!("remove-{name}"),
                format!("Remove {name} change"),
                move |_| gone.remove(),
            ),
        ]
    }
}

/// The row in the timeline.
pub(in crate::app) struct Row<C> {
    pub(super) actions: Actions<C>,
    chosen_signal: ReadSignal<Option<SongTick>>,
    chosen: Option<SongTick>,
    pub(super) shown: bool,
    pub(super) points: Vec<C>,
    drag: Option<Drag<C>>,
}

impl<C: Change> Row<C> {
    pub(super) fn new(actions: Actions<C>) -> Result<Self, RuntimeError> {
        Ok(Self {
            chosen_signal: actions.marks.inspector.change_signal(C::KIND)?,
            chosen: None,
            shown: false,
            points: Vec::new(),
            drag: None,
            actions,
        })
    }

    /// The height that it takes from the tracks.
    pub(super) const fn height(&self) -> f32 {
        if self.shown { C::ROW } else { 0. }
    }

    /// Whether the row came or went since the last time.
    pub(super) fn follow(&mut self, cx: &mut UpdateContext) -> Result<bool, RuntimeError> {
        self.chosen = cx.read_paint(&self.chosen_signal)?;
        let shown = cx.read(&self.actions.shown.read_only())?;
        Ok(std::mem::replace(&mut self.shown, shown) != shown)
    }

    /// Whether the chosen one has been removed, also by undo.
    pub(super) fn lost(&self) -> bool {
        (self.chosen).is_some_and(|at| !self.points.iter().any(|point| point.at() == at))
    }

    pub(super) const fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn reset(&mut self) {
        self.drag = None;
    }

    /// The changes as they are, or as a drag would make them, and which one is chosen.
    pub(super) fn drawn(&self) -> (&[C], Option<usize>) {
        match &self.drag {
            Some(drag) => (&drag.points, Some(drag.index)),
            None => {
                let points = &self.points;
                let chosen =
                    (self.chosen).and_then(|at| points.iter().position(|point| point.at() == at));
                (points, chosen)
            }
        }
    }
}

/// A change in view, as its row paints it.
pub(super) struct Shown<'a, C> {
    pub point: &'a C,
    pub x: f32,
    /// Where the next one is, or the edge of the timeline.
    pub end: f32,
    pub chosen: bool,
}

/// The changes that have a part of the timeline in view.
pub(super) fn in_view<C: Change>(
    g: Geometry,
    points: &[C],
    chosen: Option<usize>,
) -> impl Iterator<Item = Shown<'_, C>> {
    let (left, right) = (g.body.x(), g.body.x() + g.body.width());
    let shown = points.iter().enumerate().map(move |(index, point)| Shown {
        point,
        x: bars::x(g, point.at()),
        end: (points.get(index + 1)).map_or(right, |next| bars::x(g, next.at())),
        chosen: chosen == Some(index),
    });
    shown.filter(move |shown| shown.end >= left && shown.x <= right)
}

impl Timeline {
    /// Paints the name and the background of a row, and then its `changes`.
    pub(super) fn paint_row<C: Change>(
        &self,
        p: &mut Painter,
        g: Geometry,
        changes: impl FnOnce(&mut Painter) -> Result<(), DrawError>,
    ) -> Result<(), DrawError> {
        let (top, muted) = (C::top(self), p.color(ColorRole::Muted));
        let name = p.text(C::KIND.title(), None, pert_ui::TextStyle::Caption)?;
        name.paint(p, Point::new(8., top + 3.)?, muted)?;
        let (left, right) = (g.body.x(), g.body.x() + g.body.width());
        let row = Rect::new(left, top, right - left, C::ROW)?;
        p.with_clip(row, |p| -> Result<(), DrawError> {
            p.fill_rect(
                Rect::new(left, top + 1., right - left, C::ROW - 2.)?,
                p.color(ColorRole::SurfaceContainer),
            );
            changes(p)
        })
    }
}

#[cfg(test)]
mod tests;

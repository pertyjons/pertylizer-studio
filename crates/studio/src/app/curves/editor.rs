//! The curve of one lane, over the time ruler that the note editors use.
mod input;
mod inspect;
mod keys;
mod paint;
mod read;
use super::{shape, targets::Scale, *};
use crate::{
    app::playback,
    components::interval::{Geometry, HEADER, IntervalGrid, RulerCell},
    views::module::curve_plot,
};
use pert_ui::component::*;
use perty_project::automation::{AutomationCurve, SongTick};
use std::rc::Rc;

/// Space above and below the curve, so that a handle at either end stays whole.
const INSET: f32 = 9.;
/// A shorter move in pixels is a slip of the hand.
pub(in crate::app) const SLIP: f32 = 3.;
/// A narrower segment shows no handle for its bend.
pub(in crate::app) const BEND_SPAN: f32 = 36.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Handle {
    Knot(usize),
    /// The middle of the segment that starts at this point.
    Bend(usize),
}

struct Drag {
    revision: ProjectRevision,
    lane: AutomationLaneId,
    handle: Handle,
    /// The points that move with the handle.
    group: Group,
    motion: Motion,
    toggle: bool,
    start: Point,
    grid: Geometry,
    /// The points at the press, with a new one already among them.
    origin: Vec<Knot>,
    current: Vec<Knot>,
    created: bool,
    /// It has left its place, so it is no click.
    away: bool,
}

#[derive(PartialEq)]
struct Inputs {
    revision: ProjectRevision,
    subject: Subject,
    lane: Option<AutomationLaneId>,
}

/// The lane on screen.
struct Plot {
    owner: Owner,
    lane: Lane,
    scale: Scale,
    name: String,
}

pub(super) struct Editor {
    curves: Curves,
    warning: ReadSignal<Message>,
    logged: Message,
    sheet: Sheet,
    audition: Rc<playback::Controller>,
    position: ReadSignal<Option<SongTick>>,
    follow: Signal<bool>,
    /// The selected clip, which a pattern's playhead prefers.
    reference: ReadSignal<Option<PlacementId>>,
    playhead: Option<TickSpan>,
    inputs: Option<Inputs>,
    plot: Result<Plot, String>,
    /// Where the owner has clips, in columns.
    clips: Vec<(f64, f64)>,
    color: Option<Color>,
    columns: u32,
    /// The bars of the song, or of 4/4 in a pattern.
    bars: SongBars,
    /// The last time that a point can have.
    end: TickSpan,
    snap: TickSpan,
    selected: Group,
    hovered: Option<Handle>,
    drag: Option<Drag>,
    /// The rectangle that selects points, from corner to corner.
    band: Option<(Point, Point, Geometry)>,
    /// Where the pointer is over the panel. Copied points go there.
    pointer: Option<Point>,
    grid: IntervalGrid,
    tip: pert_ui::DragTooltip,
}

impl Editor {
    pub fn new(
        ui: &Runtime,
        session: &Session,
        curves: Curves,
        sheet: Sheet,
        follow: Signal<bool>,
        grid: IntervalGrid,
        warning: ReadSignal<Message>,
    ) -> Result<Self, RuntimeError> {
        Ok(Self {
            warning,
            logged: Message::default(),
            sheet,
            audition: session.audition.clone(),
            position: session.audition.position(),
            follow,
            reference: session.nav.objects.placement()?,
            playhead: None,
            inputs: None,
            plot: Err(String::new()),
            clips: Vec::new(),
            color: None,
            columns: 16,
            bars: SongBars::default(),
            end: BAR,
            snap: crate::app::phrase::STEP,
            selected: Group::new(),
            hovered: None,
            drag: None,
            band: None,
            pointer: None,
            grid,
            tip: pert_ui::DragTooltip::new(ui),
            curves,
        })
    }

    /// The points on screen, with those that a drag moves.
    fn points(&self) -> &[Knot] {
        match (&self.drag, &self.plot) {
            (Some(drag), _) => &drag.current,
            (None, Ok(plot)) => &plot.lane.points,
            (None, Err(_)) => &[],
        }
    }

    fn value_height(g: Geometry) -> f32 {
        (g.body.height() - 2. * INSET).max(1.)
    }

    fn y(g: Geometry, value: f32) -> f32 {
        let height = Self::value_height(g);
        g.body.y() + INSET + (1. - value) * height
    }

    fn level(g: Geometry, y: f32) -> f32 {
        let height = Self::value_height(g);
        1. - (y - g.body.y() - INSET) / height
    }

    /// The snap position nearest to a place on the curve, where a new point can go.
    fn time_at(&self, g: Geometry, at: Point) -> TickSpan {
        let ticks = self.sheet.ticks(g.column(at.x()));
        self.steps().nearest(ticks).min(self.end)
    }

    const fn steps(&self) -> lane::Snap<'_> {
        lane::Snap {
            step: self.snap,
            bars: Some(&self.bars),
        }
    }

    /// The parts of the ruler that are in view.
    fn cells(&self, g: Geometry) -> Vec<RulerCell> {
        match self.sheet.label {
            Some(label) => g.cells(|column| label(column, g.width())),
            None => crate::app::arrangement::cells(&self.bars, g),
        }
    }

    fn place(&self, g: Geometry, point: &Knot) -> Result<Point, pert_ui::GeometryError> {
        let x = g.x(self.sheet.column(point.at));
        Point::new(x, Self::y(g, shape::level(point)))
    }

    /// The handle that bends the segment after `index`, where it has room for one.
    fn bend(&self, g: Geometry, index: usize) -> Result<Option<Point>, pert_ui::GeometryError> {
        let points = self.points();
        if self.plot.as_ref().is_ok_and(|plot| plot.scale.stepped()) {
            return Ok(None);
        }
        let (Some(from), Some(to)) = (points.get(index), points.get(index + 1)) else {
            return Ok(None);
        };
        let (left, right) = (self.place(g, from)?.x(), self.place(g, to)?.x());
        if right - left < BEND_SPAN || !shape::bends(from, to) {
            return Ok(None);
        }
        let y = Self::y(g, shape::value(from, to, 0.5));
        Ok(Some(Point::new((left + right) / 2., y)?))
    }

    fn hit(&self, g: Geometry, at: Point) -> Result<Option<Handle>, RuntimeError> {
        if !g.body.contains(at) {
            return Ok(None);
        }
        let points = self.points();
        let places = (points.iter().map(|point| self.place(g, point)))
            .collect::<Result<Vec<_>, pert_ui::GeometryError>>()?;
        if let Some(index) = curve_plot::nearest(&places, at) {
            return Ok(Some(Handle::Knot(index)));
        }
        let mut bends = Vec::new();
        for index in 0..points.len() {
            if let Some(place) = self.bend(g, index)? {
                bends.push((index, place));
            }
        }
        let places: Vec<_> = bends.iter().map(|(_, place)| *place).collect();
        Ok(curve_plot::nearest(&places, at)
            .and_then(|nearest| bends.get(nearest))
            .map(|(index, _)| Handle::Bend(*index)))
    }

    /// A position in the song, as bar, beat and sixteenth.
    fn time(&self, at: TickSpan) -> String {
        let sixteenth = SongTick::TICKS_PER_QUARTER / 4;
        let place = self.bars.place(SongTick::new(at.as_u64()));
        let mut text = format!(
            "{}.{}.{}",
            place.bar + 1,
            place.beat + 1,
            place.ticks / sixteenth + 1
        );
        let rest = place.ticks % sixteenth;
        if rest > 0 {
            text.push_str(&format!(" + {rest}"));
        }
        text
    }

    fn follow_inputs(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.curves.editor.replace(Some(cx.id()));
        self.snap = cx.read(&self.curves.snap.read_only())?;
        let inputs = Inputs {
            revision: cx.read(&self.curves.revision)?,
            subject: cx.read(&self.curves.subject)?,
            lane: cx.read(&self.curves.lane.read_only())?,
        };
        let picked = cx.read_paint(&self.curves.picked.read_only())?;
        if self.inputs.as_ref() != Some(&inputs) {
            self.read_lane(&inputs)?;
            self.inputs = Some(inputs);
            self.input_reset();
            cx.cancel_input();
            cx.request_layout();
        }
        // The selected pattern decides where the song is on this sheet.
        let reference = cx.read_paint(&self.reference)?;
        let song = cx.read_paint(&self.position)?;
        self.playhead = match self.inputs.as_ref().map(|inputs| inputs.subject) {
            Some(Subject::Pattern(Some(id))) => cx
                .read_paint(&self.audition.loop_position())?
                .filter(|(pattern, ..)| *pattern == id)
                .map(|(.., tick)| TickSpan::new(tick.as_u64()))
                .or_else(|| song.and_then(|at| self.heard(at, reference))),
            _ => song.and_then(|at| self.heard(at, reference)),
        };
        if matches!(self.sheet.anchor, FollowAnchor::Pattern)
            && cx.read_paint(&self.follow.read_only())?
            && cx.motion() != pert_ui::MotionPreference::Reduced
            && let Some(at) = self.playhead
            && self.drag.is_none()
            && self.band.is_none()
            && !self.grid.panning()
        {
            self.grid.follow(self.sheet.column(at), self.sheet.anchor)?;
        }
        self.selected =
            (self.plot.as_ref()).map_or_else(|_| Group::new(), |plot| picked.within(&plot.lane));
        Ok(())
    }
}

impl Component for Editor {
    fn take_children(&mut self) -> Vec<Element> {
        vec![self.tip.panel()]
    }
    fn child_surface(&self, key: &str) -> Option<SurfaceKind> {
        (key == "drag-tip").then_some(SurfaceKind::Tooltip)
    }
    fn child_visible(&self, _: &str) -> bool {
        self.tip.is_visible()
    }
    fn dismiss_surface(
        &mut self,
        cx: &mut EventContext,
        why: SurfaceDismissal,
    ) -> Result<(), RuntimeError> {
        if why == SurfaceDismissal::Escape {
            self.cancel_input(cx);
        } else {
            self.tip.dismiss(cx);
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let warning = self.warning.get()?;
        if self.logged != warning {
            self.curves.message.record(&warning);
            self.logged = warning;
        }
        self.grid.notified(cx)
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        // Derived notices are read during update. Only events may write to Console.
        if cx.read(&self.warning)? != self.logged {
            cx.notifier().request();
        }
        self.grid.sync(cx)?;
        self.follow_inputs(cx)
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(560., HEIGHT)?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let (width, height) = (size.width() - self.sheet.left, size.height() - HEADER);
        let body = if self.plot.is_ok() && width >= 60. && height >= 40. {
            Some(Rect::new(self.sheet.left, HEADER, width, height)?)
        } else {
            None
        };
        self.grid
            .sheet(body, self.columns, 1, height.max(1.), self.sheet.window)?;
        self.tip.arrange(cx, 0, size)
    }
    fn focusable(&self) -> bool {
        true
    }
    fn input_reset(&mut self) {
        self.tip.reset();
        self.drag = None;
        self.band = None;
        self.hovered = None;
        self.grid.reset_input();
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.tip.finish(cx);
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }
    fn focus_lost(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.cancel_input(cx);
        Ok(())
    }
    fn cursor(&self, _: Point) -> Option<CursorIcon> {
        match self.drag.as_ref().map(|drag| drag.handle).or(self.hovered) {
            Some(Handle::Knot(_)) => Some(CursorIcon::Move),
            Some(Handle::Bend(_)) => Some(CursorIcon::ResizeVertical),
            None => self.grid.panning().then_some(CursorIcon::Grabbing),
        }
    }
    fn inspect(&self) -> ComponentDetails {
        self.inspect_curve()
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        self.curve_key(cx, event, keyboard)
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        self.pointer_gesture(cx, event)
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        self.paint_curve(p)
    }
}

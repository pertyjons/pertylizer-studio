//! The curve of one lane, over the time ruler that the note editors use.
mod input;
mod inspect;
mod paint;
use super::{shape, targets::Scale, *};
use crate::{
    app::{arrangement::regular_meter, playback},
    components::interval::{Geometry, HEADER, IntervalGrid},
    views::module::curve_plot,
};
use pert_ui::component::*;
use perty_project::automation::{AutomationCurve, SongTick};
use std::rc::Rc;

/// Space above and below the curve, so that a handle at either end stays whole.
const INSET: f32 = 9.;
/// A narrower segment shows no handle for its bend.
const BEND_WIDTH: f32 = 36.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Knot(usize),
    /// The middle of the segment that starts at this point.
    Bend(usize),
}

struct Drag {
    revision: ProjectRevision,
    lane: AutomationLaneId,
    handle: Handle,
    start: Point,
    grid: Geometry,
    /// The points at the press, with a new one already among them.
    origin: Vec<Knot>,
    current: Vec<Knot>,
    created: bool,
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
    sheet: Sheet,
    audition: Rc<playback::Controller>,
    position: ReadSignal<Option<SongTick>>,
    follow: Signal<bool>,
    playhead: Option<TickSpan>,
    inputs: Option<Inputs>,
    plot: Result<Plot, String>,
    /// Where the owner has clips, in columns.
    clips: Vec<(f64, f64)>,
    color: Option<Color>,
    columns: u32,
    snap: TickSpan,
    selected: Option<usize>,
    hovered: Option<Handle>,
    drag: Option<Drag>,
    grid: IntervalGrid,
    tip: pert_ui::DragTooltip,
}

impl Editor {
    pub fn new(ui: &Runtime, session: &Session, curves: Curves, follow: Signal<bool>) -> Self {
        Self {
            sheet: SONG,
            audition: session.audition.clone(),
            position: session.audition.position(),
            follow,
            playhead: None,
            inputs: None,
            plot: Err(String::new()),
            clips: Vec::new(),
            color: None,
            columns: 16,
            snap: crate::app::phrase::STEP,
            selected: None,
            hovered: None,
            drag: None,
            grid: IntervalGrid::default(),
            tip: pert_ui::DragTooltip::new(ui),
            curves,
        }
    }

    /// The points on screen, with those that a drag moves.
    fn points(&self) -> &[Knot] {
        match (&self.drag, &self.plot) {
            (Some(drag), _) => &drag.current,
            (None, Ok(plot)) => &plot.lane.points,
            (None, Err(_)) => &[],
        }
    }

    /// The last time that a point can have.
    fn end(&self) -> TickSpan {
        TickSpan::new(u64::from(self.columns) * self.sheet.unit.as_u64())
    }

    fn y(g: Geometry, value: f32) -> f32 {
        let height = (g.body.height() - 2. * INSET).max(1.);
        g.body.y() + INSET + (1. - value) * height
    }

    fn level(g: Geometry, y: f32) -> f32 {
        let height = (g.body.height() - 2. * INSET).max(1.);
        1. - (y - g.body.y() - INSET) / height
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
        if right - left < BEND_WIDTH || !shape::bends(from, to) {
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
    fn time(at: TickSpan) -> String {
        let beat = BAR.as_u64() / 4;
        let sixteenth = beat / 4;
        let ticks = at.as_u64();
        let mut text = format!(
            "{}.{}.{}",
            ticks / BAR.as_u64() + 1,
            ticks % BAR.as_u64() / beat + 1,
            ticks % beat / sixteenth + 1
        );
        let rest = ticks % sixteenth;
        if rest > 0 {
            text.push_str(&format!(" + {rest}"));
        }
        text
    }

    fn follow_inputs(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.playhead = cx
            .read_paint(&self.position)?
            .map(|at| TickSpan::new(at.as_u64()));
        if cx.read_paint(&self.follow.read_only())?
            && cx.motion() != pert_ui::MotionPreference::Reduced
            && let Some(at) = self.playhead
            && self.drag.is_none()
            && !self.grid.panning()
        {
            self.grid.reveal(self.sheet.column(at))?;
        }
        self.snap = cx.read(&self.curves.snap.read_only())?;
        let inputs = Inputs {
            revision: cx.read(&self.curves.revision)?,
            subject: cx.read(&self.curves.subject)?,
            lane: cx.read(&self.curves.lane.read_only())?,
        };
        let point = cx.read_paint(&self.curves.point.read_only())?;
        if self.inputs.as_ref() != Some(&inputs) {
            self.read_lane(&inputs)?;
            self.inputs = Some(inputs);
            self.input_reset();
            cx.cancel_input();
            cx.request_layout();
        }
        self.selected = match (&self.plot, point) {
            (Ok(plot), Some((lane, at))) if plot.lane.id == lane => {
                plot.lane.points.iter().position(|point| point.at == at)
            }
            _ => None,
        };
        Ok(())
    }

    fn read_lane(&mut self, inputs: &Inputs) -> Result<(), RuntimeError> {
        let snapshot = self.curves.snapshot();
        let data = snapshot.document().data();
        self.clips.clear();
        self.color = None;
        if !regular_meter(&snapshot) {
            self.plot = Err("Automation requires a constant 4/4 meter".into());
            return Ok(());
        }
        self.plot = Err("Select a track or a clip".into());
        let Some(shown) = Curves::shown(&snapshot, inputs.subject, inputs.lane) else {
            return Ok(());
        };
        let Owner::Track(id) = shown.owner;
        let mut end = 0;
        for placement in &data.placements {
            let Placement::Pattern(clip) = placement else {
                continue;
            };
            let pattern = data.patterns.iter().find(|p| p.id == clip.pattern);
            let Some(length) = clip
                .length_override
                .map(TickSpan::as_u64)
                .or_else(|| pattern.map(|pattern| pattern.length.as_u64()))
            else {
                continue;
            };
            let stop = clip.start.as_u64().saturating_add(length);
            end = end.max(stop);
            if clip.track == id {
                self.clips.push((
                    self.sheet.column(TickSpan::new(clip.start.as_u64())),
                    self.sheet.column(TickSpan::new(stop)),
                ));
            }
        }
        if let Some(perty_project::document::Track::Instrument(track)) =
            data.tracks.iter().find(|track| track.id() == id)
        {
            let [r, g, b, _] = track.metadata.color.as_rgba();
            self.color = Some(Color::from_srgb8(r, g, b, 255));
        }
        let Some(lane) = shown.lane() else {
            self.plot = Err("Add a lane to automate this track".into());
            return Ok(());
        };
        let last = (shown.lanes.iter())
            .filter_map(|lane| lane.points.last())
            .map(|point| point.at.as_u64())
            .max();
        let bars = end
            .max(last.unwrap_or_default())
            .div_ceil(self.sheet.unit.as_u64());
        // As long as the timeline above, which leaves room after the last clip.
        self.columns = u32::try_from(bars)
            .unwrap_or(u32::MAX)
            .saturating_add(12)
            .max(16);
        let sections = match targets::sections(&snapshot, shown.owner) {
            Ok(sections) => sections,
            Err(error) => {
                self.plot = Err(error.to_string());
                return Ok(());
            }
        };
        let scale = match targets::standing(&snapshot, &sections, &lane.target) {
            Ok((scale, _)) => scale,
            Err(error) => {
                self.plot = Err(error.to_string());
                return Ok(());
            }
        };
        self.plot = Ok(Plot {
            owner: shown.owner,
            scale,
            name: targets::name(&sections, &lane.target),
            lane: lane.clone(),
        });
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
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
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

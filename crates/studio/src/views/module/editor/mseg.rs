//! A multi-segment envelope: its active segments, sustain point and loop.
mod input;
mod paint;
use super::native::{Native, Typed, differs, index};
use super::{Commit, Fields, Slot, graph};
use pert_ui::GeometryError;
use pert_ui::component::*;
use perty_core::units::Seconds;
use perty_project::authoring::revision::ExpectedRevision;
use perty_project::native::{AuthoredSeconds, CurveShape, MsegActiveCount, MsegSegmentSlot};
use perty_project::sampling::UnitValue;
use std::cell::Cell;

pub(super) const HELP: &str = "Drag a node to set its segment's level and where it ends; \
the next segment gives up or takes the time. Drag a hollow handle up or down to bend a \
segment. The curve shows how V2 moves between the two levels.";

#[derive(Clone)]
struct Segment {
    time: Typed<AuthoredSeconds>,
    level: Typed<UnitValue>,
    curve: Typed<CurveShape>,
}

/// A segment's time, level and bend, as the document holds them.
#[derive(Clone, Copy, Debug)]
struct Shape {
    time: AuthoredSeconds,
    level: UnitValue,
    curve: CurveShape,
}

/// Where a slot sits among the segments.
fn position(slot: MsegSegmentSlot) -> usize {
    usize::from(slot.as_u8())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Node(usize),
    Bend(usize),
}

impl Target {
    /// The segment a node ends or a bend shapes.
    fn index(self) -> usize {
        match self {
            Self::Node(index) | Self::Bend(index) => index,
        }
    }
}

struct Drag {
    target: Target,
    start: Point,
    origin: Vec<Shape>,
    scale: f32,
    current: Vec<Shape>,
    revision: ExpectedRevision,
}

pub(super) struct Mseg {
    segments: Vec<Segment>,
    count: Slot<i64>,
    sustain: Slot<i64>,
    looping: Slot<bool>,
    loop_start: Slot<i64>,
    loop_end: Slot<i64>,
    commit: Commit,
    columns: usize,
    /// Empty until the first update has read the fields.
    shapes: Vec<Shape>,
    active: Option<MsegActiveCount>,
    /// The sustain segment and the loop, when they take effect.
    marks: (
        Option<MsegSegmentSlot>,
        Option<(MsegSegmentSlot, MsegSegmentSlot)>,
    ),
    /// The longest time each segment's dial admits.
    longest: Vec<AuthoredSeconds>,
    size: Cell<Size>,
    hovered: Option<Target>,
    drag: Option<Drag>,
    tip: pert_ui::DragTooltip,
}

/// The native MSEG bend over a segment's phase. Zero is straight.
fn bend(curve: f32, t: f32) -> f32 {
    if curve > 0.0 {
        t.powf(1.0 + 4.0 * curve)
    } else if curve < 0.0 {
        1.0 - (1.0 - t).powf(1.0 - 4.0 * curve)
    } else {
        t
    }
}

impl Mseg {
    pub fn new(
        fields: &Fields<'_>,
        commit: Commit,
        columns: usize,
        ui: &pert_ui::Runtime,
    ) -> Option<Self> {
        let segments: Vec<Segment> = (0..16)
            .map_while(|index| {
                Some(Segment {
                    time: fields.typed(&format!("segments/{index}/time"))?,
                    level: fields.typed(&format!("segments/{index}/level"))?,
                    curve: fields.typed(&format!("segments/{index}/curve"))?,
                })
            })
            .collect();
        (!segments.is_empty()).then_some(())?;
        Some(Self {
            count: fields.integer("active_count")?,
            sustain: fields.integer("sustain_segment")?,
            looping: fields.switch("loop_enabled")?,
            loop_start: fields.integer("loop_start")?,
            loop_end: fields.integer("loop_end")?,
            shapes: Vec::new(),
            segments,
            commit,
            columns,
            active: None,
            marks: (None, None),
            longest: Vec::new(),
            size: Cell::new(Size::ZERO),
            hovered: None,
            drag: None,
            tip: pert_ui::DragTooltip::new(ui),
        })
    }

    /// How many segments play.
    fn active(&self) -> usize {
        self.active
            .map_or(0, |count| usize::from(count.as_u8()))
            .min(self.shapes.len())
    }

    fn shown(&self) -> &[Shape] {
        self.drag
            .as_ref()
            .map_or(&self.shapes, |drag| &drag.current)
    }

    fn scale(&self, shapes: &[Shape], plot: Rect) -> f32 {
        if let Some(drag) = &self.drag {
            return drag.scale;
        }
        let total: f32 = shapes
            .iter()
            .take(self.active())
            .map(|s| s.time.control())
            .sum();
        plot.width() / total.max(0.001)
    }

    /// Where each active segment ends, after a start at level zero.
    fn nodes(&self, shapes: &[Shape]) -> Result<Vec<Point>, GeometryError> {
        let plot = graph::area(self.size.get())?;
        let scale = self.scale(shapes, plot);
        let bottom = plot.y() + plot.height();
        let mut x = plot.x();
        let mut nodes = vec![Point::new(x, bottom)?];
        for shape in shapes.iter().take(self.active()) {
            x += shape.time.control() * scale;
            nodes.push(Point::new(
                x,
                bottom - shape.level.control() * plot.height(),
            )?);
        }
        Ok(nodes)
    }

    /// The point halfway through each segment's phase, on its curve.
    fn bends(&self, shapes: &[Shape], nodes: &[Point]) -> Result<Vec<Point>, GeometryError> {
        nodes
            .windows(2)
            .zip(shapes)
            .map(|(pair, shape)| {
                let (from, to) = (pair[0], pair[1]);
                Point::new(
                    (from.x() + to.x()) / 2.0,
                    from.y() + (to.y() - from.y()) * bend(shape.curve.control(), 0.5),
                )
            })
            .collect()
    }

    fn hit(&self, at: Point) -> Result<Option<Target>, GeometryError> {
        let shapes = self.shown();
        let nodes = self.nodes(shapes)?;
        if let Some(index) = graph::nearest(&nodes[1..], at) {
            return Ok(Some(Target::Node(index)));
        }
        Ok(graph::nearest(&self.bends(shapes, &nodes)?, at).map(Target::Bend))
    }

    fn dragged(&self, drag: &Drag, at: Point) -> Result<Vec<Shape>, RuntimeError> {
        let plot = graph::area(self.size.get())?;
        let mut shapes = drag.origin.clone();
        let (Some(shape), Some(segment)) = (
            drag.origin.get(drag.target.index()),
            self.segments.get(drag.target.index()),
        ) else {
            return Ok(shapes);
        };
        match drag.target {
            Target::Node(index) => {
                let moved = (at.x() - drag.start.x()) / drag.scale;
                let longest =
                    |slot: usize| self.longest.get(slot).map_or(f32::MAX, |l| l.control());
                let own = shape.time.control();
                // The next active segment gives up the time, so later nodes stay.
                let next = drag
                    .origin
                    .get(index + 1)
                    .filter(|_| index + 1 < self.active())
                    .zip(self.segments.get(index + 1));
                let (mut lowest, mut highest) = (-own, longest(index) - own);
                if let Some((next, _)) = next {
                    lowest = lowest.max(next.time.control() - longest(index + 1));
                    highest = highest.min(next.time.control());
                }
                // Holding still keeps both times as authored.
                let moved = moved.clamp(lowest.min(0.0), highest.max(0.0));
                shapes[index].time = segment.time.value(own + moved)?;
                if let Some((next, field)) = next {
                    shapes[index + 1].time = field.time.value(next.time.control() - moved)?;
                }
                // Relative to the press, so a grab beside a node does not jump it.
                let level = shape.level.control() + (drag.start.y() - at.y()) / plot.height();
                shapes[index].level = segment.level.value(level.clamp(0.0, 1.0))?;
            }
            Target::Bend(index) => {
                let previous = index
                    .checked_sub(1)
                    .and_then(|i| drag.origin.get(i))
                    .map_or(0.0, |shape| shape.level.control());
                let rising = shape.level.control() >= previous;
                let up = (drag.start.y() - at.y()) / plot.height() * 2.0;
                let curve = shape.curve.control() + if rising { -up } else { up };
                shapes[index].curve = segment.curve.value(curve.clamp(-1.0, 1.0))?;
            }
        }
        Ok(shapes)
    }

    fn readout(active: Option<Target>, shapes: &[Shape]) -> Option<String> {
        match active {
            Some(Target::Node(index)) => shapes.get(index).map(|shape| {
                format!(
                    "Segment {} · {} · {:.0}%",
                    index + 1,
                    graph::seconds(shape.time.as_seconds()),
                    shape.level.control() * 100.0
                )
            }),
            Some(Target::Bend(index)) => shapes.get(index).map(|shape| {
                format!(
                    "Segment {} curve {:+.0}%",
                    index + 1,
                    shape.curve.control() * 100.0
                )
            }),
            None => None,
        }
    }

    fn finish(&mut self) -> Result<(), RuntimeError> {
        let Some(drag) = self.drag.take() else {
            return Ok(());
        };
        let mut fields = Vec::new();
        for ((segment, before), after) in self.segments.iter().zip(&drag.origin).zip(&drag.current)
        {
            if differs(before.time, after.time) {
                fields.push(segment.time.write(after.time)?);
            }
            if differs(before.level, after.level) {
                fields.push(segment.level.write(after.level)?);
            }
            if differs(before.curve, after.curve) {
                fields.push(segment.curve.write(after.curve)?);
            }
        }
        self.commit.send(fields, drag.revision)
    }
}

impl Component for Mseg {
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
    fn input_reset(&mut self) {
        self.drag = None;
        self.hovered = None;
        self.tip.reset();
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let mut shapes = Vec::with_capacity(self.segments.len());
        let mut longest = Vec::with_capacity(self.segments.len());
        for segment in &self.segments {
            shapes.push(Shape {
                time: segment.time.read(cx)?,
                level: segment.level.read(cx)?,
                curve: segment.curve.read(cx)?,
            });
            longest.push(segment.time.maximum()?);
        }
        self.shapes = shapes;
        self.longest = longest;
        self.active = Some(index::<MsegActiveCount>(&self.count, cx)?);
        let active = self.active();
        let sustain = index::<MsegSegmentSlot>(&self.sustain, cx)?;
        let looped = if self.looping.read(cx)? {
            let start = index::<MsegSegmentSlot>(&self.loop_start, cx)?;
            let end = index::<MsegSegmentSlot>(&self.loop_end, cx)?;
            // An inverted loop, or one with an inactive end, is valid authored
            // intent that does not run; draw none rather than a different loop.
            (start <= end && position(end) < active).then_some((start, end))
        } else {
            None
        };
        self.marks = ((position(sustain) < active).then_some(sustain), looped);
        Ok(())
    }

    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let width = super::width(cx, self.columns);
        Ok(Size::new(width, (width * 0.42).clamp(120.0, 190.0))?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(size);
        self.tip.arrange(cx, 0, size)
    }

    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        self.pointer_gesture(cx, event)
    }

    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.tip.finish(cx);
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }

    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        self.paint_curve(painter)
    }

    fn inspect(&self) -> ComponentDetails {
        let shapes = self.shown();
        let describe = |shape: &Shape| {
            format!(
                "{}/{}/{}",
                shape.time.control(),
                shape.level.control(),
                shape.curve.control()
            )
        };
        let segments: Vec<String> = shapes.iter().take(self.active()).map(describe).collect();
        super::details(
            "Multi-segment envelope",
            HELP,
            None,
            &[
                ("segments", segments.join(" ")),
                (
                    "loop",
                    self.marks
                        .1
                        .map(|(start, end)| format!("{}-{}", position(start), position(end)))
                        .unwrap_or_default(),
                ),
                (
                    "nodes",
                    self.nodes(shapes)
                        .map(|nodes| super::points(&nodes[1..]))
                        .unwrap_or_default(),
                ),
                (
                    "bends",
                    self.nodes(shapes)
                        .and_then(|nodes| self.bends(shapes, &nodes))
                        .map(|bends| super::points(&bends))
                        .unwrap_or_default(),
                ),
            ],
        )
    }
}

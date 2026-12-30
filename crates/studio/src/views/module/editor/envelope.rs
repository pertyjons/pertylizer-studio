//! An ADSR envelope drawn as V2 plays it (ADR-0105), with its four stage
//! handles and three curve bend handles.
mod input;
mod paint;
use super::native::{Native, Typed, differs};
use super::{Commit, Fields, graph};
use pert_ui::GeometryError;
use pert_ui::component::*;
use perty_core::units::Seconds;
use perty_project::authoring::revision::ExpectedRevision;
use perty_project::native::{AuthoredSeconds, CurveShape, TimeMultiplier};
use perty_project::sampling::UnitValue;
use std::cell::Cell;

pub(super) const HELP: &str = "Drag A and R for their times, D for decay time and sustain level, \
S for the sustain level, and a hollow handle up or down to bend its stage. V2 plays \
exact-duration power curves (ADR-0105) scaled by Time scale.";

/// The share of the width the sustain plateau takes, whatever the times.
const PLATEAU: f32 = 0.2;

/// ADR-0105 power-curve progress law over normalized segment progress `t` in `[0, 1]`.
/// Zero is linear; positive bends toward a slow start and fast finish; negative
/// bends toward a fast start and slow finish.
fn shape_progress(t: f32, curve: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c = curve.clamp(-1.0, 1.0);
    if c > 0.0 {
        t.powf(1.0 + 4.0 * c)
    } else if c < 0.0 {
        1.0 - (1.0 - t).powf(1.0 + 4.0 * (-c))
    } else {
        t
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Attack,
    Decay,
    Sustain,
    Release,
}

const HANDLES: [Handle; 4] = [
    Handle::Attack,
    Handle::Decay,
    Handle::Sustain,
    Handle::Release,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Handle(Handle),
    /// Attack (0), decay (1), or release (2) curve bend handle.
    Bend(usize),
}

/// Attack, decay, sustain, release and their ADR-0105 curves, as the document holds them.
#[derive(Clone, Copy, Debug)]
struct Stages {
    attack: AuthoredSeconds,
    decay: AuthoredSeconds,
    sustain: UnitValue,
    release: AuthoredSeconds,
    curves: [CurveShape; 3],
}

impl Stages {
    /// Attack, decay and release together: every timed stage.
    fn timed(self) -> f32 {
        self.attack.control() + self.decay.control() + self.release.control()
    }
}

struct Drag {
    target: Target,
    start: Point,
    origin: Stages,
    /// Pixels per second when the drag began. Holding it keeps the handle
    /// under the pointer while the other stages would rescale.
    scale: f32,
    current: Stages,
    revision: ExpectedRevision,
}

pub(super) struct Envelope {
    attack: Typed<AuthoredSeconds>,
    decay: Typed<AuthoredSeconds>,
    sustain: Typed<UnitValue>,
    release: Typed<AuthoredSeconds>,
    curves: [Typed<CurveShape>; 3],
    time_scale: Typed<TimeMultiplier>,
    commit: Commit,
    columns: usize,
    /// None until the first update has read the fields.
    stages: Option<Stages>,
    scale_factor: Option<TimeMultiplier>,
    /// The longest time each timed stage's dial admits.
    longest: [Option<AuthoredSeconds>; 3],
    size: Cell<Size>,
    hovered: Option<Target>,
    drag: Option<Drag>,
    tip: pert_ui::DragTooltip,
}

impl Envelope {
    pub fn new(
        fields: &Fields<'_>,
        commit: Commit,
        columns: usize,
        ui: &pert_ui::Runtime,
    ) -> Option<Self> {
        Some(Self {
            attack: fields.typed("attack")?,
            decay: fields.typed("decay")?,
            sustain: fields.typed("sustain")?,
            release: fields.typed("release")?,
            curves: [
                fields.typed("attack_curve")?,
                fields.typed("decay_curve")?,
                fields.typed("release_curve")?,
            ],
            time_scale: fields.typed("time_scale")?,
            commit,
            columns,
            stages: None,
            scale_factor: None,
            longest: [None; 3],
            size: Cell::new(Size::ZERO),
            hovered: None,
            drag: None,
            tip: pert_ui::DragTooltip::new(ui),
        })
    }

    fn shown(&self) -> Option<Stages> {
        self.drag.as_ref().map(|drag| drag.current).or(self.stages)
    }

    fn scale(&self, stages: Stages, plot: Rect) -> f32 {
        if let Some(drag) = &self.drag {
            return drag.scale;
        }
        plot.width() * (1.0 - PLATEAU) / stages.timed().max(0.001)
    }

    /// The start, the peak, the end of decay, the end of sustain and the end
    /// of release.
    fn points(&self, stages: Stages) -> Result<[Point; 5], GeometryError> {
        let plot = graph::area(self.size.get())?;
        let scale = self.scale(stages, plot);
        let bottom = plot.y() + plot.height();
        let level = bottom - stages.sustain.control() * plot.height();
        let peak = plot.x() + stages.attack.control() * scale;
        let decayed = peak + stages.decay.control() * scale;
        let held = decayed + plot.width() * PLATEAU;
        Ok([
            Point::new(plot.x(), bottom)?,
            Point::new(peak, plot.y())?,
            Point::new(decayed, level)?,
            Point::new(held, level)?,
            Point::new(held + stages.release.control() * scale, bottom)?,
        ])
    }

    /// Where each stage handle sits. Sustain sits in the middle of its plateau.
    fn handles(&self, stages: Stages) -> Result<[Point; 4], GeometryError> {
        let [_, peak, decayed, held, end] = self.points(stages)?;
        Ok([
            peak,
            decayed,
            Point::new((decayed.x() + held.x()) / 2.0, held.y())?,
            end,
        ])
    }

    /// Where the three curve bend handles sit, halfway through Attack, Decay
    /// and Release on their ADR-0105 curves.
    fn bends(&self, stages: Stages) -> Result<[Point; 3], GeometryError> {
        let [start, peak, decayed, held, end] = self.points(stages)?;
        let midpoint = |from: Point, to: Point, curve: CurveShape| {
            Point::new(
                (from.x() + to.x()) / 2.0,
                from.y() + (to.y() - from.y()) * shape_progress(0.5, curve.control()),
            )
        };
        Ok([
            midpoint(start, peak, stages.curves[0])?,
            midpoint(peak, decayed, stages.curves[1])?,
            midpoint(held, end, stages.curves[2])?,
        ])
    }

    fn hit(&self, stages: Stages, at: Point) -> Result<Option<Target>, GeometryError> {
        if let Some(index) = graph::nearest(&self.handles(stages)?, at) {
            return Ok(Some(Target::Handle(HANDLES[index])));
        }
        Ok(graph::nearest(&self.bends(stages)?, at).map(Target::Bend))
    }

    fn dragged(&self, drag: &Drag, at: Point) -> Result<Stages, RuntimeError> {
        let plot = graph::area(self.size.get())?;
        let seconds = (at.x() - drag.start.x()) / drag.scale;
        // Relative to the press, so a grab beside a handle does not jump it.
        let level = || {
            let raw = drag.origin.sustain.control() + (drag.start.y() - at.y()) / plot.height();
            self.sustain.value(raw.clamp(0.0, 1.0))
        };
        // A time stays inside its own dial's range.
        let time = |field: &Typed<AuthoredSeconds>, stage: usize, origin: AuthoredSeconds| {
            let longest = self.longest[stage].map_or(f32::MAX, Native::control);
            field.value((origin.control() + seconds).clamp(0.0, longest.max(origin.control())))
        };
        let mut stages = drag.origin;
        match drag.target {
            Target::Handle(Handle::Attack) => {
                stages.attack = time(&self.attack, 0, drag.origin.attack)?;
            }
            Target::Handle(Handle::Decay) => {
                stages.decay = time(&self.decay, 1, drag.origin.decay)?;
                stages.sustain = level()?;
            }
            Target::Handle(Handle::Sustain) => stages.sustain = level()?,
            Target::Handle(Handle::Release) => {
                stages.release = time(&self.release, 2, drag.origin.release)?;
            }
            Target::Bend(index) => {
                let rising = index == 0;
                let up = (drag.start.y() - at.y()) / plot.height() * 2.0;
                let curve = drag.origin.curves[index].control() + if rising { -up } else { up };
                stages.curves[index] = self.curves[index].value(curve.clamp(-1.0, 1.0))?;
            }
        }
        Ok(stages)
    }

    fn readout(target: Target, stages: Stages) -> String {
        match target {
            Target::Handle(Handle::Attack) => {
                format!("Attack {}", graph::seconds(stages.attack.as_seconds()))
            }
            Target::Handle(Handle::Decay) => format!(
                "Decay {} · Sustain {:.0}%",
                graph::seconds(stages.decay.as_seconds()),
                stages.sustain.control() * 100.0
            ),
            Target::Handle(Handle::Sustain) => {
                format!("Sustain {:.0}%", stages.sustain.control() * 100.0)
            }
            Target::Handle(Handle::Release) => {
                format!("Release {}", graph::seconds(stages.release.as_seconds()))
            }
            Target::Bend(0) => {
                format!("Attack curve {:+.0}%", stages.curves[0].control() * 100.0)
            }
            Target::Bend(1) => {
                format!("Decay curve {:+.0}%", stages.curves[1].control() * 100.0)
            }
            Target::Bend(2) => {
                format!("Release curve {:+.0}%", stages.curves[2].control() * 100.0)
            }
            Target::Bend(_) => String::new(),
        }
    }

    fn finish(&mut self) -> Result<(), RuntimeError> {
        let Some(drag) = self.drag.take() else {
            return Ok(());
        };
        let (before, after) = (drag.origin, drag.current);
        let mut fields = Vec::new();
        for (field, before, after) in [
            (&self.attack, before.attack, after.attack),
            (&self.decay, before.decay, after.decay),
            (&self.release, before.release, after.release),
        ] {
            if differs(before, after) {
                fields.push(field.write(after)?);
            }
        }
        if differs(before.sustain, after.sustain) {
            fields.push(self.sustain.write(after.sustain)?);
        }
        for ((field, before), after) in self.curves.iter().zip(before.curves).zip(after.curves) {
            if differs(before, after) {
                fields.push(field.write(after)?);
            }
        }
        self.commit.send(fields, drag.revision)
    }
}

impl Component for Envelope {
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
        self.stages = Some(Stages {
            attack: self.attack.read(cx)?,
            decay: self.decay.read(cx)?,
            sustain: self.sustain.read(cx)?,
            release: self.release.read(cx)?,
            curves: [
                self.curves[0].read(cx)?,
                self.curves[1].read(cx)?,
                self.curves[2].read(cx)?,
            ],
        });
        self.scale_factor = Some(self.time_scale.read(cx)?);
        for (longest, field) in
            self.longest
                .iter_mut()
                .zip([&self.attack, &self.decay, &self.release])
        {
            *longest = Some(field.maximum()?);
        }
        Ok(())
    }

    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let width = super::width(cx, self.columns);
        Ok(Size::new(width, (width * 0.4).clamp(96.0, 150.0))?)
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
        let stages = self.shown();
        let shown = |value: Option<f32>| value.map(|v| v.to_string()).unwrap_or_default();
        super::details(
            "Envelope",
            HELP,
            None,
            &[
                ("attack", shown(stages.map(|s| s.attack.control()))),
                ("decay", shown(stages.map(|s| s.decay.control()))),
                ("sustain", shown(stages.map(|s| s.sustain.control()))),
                ("release", shown(stages.map(|s| s.release.control()))),
                (
                    "curves",
                    stages
                        .map(|s| {
                            s.curves
                                .iter()
                                .map(|c| c.control().to_string())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default(),
                ),
                (
                    "hovered",
                    self.hovered
                        .map(|target| match target {
                            Target::Handle(handle) => format!("{handle:?}"),
                            Target::Bend(index) => format!("Bend({index})"),
                        })
                        .unwrap_or_default(),
                ),
                (
                    "handles",
                    stages
                        .and_then(|stages| self.handles(stages).ok())
                        .map(|handles| super::points(&handles))
                        .unwrap_or_default(),
                ),
                (
                    "bends",
                    stages
                        .and_then(|stages| self.bends(stages).ok())
                        .map(|bends| super::points(&bends))
                        .unwrap_or_default(),
                ),
            ],
        )
    }
}

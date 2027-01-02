//! The tools for the selected points: the exact place of a single one, shape and removal.
use super::*;
use crate::app::curves::{
    lane::without,
    shape,
    targets::{Scale, digits, through},
};
use crate::components::status::Message;
use pert_ui::{
    InlineDecimal, InlineInteger, InlineReadout, NumberFormat, NumberInputError, Signal,
};
use perty_project::automation::{AutomationCurve, CurveStrength};

/// The points that the tools change. Without any they are disabled.
pub(super) struct Selected<'a> {
    pub revision: ProjectRevision,
    pub owner: Owner,
    pub lane: &'a Lane,
    pub group: Group,
    pub scale: Scale,
    /// The last time that can be typed.
    pub end: TickSpan,
}

/// Text that gives the same point when it is typed again. Single precision has the
/// digits that were typed, but near the low end it can lose the point.
fn exact(value: f64, range: (f64, f64)) -> String {
    let short = (value as f32).to_string();
    let kept = (short.parse()).is_ok_and(|read| through(read, range) == through(value, range));
    digits(if kept { short } else { value.to_string() })
}

/// Shows tenths, and every digit that a value has while it is edited.
fn tenths(range: (f64, f64)) -> NumberFormat<f64> {
    NumberFormat::new(
        "-000.0",
        move |value| {
            let text = format!("{value:.1}");
            digits(
                text.strip_suffix(".0")
                    .map_or_else(|| text.clone(), str::to_owned),
            )
        },
        |text| {
            text.trim()
                .parse()
                .map_err(|_| NumberInputError::InvalidNumber)
        },
    )
    .edit_text(move |value| exact(value, range))
}

/// Where a typed change leaves the selected point, and all the points with it.
type Typed = (TickSpan, Vec<Knot>);

/// The points after `index` moves to `at`, in order of time.
pub(super) fn moved(points: &[Knot], index: usize, at: TickSpan) -> Result<Vec<Knot>, Error> {
    let mut points = points.to_vec();
    if index >= points.len() {
        return Err("Select the point again".into());
    }
    let mut point = points.remove(index);
    point.at = at;
    match points.binary_search_by_key(&at, |point| point.at) {
        Ok(_) => Err("Another point has that time".into()),
        Err(place) => {
            points.insert(place, point);
            Ok(points)
        }
    }
}

/// The shapes a point can give the line after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Hold,
    Line,
    Bend,
    Smooth,
}

impl Shape {
    const ALL: [(Self, &str); 4] = [
        (Self::Hold, "Hold"),
        (Self::Line, "Line"),
        (Self::Bend, "Bend"),
        (Self::Smooth, "Smooth"),
    ];

    fn of(curve: AutomationCurve) -> Self {
        match curve {
            AutomationCurve::Step => Self::Hold,
            AutomationCurve::Linear => Self::Line,
            AutomationCurve::Exponential(_) => Self::Bend,
            AutomationCurve::SCurve => Self::Smooth,
        }
    }

    fn curve(self) -> Result<AutomationCurve, Error> {
        Ok(match self {
            Self::Hold => AutomationCurve::Step,
            Self::Line => AutomationCurve::Linear,
            // Halfway, so that the bend shows and can go both ways from there.
            Self::Bend => AutomationCurve::Exponential(CurveStrength::try_from(64)?),
            Self::Smooth => AutomationCurve::SCurve,
        })
    }
}

impl Curves {
    /// The time and value of the selected point, to read or to type.
    pub(super) fn point_values(
        &self,
        ui: &impl StateOwner,
        point: &Selected<'_>,
    ) -> Result<[Element; 2], Error> {
        let single = (point.group.first())
            .filter(|_| point.group.len() == 1)
            .and_then(|index| Some((*index, *point.lane.points.get(*index)?)));
        let Some((index, current)) = single else {
            let reason = if point.group.is_empty() {
                "Select a point to edit its values"
            } else {
                "Select a single point to edit its values"
            };
            let empty = |key: &str, title: &str, width: &str| {
                toolbar::explained(
                    key,
                    InlineReadout::new("–").label(title).width_hint(width),
                    reason,
                )
            };
            return Ok([
                empty("no-point-time", "Time (ticks)", "000000"),
                empty("no-point-value", "Value", "000"),
            ]);
        };
        let own = current.at.as_u64();
        let initial = i64::try_from(own)?;
        let time = ui.signal(initial);
        let (edit, reset) = (self.edit(point), time.clone());
        let points = point.lane.points.clone();
        let field = InlineInteger::new(time)
            .label("Time (ticks)")
            .range(0, i64::try_from(point.end.as_u64().max(own))?)?
            .on_save(move |_, value| {
                if value == initial {
                    return Ok(());
                }
                let next = u64::try_from(value)
                    .map_err(Error::from)
                    .map(TickSpan::new)
                    .and_then(|at| Ok((at, moved(&points, index, at)?)));
                edit(next, &reset, initial)
            });
        let time = toolbar::explained(
            "point-time",
            field,
            "Time of the point. A quarter note is 960 ticks",
        );
        Ok([time, self.point_value(ui, point, index, current)?])
    }

    fn point_value(
        &self,
        ui: &impl StateOwner,
        point: &Selected<'_>,
        index: usize,
        current: Knot,
    ) -> Result<Element, Error> {
        let (scale, at) = (point.scale, current.at);
        let points = point.lane.points.clone();
        let changed = move |level: f32| -> Result<_, Error> {
            let mut points = points.clone();
            let point = points.get_mut(index).ok_or("Select the point again")?;
            point.value = scale.value(level)?;
            Ok((at, points))
        };
        let level = shape::level(&current);
        let Some((low, high, unit)) = scale.range() else {
            let on = level >= 0.5;
            let state = ui.signal(on);
            let (edit, reset) = (self.edit(point), state.clone());
            let choices =
                [0_f32, 1.].map(|level| pert_ui::Choice::new(level >= 0.5, scale.text(level)));
            let field = InlineSelect::new(ui, state, choices)?
                .label("Value")
                .on_change(move |_, value| {
                    if *value == on {
                        return Ok(());
                    }
                    edit(changed(if *value { 1. } else { 0. }), &reset, on)
                });
            return Ok(toolbar::explained("point-switch", field, scale.help()));
        };
        let initial = scale.display(level, (low, high));
        let value = ui.signal(initial);
        let (edit, reset) = (self.edit(point), value.clone());
        let format = if matches!(scale, Scale::Native { .. } | Scale::Script(..)) {
            NumberFormat::new(
                "-000.0000",
                |value: f64| {
                    digits(
                        format!("{value:.4}")
                            .trim_end_matches('0')
                            .trim_end_matches('.')
                            .to_owned(),
                    )
                },
                |text| {
                    text.trim()
                        .parse()
                        .map_err(|_| NumberInputError::InvalidNumber)
                },
            )
            .edit_text(|value| digits(value.to_string()))
        } else {
            tenths((low, high))
        };
        let mut field = InlineDecimal::new(value)
            .label("Value")
            .range(low, high)?
            .format(format);
        if !unit.is_empty() {
            field = field.unit(unit);
        }
        let field = field.on_save(move |_, value| {
            if value == initial {
                return Ok(());
            }
            let level = scale
                .normalized(value, (low, high))
                .map_err(crate::document::app_error)?;
            // The field was opened and left as it was.
            if scale.value(level).is_ok_and(|value| value == current.value) {
                return Ok(());
            }
            edit(changed(level), &reset, initial)
        });
        Ok(toolbar::explained("point-value", field, scale.help()))
    }

    /// Saves a typed change and selects the point where it went. A refused change puts
    /// the field back.
    fn edit<T: Copy + PartialEq + 'static>(
        &self,
        point: &Selected<'_>,
    ) -> impl Fn(Result<Typed, Error>, &Signal<T>, T) -> Result<(), RuntimeError> + 'static {
        let (curves, held) = (self.clone(), point.lane.clone());
        let (revision, owner) = (point.revision, point.owner);
        move |next, field, initial| {
            let (at, points) = match next {
                Ok(next) => next,
                Err(error) => {
                    field.set(initial)?;
                    return curves.message.set(Message::error(error));
                }
            };
            if curves.save(revision, |_| owner.update(&held, &points))? {
                curves.picked.set(Picked::new(held.id, [at]))
            } else {
                field.set(initial)
            }
        }
    }

    /// The shape and removal of the selected points.
    pub(super) fn point_tools(
        &self,
        ui: &impl StateOwner,
        point: &Selected<'_>,
    ) -> Result<[Element; 2], Error> {
        let (revision, owner, lane) = (point.revision, point.owner, point.lane);
        let stepped = point.scale.stepped();
        let group = Rc::new(point.group.clone());
        let mut shapes = members(&lane.points, &point.group).map(|point| Shape::of(point.curve));
        // Points with different shapes show none.
        let first = shapes.next();
        let before = first.filter(|first| shapes.all(|shape| shape == *first));
        let shape = ui.signal(before);
        let choices = Shape::ALL.map(|(shape, name)| pert_ui::Choice::new(Some(shape), name));
        let (curves, held, reset) = (self.clone(), lane.clone(), shape.clone());
        let chosen = group.clone();
        let select = InlineSelect::new(ui, shape, choices)?
            .label("Shape")
            .placeholder("–")
            .enabled(!group.is_empty() && !stepped)
            .on_change(move |_, shape| {
                let Some(shape) = *shape else {
                    return Ok(());
                };
                let curve = shape.curve().map_err(pert_ui::ApplicationError::from)?;
                let mut points = held.points.clone();
                for index in &*chosen {
                    // A bend keeps its strength.
                    if let Some(point) = points.get_mut(*index)
                        && Shape::of(point.curve) != shape
                    {
                        point.curve = curve;
                    }
                }
                if points != held.points
                    && !curves.save(revision, |_| owner.update(&held, &points))?
                {
                    reset.set(before)?;
                }
                Ok(())
            });
        let (curves, held, some) = (self.clone(), lane.clone(), !group.is_empty());
        Ok([
            toolbar::explained(
                "point-shape",
                select,
                if stepped {
                    "A switch holds its value until the next point"
                } else {
                    "How the value moves from each selected point to the next"
                },
            ),
            toolbar::action(
                "remove-point",
                Icon::Remove,
                "Remove points",
                "Remove the selected points",
                some,
                move |_| {
                    let points = without(&held.points, &group);
                    if curves.save(revision, |_| owner.update(&held, &points))? {
                        curves.picked.set(Picked::default())?;
                    }
                    Ok(())
                },
            ),
        ])
    }
}

#[cfg(test)]
mod tests;

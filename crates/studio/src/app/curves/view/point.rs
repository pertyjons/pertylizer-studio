//! The tools for the selected point: its exact place, its shape, and removal.
use super::*;
use crate::app::curves::{shape, targets::Scale};
use pert_ui::{
    InlineDecimal, InlineInteger, InlineReadout, NumberFormat, NumberInputError, Signal,
};
use perty_project::automation::{AutomationCurve, CurveStrength};

/// The point that the tools change. Without an index they are disabled.
pub(super) struct Selected<'a> {
    pub revision: ProjectRevision,
    pub owner: Owner,
    pub lane: &'a Lane,
    pub index: Option<usize>,
    pub scale: Scale,
    /// The last time that can be typed.
    pub end: TickSpan,
}

/// How far a value is through its range, in the precision that points hold.
fn through(value: f64, (low, high): (f64, f64)) -> f32 {
    ((value - low) / (high - low)) as f32
}

fn digits(text: String) -> String {
    let zero = (text.trim_start_matches('-').trim_matches(['0', '.'])).is_empty();
    if zero { "0".to_owned() } else { text }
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
        let Some((index, current)) =
            (point.index).and_then(|index| Some((index, *point.lane.points.get(index)?)))
        else {
            let empty = |key: &str, title: &str, width: &str| {
                toolbar::explained(
                    key,
                    InlineReadout::new("–").label(title).width_hint(width),
                    "Select a point to edit its values",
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
        let initial = low + f64::from(level) * (high - low);
        let value = ui.signal(initial);
        let (edit, reset) = (self.edit(point), value.clone());
        let mut field = InlineDecimal::new(value)
            .label("Value")
            .range(low, high)?
            .format(tenths((low, high)));
        if !unit.is_empty() {
            field = field.unit(unit);
        }
        let field = field.on_save(move |_, value| {
            let level = through(value, (low, high));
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
                    return curves.message.set(error.to_string());
                }
            };
            if curves.save(revision, |_| owner.update(&held, &points))? {
                curves.point.set(Some((held.id, at)))
            } else {
                field.set(initial)
            }
        }
    }

    /// The shape and removal of the selected point.
    pub(super) fn point_tools(
        &self,
        ui: &impl StateOwner,
        point: &Selected<'_>,
    ) -> Result<[Element; 2], Error> {
        let Selected {
            revision,
            owner,
            lane,
            index: selected,
            scale,
            ..
        } = *point;
        let stepped = scale.stepped();
        let current = selected.and_then(|index| lane.points.get(index));
        let shape = ui.signal(current.map(|point| Shape::of(point.curve)));
        let choices = Shape::ALL.map(|(shape, name)| pert_ui::Choice::new(Some(shape), name));
        let (curves, held, reset) = (self.clone(), lane.clone(), shape.clone());
        let before = current.map(|point| Shape::of(point.curve));
        let select = InlineSelect::new(ui, shape, choices)?
            .label("Shape")
            .placeholder("–")
            .enabled(current.is_some() && !stepped)
            .on_change(move |_, shape| {
                let mut points = held.points.clone();
                let point = selected.and_then(|index| points.get_mut(index));
                let (Some(point), Some(shape)) = (point, *shape) else {
                    return Ok(());
                };
                if Shape::of(point.curve) == shape {
                    return Ok(());
                }
                point.curve = shape.curve().map_err(pert_ui::ApplicationError::from)?;
                if !curves.save(revision, |_| owner.update(&held, &points))? {
                    reset.set(before)?;
                }
                Ok(())
            });
        let (curves, held) = (self.clone(), lane.clone());
        Ok([
            toolbar::explained(
                "point-shape",
                select,
                if stepped {
                    "A switch holds its value until the next point"
                } else {
                    "How the value moves from the selected point to the next"
                },
            ),
            toolbar::action(
                "remove-point",
                Icon::Remove,
                "Remove point",
                "Remove the selected point",
                current.is_some(),
                move |_| {
                    let mut points = held.points.clone();
                    let Some(index) = selected.filter(|index| *index < points.len()) else {
                        return Ok(());
                    };
                    points.remove(index);
                    if curves.save(revision, |_| owner.update(&held, &points))? {
                        curves.point.set(None)?;
                    }
                    Ok(())
                },
            ),
        ])
    }
}

#[cfg(test)]
mod tests;

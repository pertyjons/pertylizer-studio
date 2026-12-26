//! The Automation panel: the tools for lanes and points above the curve.
mod menu;
use super::{
    targets::{Choice, Refusal, Section, Standing},
    *,
};
use crate::{
    app::roll,
    components::{status, toolbar},
};
use pert_ui::{
    Dynamic, Icon, InlineSelect, Menu, MenuItem, RegionLayout, StateOwner, ToolEdge, ToolWindow,
    ToolWindowController,
};
use perty_project::automation::{AutomationCurve, CurveStrength};

pub(in crate::app) const KEY: &str = "automation-panel";
/// Longest lane name that keeps its full text in the toolbar.
const NAME: &str = "Instrument → Patch trim";

const HINT: &str = "Click to add a point · Drag to move it · Drag a hollow handle to bend · Right-click to remove · Ctrl+wheel to zoom";

/// What the view around the panel shares with it.
pub(in crate::app) struct Host {
    pub subject: ReadSignal<Subject>,
    pub message: Signal<String>,
    /// Scrolls along with the playhead, as the editor above.
    pub follow: Signal<bool>,
    pub sheet: Sheet,
}

pub(in crate::app) fn window(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
    host: Host,
) -> Result<ToolWindow, RuntimeError> {
    let follow = host.follow.clone();
    let sheet = host.sheet;
    let curves = Curves::new(ui, session, host);
    let editor = editor::Editor::new(ui, session, curves.clone(), sheet, follow)?;
    let open = controller.expanded_binding(ui, KEY)?;
    let source = ReadSignal::combine(
        (
            &open,
            &curves.revision,
            &curves.subject,
            &curves.lane.read_only(),
            &curves.point.read_only(),
        ),
        |(open, revision, subject, lane, point)| {
            open.then_some((*revision, *subject, *lane, *point))
        },
    )?;
    let tools = curves.clone();
    let header = Dynamic::new(source.clone(), move |cx, state| {
        let Some((revision, subject, lane, point)) = *state else {
            return Label::new("").key("closed");
        };
        let snapshot = tools.snapshot();
        if subject.unruled(&snapshot).is_some() {
            return Label::new("").key("nothing");
        }
        Curves::shown(&snapshot, subject, lane)
            .map_or_else(
                || Ok(Label::new("").key("nothing")),
                |shown| tools.toolbar(cx, revision, &snapshot, &shown, point),
            )
            .unwrap_or_else(|error| Label::new(error.to_string()).key("error"))
    });
    let warning = source.map({
        let curves = curves.clone();
        move |state| {
            let Some((_, subject, lane, _)) = *state else {
                return String::new();
            };
            curves.warning(subject, lane)
        }
    })?;
    let hint = source.map({
        let curves = curves.clone();
        move |state| {
            let lanes = state.is_some_and(|(_, subject, lane, _)| {
                matches!(subject, Subject::Pattern(_))
                    && Curves::shown(&curves.snapshot(), subject, lane)
                        .is_some_and(|shown| !shown.lanes.is_empty())
            });
            if lanes {
                format!("Listen in the Arrangement. Loop cannot play automation · {HINT}")
            } else {
                HINT.to_owned()
            }
        }
    })?;
    let body = RegionLayout::new()
        .fixed()
        .top(header.key("automation-tools"))
        .center(Element::new("automation-curve", editor))
        .bottom(status::line("automation-note", &warning, &hint)?)
        .key("automation");
    Ok(ToolWindow::new(KEY, "Automation", body)
        .edge(ToolEdge::Bottom)
        .icon(session.nav.icons.tools.automation.clone())
        .extent(Length::new(266.)?)
        .movable(false))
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
    fn toolbar(
        &self,
        ui: &impl StateOwner,
        revision: ProjectRevision,
        snapshot: &ProjectSnapshot,
        shown: &Shown,
        point: Option<(AutomationLaneId, TickSpan)>,
    ) -> Result<Element, Error> {
        let sections = targets::sections(snapshot, shown.owner)?;
        let mut lanes = Vec::new();
        if shown.lane().is_some() {
            lanes.push(self.choose_lane(ui, snapshot, &sections, shown)?);
        }
        lanes.push(self.add_lane(ui, revision, &sections, shown)?);
        if let Some(lane) = shown.lane() {
            let (curves, owner, id) = (self.clone(), shown.owner, lane.id);
            lanes.push(toolbar::action(
                "remove-lane",
                Icon::Delete,
                "Remove lane",
                "Remove this lane and all its points",
                true,
                move |_| {
                    curves.save(revision, |_| Ok(owner.remove(id)))?;
                    Ok(())
                },
            ));
        }
        let mut tools = toolbar::Tools::default().essential(lanes);
        if let Some(lane) = shown.lane() {
            let scale = targets::standing(snapshot, shown.owner, lane)?.scale;
            let selected = point
                .filter(|(id, _)| *id == lane.id)
                .and_then(|(_, at)| lane.points.iter().position(|point| point.at == at));
            tools = tools.group(self.point_tools(
                ui,
                revision,
                shown.owner,
                lane,
                selected,
                scale.stepped(),
            )?);
        }
        let snap = InlineSelect::new(ui, self.snap.clone(), roll::snaps())?.label("Snap");
        tools = tools.group([toolbar::explained(
            "automation-snap",
            snap,
            "Step that points snap to when added or moved",
        )]);
        Ok(tools.build(ui, "automation-bar")?)
    }

    fn choose_lane(
        &self,
        ui: &impl StateOwner,
        snapshot: &ProjectSnapshot,
        sections: &[Section],
        shown: &Shown,
    ) -> Result<Element, Error> {
        let choices = shown.lanes.iter().map(|lane| {
            pert_ui::Choice::new(
                Some(lane.id),
                targets::name(snapshot, shown.owner, sections, &lane.target),
            )
        });
        let curves = self.clone();
        // The lane on screen can be the first one, before any has been chosen.
        let current = ui.signal(shown.lane().map(|lane| lane.id));
        let select = InlineSelect::new(ui, current, choices)?
            .label("Lane")
            .width_hint(NAME)
            .on_change(move |_, lane| curves.lane.set(*lane));
        Ok(toolbar::explained(
            "automation-lane",
            select,
            "The parameter that the curve changes",
        ))
    }

    /// The shape and removal of the selected point.
    fn point_tools(
        &self,
        ui: &impl StateOwner,
        revision: ProjectRevision,
        owner: Owner,
        lane: &Lane,
        selected: Option<usize>,
        stepped: bool,
    ) -> Result<[Element; 2], Error> {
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

    /// What keeps the lane on screen from being heard.
    fn warning(&self, subject: Subject, chosen: Option<AutomationLaneId>) -> String {
        let snapshot = self.snapshot();
        // The curve says why it is empty.
        if subject.unruled(&snapshot).is_some() {
            return String::new();
        }
        let Some(shown) = Self::shown(&snapshot, subject, chosen) else {
            return String::new();
        };
        let Some(lane) = shown.lane() else {
            return String::new();
        };
        // A lane without points changes nothing, so it stops nothing either.
        if lane.points.is_empty() {
            return String::new();
        }
        let warning = targets::standing(&snapshot, shown.owner, lane)
            .map_or_else(|error| error.to_string(), Standing::warning);
        if !warning.is_empty() {
            return warning;
        }
        let Owner::Pattern(id) = shown.owner else {
            return warning;
        };
        let end = (snapshot.document().data().patterns.iter())
            .find(|pattern| pattern.id == id)
            .map(|pattern| pattern.length.as_u64());
        if lane.points.last().map(|point| point.at.as_u64()) > end {
            return "The pattern ends before the last points. They only shape the line up to its end".to_owned();
        }
        warning
    }
}

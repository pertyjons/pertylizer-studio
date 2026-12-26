//! The Automation panel: the tools for lanes and points above the curve.
use super::{
    targets::{Choice, Refusal, Section},
    *,
};
use crate::{
    app::{arrangement::regular_meter, roll},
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

/// What the view around the panel shares with it.
pub(in crate::app) struct Host {
    pub subject: ReadSignal<Subject>,
    pub message: Signal<String>,
    /// Scrolls along with the playhead, as the editor above.
    pub follow: Signal<bool>,
}

pub(in crate::app) fn window(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
    host: Host,
) -> Result<ToolWindow, RuntimeError> {
    let follow = host.follow.clone();
    let curves = Curves::new(ui, session, host);
    let editor = editor::Editor::new(ui, session, curves.clone(), follow);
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
        if !regular_meter(&snapshot) {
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
    let hint = status::fixed(
        ui,
        "Click to add a point · Drag to move it · Drag a hollow handle to bend · Right-click to remove · Ctrl+wheel to zoom",
    );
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
            lanes.push(self.choose_lane(ui, &sections, shown)?);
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
            let (scale, _) = targets::standing(snapshot, &sections, &lane.target)?;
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
        sections: &[Section],
        shown: &Shown,
    ) -> Result<Element, Error> {
        let choices = shown
            .lanes
            .iter()
            .map(|lane| pert_ui::Choice::new(Some(lane.id), targets::name(sections, &lane.target)));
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

    fn add_lane(
        &self,
        ui: &impl StateOwner,
        revision: ProjectRevision,
        sections: &[Section],
        shown: &Shown,
    ) -> Result<Element, Error> {
        let mut items: Vec<_> = sections
            .iter()
            .map(|section| {
                let items = self.section_items(revision, section, shown);
                MenuItem::submenu(&section.key, section.label.clone(), items)
            })
            .collect();
        if items.is_empty() {
            let text = "This track plays no instrument";
            items.push(MenuItem::new("nothing", text, |_| Ok(())).disabled());
        }
        Ok(toolbar::explained(
            "add-lane",
            Menu::new(ui, "Add lane", items)?,
            "Choose a parameter to change over time",
        ))
    }

    /// The parameters of one section. Those that a lane cannot have come last, under
    /// the reason.
    fn section_items(
        &self,
        revision: ProjectRevision,
        section: &Section,
        shown: &Shown,
    ) -> Vec<MenuItem> {
        let (mut items, mut shared, mut silent) = (Vec::new(), Vec::new(), Vec::new());
        for choice in &section.choices {
            let used = shown.lanes.iter().any(|lane| lane.target == choice.target);
            let item = self.target_item(revision, choice, shown.owner, used);
            match choice.refusal {
                Some(Refusal::Shared) => shared.push(item.disabled()),
                Some(Refusal::Silent) => silent.push(item),
                // Only a lane from elsewhere can have these.
                Some(Refusal::Fixed | Refusal::Unknown) => {}
                None => items.push(item),
            }
        }
        for (refusal, refused) in [(Refusal::Shared, shared), (Refusal::Silent, silent)] {
            if refused.is_empty() {
                continue;
            }
            if !items.is_empty() {
                items.push(MenuItem::separator());
            }
            let key = format!("reason-{refusal:?}");
            items.push(MenuItem::new(key, refusal.text(), |_| Ok(())).disabled());
            items.extend(refused);
        }
        items
    }

    fn target_item(
        &self,
        revision: ProjectRevision,
        choice: &Choice,
        owner: Owner,
        used: bool,
    ) -> MenuItem {
        let (curves, target) = (self.clone(), choice.target.clone());
        let label = if used {
            format!("{} · has a lane", choice.label)
        } else {
            choice.label.clone()
        };
        MenuItem::new(&choice.key, label, move |_| {
            let before = curves.snapshot();
            let known = owner.lanes(before.document().data()).unwrap_or_default();
            if !curves.save(revision, |_| Ok(owner.create(target.clone())))? {
                return Ok(());
            }
            let after = curves.snapshot();
            let lanes = owner.lanes(after.document().data()).unwrap_or_default();
            let created = (lanes.iter())
                .find(|lane| !known.iter().any(|old| old.id == lane.id))
                .map(|lane| lane.id);
            curves.lane.set(created)
        })
        .enabled(!used)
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
                if !curves.save(revision, |_| Ok(owner.update(&held, &points)))? {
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
                    if curves.save(revision, |_| Ok(owner.update(&held, &points)))? {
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
        if !regular_meter(&snapshot) {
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
        let sections = match targets::sections(&snapshot, shown.owner) {
            Ok(sections) => sections,
            Err(error) => return error.to_string(),
        };
        match targets::standing(&snapshot, &sections, &lane.target) {
            Ok((_, refusal)) => refusal.map_or_else(String::new, Refusal::warning),
            Err(error) => error.to_string(),
        }
    }
}

//! The Automation panel: the tools for lanes and points above the curve.
mod actions;
mod menu;
mod point;
use super::{
    targets::{Choice, Refusal, Section},
    *,
};
use crate::components::status::Message;
use crate::{
    app::roll,
    components::{status, toolbar},
};
use pert_ui::{
    Dynamic, Icon, InlineSelect, Menu, MenuItem, RegionLayout, StateOwner, ToolEdge, ToolWindow,
    ToolWindowController,
};

pub(in crate::app) const KEY: &str = "automation-panel";
/// Longest lane name that keeps its full text in the toolbar.
const NAME: &str = "Instrument → Patch trim";

const HINT: &str = "Click to add a point · Drag to move it · Drag a hollow handle to bend · Right-click to remove · Shift-drag to select several · Ctrl+wheel to zoom";

/// What the view around the panel shares with it.
pub(in crate::app) struct Host {
    pub subject: ReadSignal<Subject>,
    pub message: crate::console::EditorStatus,
    /// The lane chosen last.
    pub lane: Signal<Option<AutomationLaneId>>,
    /// Scrolls along with the playhead, as the editor above.
    pub follow: Signal<bool>,
    pub sheet: Sheet,
    pub grid: crate::components::interval::IntervalGrid,
}

pub(in crate::app) fn window(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
    mut host: Host,
) -> Result<ToolWindow, RuntimeError> {
    let follow = host.follow.clone();
    let grid = std::mem::take(&mut host.grid);
    let sheet = host.sheet;
    let project = ui.signal(false);
    if matches!(sheet.anchor, FollowAnchor::Song) {
        host.subject = ReadSignal::combine(
            (&host.subject, &project.read_only()),
            |(subject, project)| if *project { Subject::Project } else { *subject },
        )?;
    }
    let curves = Curves::new(ui, session, host, project);
    let open = controller.expanded_binding(ui, KEY)?;
    let state = ReadSignal::combine(
        (
            &open,
            &curves.revision,
            &curves.subject,
            &curves.lane.read_only(),
        ),
        |(open, revision, subject, lane)| open.then_some((*revision, *subject, *lane)),
    )?;
    // The toolbar also shows whether there is something to paste.
    let copied = curves.copied.read_only().map(Option::is_some)?;
    let source = ReadSignal::combine(
        (&state, &curves.picked.read_only(), &copied),
        |(state, picked, copied)| {
            state
                .map(|(revision, subject, lane)| (revision, subject, lane, picked.clone(), *copied))
        },
    )?;
    let tools = curves.clone();
    let header = Dynamic::new(source, move |cx, state| {
        let Some((revision, subject, lane, picked, copied)) = state else {
            return Label::new("").key("closed");
        };
        let snapshot = tools.snapshot();
        let (revision, subject, lane) = (*revision, *subject, *lane);
        if subject.unruled(&snapshot).is_some() {
            return Label::new("").key("nothing");
        }
        Curves::shown(&snapshot, subject, lane)
            .map_or_else(
                || {
                    if matches!(subject, Subject::Arrangement { .. }) {
                        tools.scope(cx)
                    } else {
                        Ok(Label::new("").key("nothing"))
                    }
                },
                |shown| tools.toolbar(cx, revision, &snapshot, &shown, (picked, *copied)),
            )
            .unwrap_or_else(|error| Label::new(error.to_string()).key("error"))
    });
    let warning = state.map({
        let curves = curves.clone();
        move |state| {
            let Some((_, subject, lane)) = *state else {
                return Message::default();
            };
            Message::warning(notice::notice(&curves.snapshot(), subject, lane))
        }
    })?;
    let hint = state.map({
        let curves = curves.clone();
        move |state| {
            let lanes = state.is_some_and(|(_, subject, lane)| {
                matches!(subject, Subject::Pattern(_))
                    && Curves::shown(&curves.snapshot(), subject, lane)
                        .is_some_and(|shown| !shown.lanes.is_empty())
            });
            if lanes {
                format!("Listen with Loop pattern or in Arrangement · {HINT}")
            } else {
                HINT.to_owned()
            }
        }
    })?;
    let editor = editor::Editor::new(ui, session, curves, sheet, follow, grid, warning.clone())?;
    let body = RegionLayout::new()
        .fixed()
        .top(header.key("automation-tools"))
        .center(Element::new("automation-curve", editor))
        .bottom(status::line(
            "automation-note",
            &warning,
            &hint,
            session.nav.places(),
        )?)
        .key("automation");
    Ok(ToolWindow::new(KEY, "Automation", body)
        .edge(ToolEdge::Bottom)
        .icon(session.nav.icons.tools.automation.clone())
        .extent(Length::new(266.)?)
        .movable(false))
}

impl Curves {
    fn scope(&self, ui: &impl StateOwner) -> Result<Element, Error> {
        let options = [
            pert_ui::Choice::new(false, "Track"),
            pert_ui::Choice::new(true, "Master & returns"),
        ];
        let field = InlineSelect::new(ui, self.project.clone(), options)?.label("Scope");
        Ok(toolbar::explained(
            "automation-scope",
            field,
            "Choose track or project automation",
        ))
    }

    fn toolbar(
        &self,
        ui: &impl StateOwner,
        revision: ProjectRevision,
        snapshot: &ProjectSnapshot,
        shown: &Shown,
        (picked, copied): (&Picked, bool),
    ) -> Result<Element, Error> {
        let sections = self.sections(snapshot, shown.owner)?;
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
                    curves.save_all(revision, |s| Ok(owner.remove(s.document().data(), id)))?;
                    Ok(())
                },
            ));
        }
        let mut tools = toolbar::Tools::default().essential(lanes);
        if let Some(lane) = shown.lane() {
            let scale = targets::scale(snapshot, shown.owner, &sections, lane)?;
            let end = last_time(snapshot, shown.owner);
            let kind = (scale.stepped(), copied);
            let points = self.lane_actions(ui, revision, shown.owner, lane, kind, end)?;
            let point = point::Selected {
                revision,
                owner: shown.owner,
                lane,
                group: picked.within(lane),
                scale,
                end,
            };
            tools = tools
                .group(self.point_values(ui, &point)?)
                .group(self.point_tools(ui, &point)?)
                .group([points]);
        }
        let snap = InlineSelect::new(ui, self.snap.clone(), roll::snaps())?.label("Snap");
        tools = tools.group([toolbar::explained(
            "automation-snap",
            snap,
            "Step that points snap to when added or moved",
        )]);
        if !matches!(shown.owner, Owner::Pattern(_)) {
            tools = tools.secondary([self.scope(ui)?]);
        }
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
            .on_change(move |cx, lane| curves.open(cx, *lane));
        Ok(toolbar::explained(
            "automation-lane",
            select,
            match shown.owner {
                Owner::Project | Owner::Track(_) => "The parameter that the curve changes",
                Owner::Pattern(_) => {
                    "The parameter that the curve changes. It keeps its last value after a clip"
                }
            },
        ))
    }
}

/// The last time that can be typed for a point.
fn last_time(snapshot: &ProjectSnapshot, owner: Owner) -> TickSpan {
    let whole = TickSpan::new(BAR.as_u64() * 4096);
    let Owner::Pattern(id) = owner else {
        return whole;
    };
    (snapshot.document().data().patterns.iter())
        .find(|pattern| pattern.id == id)
        .map_or(whole, |pattern| TickSpan::new(pattern.length.as_u64()))
}

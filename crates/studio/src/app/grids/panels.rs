//! Shared graph furniture and the selected module's live controls.
use super::*;
use crate::components::panels::{self, inspector};
use crate::components::status::Message;
use crate::views::graph::CanvasAction;
use inspector::{Follow, Mode};
use pert_ui::{Dynamic, ListSelection, ListSource, SelectionMode, ToolWindowController};
use perty_project::identity::NodeId;

#[derive(Clone)]
pub(super) struct State {
    pub(super) gate: Signal<bool>,
    selection: ListSelection,
    mode: Signal<Mode<NodeId>>,
    panels: ToolWindowController,
    follow: Follow<NodeId>,
    pub(super) actions: Signal<Option<CanvasAction>>,
}
impl State {
    pub(super) fn new(ui: &Runtime) -> Result<Self, RuntimeError> {
        Self::empty_selection(
            ui,
            ui.signal(false),
            ui.signal(Mode::Follow),
            ToolWindowController::new(),
            ui.signal(None),
        )
    }

    pub(super) fn reconcile(&mut self, ui: &Runtime, grid: Grid<'_>) -> Result<(), RuntimeError> {
        if let Some(key) = self.selection.active().get()?
            && let Some(id) = crate::views::graph::selection_node(&key)
            && !grid.nodes().iter().any(|(node, _)| *node == id)
        {
            // Keep the old selection alive for rollback and preserve explicit pins.
            *self = Self::empty_selection(
                ui,
                self.gate.clone(),
                self.mode.clone(),
                self.panels.clone(),
                self.actions.clone(),
            )?;
        }
        Ok(())
    }

    fn empty_selection(
        ui: &Runtime,
        gate: Signal<bool>,
        mode: Signal<Mode<NodeId>>,
        panels: ToolWindowController,
        actions: Signal<Option<CanvasAction>>,
    ) -> Result<Self, RuntimeError> {
        let selection = ListSelection::new(ui, SelectionMode::Single);
        let active = selection
            .active()
            .map(|key| key.as_deref().and_then(crate::views::graph::selection_node))?;
        let follow = Follow::new(active, mode.clone(), panels.clone(), |_, _| true);
        Ok(Self {
            gate,
            selection,
            mode,
            panels,
            follow,
            actions,
        })
    }
}

impl Editors {
    #[cfg(test)]
    pub(in crate::app) fn inspected_node(&self, id: GraphId) -> Result<Option<NodeId>, Error> {
        let states = self.states.borrow();
        Ok(states
            .get(&id)
            .ok_or("Grid closed")?
            .follow
            .shown()?
            .get()?)
    }

    #[cfg(test)]
    pub(in crate::app) fn inspector_open(&self, id: GraphId) -> Result<bool, Error> {
        let states = self.states.borrow();
        let state = states.get(&id).ok_or("Grid closed")?;
        Ok(state.panels.is_expanded("inspector")?)
    }

    /// The button in the header of the module list.
    fn remove_module(
        self: &Rc<Self>,
        view: Workspace,
        graph: GraphId,
        state: &State,
        status: &crate::console::EditorStatus,
    ) -> Result<Element, RuntimeError> {
        let active = state.selection.active();
        let selected = active.map(Option::is_some)?;
        let (weak, status) = (Rc::downgrade(self), status.clone());
        Ok(crate::components::toolbar::action(
            &format!("{}-remove-module", view.destination().0),
            pert_ui::Icon::Delete,
            "Remove module",
            "Remove the selected module and its cables from the grid",
            selected,
            move |cx| {
                let key = active.get()?;
                let node = key.as_deref().and_then(crate::views::graph::selection_node);
                let (Some(editors), Some(node)) = (weak.upgrade(), node) else {
                    return status.set("Select a module first".into());
                };
                let status = status.clone();
                cx.defer(move |ui| {
                    let snapshot = editors.owner.borrow().core.snapshot();
                    let data = snapshot.document().data();
                    let result = Grid::find(data, graph)
                        .ok_or_else(|| Message::from("Grid removed"))
                        .and_then(|grid| crate::app::removal::grid_module(data, grid, node))
                        .and_then(|edits| Ok(editors.commit(ui, view, edits, None)?));
                    status.set(result.err().unwrap_or_default())
                })?;
                Ok(())
            },
        ))
    }

    pub(super) fn editor(
        self: &Rc<Self>,
        ui: &mut Runtime,
        view: Workspace,
        grid: Option<Grid<'_>>,
        status: crate::console::EditorStatus,
        state: &State,
    ) -> Result<Element, Error> {
        let navigation = ModuleNavigation {
            icons: self.icons.clone(),
            selection: state.selection.clone(),
            locate: ui.signal(None),
            trace: ui.signal(None),
            panels: state.panels.clone(),
            mixer: (view == Workspace::Modulation)
                .then(|| self.nav.get().and_then(|nav| nav()))
                .flatten()
                .map(|nav| nav.mixer_link()),
        };
        let Some(grid) = grid else {
            return Ok(panels::editor(
                Label::new(format!(
                    "Select or create a {} to start adding modules.",
                    view.destination().1
                ))
                .key("empty-grid"),
                &navigation.panels,
                &self.icons,
            )
            .window(
                panels::browser(
                    "modules",
                    "Modules",
                    inspector::empty("No modules"),
                    self.icons.synth_module.clone(),
                )
                .expanded(true),
            )
            .window(
                inspector::window(
                    &self.icons,
                    inspector::empty("Select a module."),
                    Label::new("").key("actions"),
                )
                .expanded(false),
            )
            .key("local-tools"));
        };
        let id = grid.id();
        let snapshot = self.owner.borrow().core.snapshot();
        let saved = layouts(snapshot.document().data(), id);
        let gate = state.gate.read_only();
        let prior = self.memories.borrow().get(&id).map(CanvasMemory::fork);
        let origin = prior
            .as_ref()
            .map_or_else(|| Origin::of(saved), CanvasMemory::origin);
        let mut canvas = grid::canvas(ui, &self.owner, grid, &navigation, origin, saved, gate)?;
        if let Some(memory) = prior {
            for layout in saved {
                if !memory.has_card(layout.node) {
                    memory.place_at(layout.node, origin.shown(layout.position)?);
                }
            }
            canvas.restore_session(memory)?;
        }
        canvas.follow_inspector(state.follow.clone());
        canvas.view_actions(state.actions.clone());
        let memory = canvas.session();
        let menu = self.palette(view, grid, &status, true)?;
        let feedback = status.clone();
        let weak = Rc::downgrade(self);
        let message = status.clone();
        memory.on_connect(move |ui, connection| {
            let Some(editors) = weak.upgrade() else {
                return Ok(());
            };
            let result = connection
                .map_err(Error::from)
                .and_then(|edit| editors.submit(ui, view, edit));
            if let Err(error) = result {
                message.set(Message::error(error))?;
            }
            Ok(())
        });
        let weak = Rc::downgrade(self);
        memory.on_move(move |_| {
            if let Some(editors) = weak.upgrade() {
                match editors.save(id) {
                    Ok(()) => status.set(Message::default())?,
                    Err(error) => status.set(Message::error(error))?,
                }
            }
            Ok(())
        });
        self.memories.borrow_mut().insert(id, memory);
        let modules = canvas.modules();
        let remove = self.remove_module(view, id, state, &feedback)?;
        let empty = pert_ui::ListItems::len(&modules) == 0;
        let list = navigation.browser(ui.signal(ListSource::new(modules.clone())).read_only())?;
        let owner = self.owner.clone();
        let shown = state.follow.shown()?;
        let actions = inspector::mode_menu(&self.icons, &state.mode, shown.clone())?;
        let source = inspector::visible(ui, &navigation.panels, &shown, &self.objects.revision())?;
        let nav = navigation.clone();
        let source = ReadSignal::combine(
            (&source, &navigation.trace.read_only()),
            |(state, trace)| (*state, trace.as_ref().map(|(node, _)| *node)),
        )?;
        let body = Dynamic::new(source, move |cx, (selection, trace)| {
            let Some((node, _)) = selection else {
                return inspector::empty("Select a module.");
            };
            let snapshot = owner.borrow().core.snapshot();
            super::inspect::module(
                cx,
                Grid::find(snapshot.document().data(), id),
                super::inspect::Selection {
                    id: *node,
                    show_routing: *trace == Some(*node),
                },
                &modules,
                &nav,
                &owner,
                &feedback,
            )
            .unwrap_or_else(|e| Label::new(e.to_string()).key("error"))
        });
        Ok(panels::editor(
            Element::new(
                format!(
                    "scene-{}-{}",
                    id.as_u64(),
                    snapshot.revision().ordinal().as_u64()
                ),
                pert_ui::ContextMenu::new(
                    ui,
                    Element::new(format!("{}-canvas", view.destination().0), canvas),
                    menu,
                )?,
            ),
            &navigation.panels,
            &self.icons,
        )
        .window(
            panels::browser(
                "modules",
                "Modules",
                Container::new(if empty {
                    inspector::empty(
                        "No modules yet. Choose Add module, or right-click the canvas.",
                    )
                } else {
                    list.key(format!("{}-module-tree", view.destination().0))
                })
                .key(format!(
                    "rows-{}-{}",
                    id.as_u64(),
                    snapshot.revision().ordinal().as_u64()
                )),
                self.icons.synth_module.clone(),
            )
            .actions(remove)
            .expanded(true),
        )
        .window(
            inspector::window(
                &self.icons,
                body.key(format!("{}-inspector-body", view.destination().0)),
                actions,
            )
            .expanded(false),
        )
        .key("local-tools"))
    }
}

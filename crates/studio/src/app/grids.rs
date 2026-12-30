//! Project-backed Note Grid and Mod Grid workspaces.
use super::{
    SongOwner,
    objects::{Browser, Object},
    preview::Workspace,
    workspace::Navigation,
};
use crate::{
    components::status::{Follow, Message},
    document::{Error, app_error},
    views::{
        graph::{CanvasAction, CanvasMemory, Origin},
        grid::{self, Grid, layouts},
        outline::ModuleNavigation,
    },
};
use pert_ui::{RegionLayout, prelude::*};
use perty_project::{
    authoring::{
        operations::{AtomicEdit, EditorEdit, GridEdit, ProjectOperation},
        revision::ProjectSnapshot,
    },
    identity::GraphId,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
mod bindings;
mod inspect;
mod palette;
mod panels;
mod tools;

pub(super) struct Editors {
    icons: Rc<crate::icons::Icons>,
    owner: SongOwner,
    objects: Browser,
    root: Rc<RefCell<Option<WidgetId>>>,
    states: RefCell<BTreeMap<GraphId, panels::State>>,
    memories: RefCell<BTreeMap<GraphId, CanvasMemory<GridEdit>>>,
    nav: std::cell::OnceCell<Box<dyn Fn() -> Option<Navigation>>>,
}
impl Editors {
    /// Sets how to reach the navigation, once, when it is created.
    pub(super) fn navigate_with(&self, nav: impl Fn() -> Option<Navigation> + 'static) {
        self.nav.get_or_init(|| Box::new(nav));
    }

    pub(super) fn new(
        owner: SongOwner,
        objects: Browser,
        root: Rc<RefCell<Option<WidgetId>>>,
        icons: Rc<crate::icons::Icons>,
    ) -> Rc<Self> {
        Rc::new(Self {
            icons,
            owner,
            objects,
            root,
            states: RefCell::default(),
            memories: RefCell::default(),
            nav: std::cell::OnceCell::new(),
        })
    }
    fn selected(&self, view: Workspace) -> Result<Option<GraphId>, Error> {
        Ok(self.objects.current(view)?.and_then(Object::grid))
    }

    pub(super) fn view(
        self: &Rc<Self>,
        ui: &mut Runtime,
        view: Workspace,
    ) -> Result<Element, RuntimeError> {
        let body = self.body(ui, view).map_err(app_error)?;
        Ok(Container::new(body).key(host(view)))
    }

    fn body(self: &Rc<Self>, ui: &mut Runtime, view: Workspace) -> Result<Element, Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        let grid = self.selected(view)?.and_then(|id| Grid::find(data, id));
        let status = ui.signal(Message::default());
        let state = if let Some(g) = grid {
            use std::collections::btree_map::Entry;
            match self.states.borrow_mut().entry(g.id()) {
                Entry::Occupied(mut entry) => {
                    entry.get_mut().reconcile(ui, g)?;
                    entry.get().clone()
                }
                Entry::Vacant(entry) => entry.insert(panels::State::new(ui)?).clone(),
            }
        } else {
            panels::State::new(ui)?
        };
        let tools = self.tools(ui, view, grid, &status, &state)?;
        let center = self.editor(ui, view, grid, status.clone(), &state)?;
        let hint = crate::components::status::fixed(
            ui,
            "Right-click to add a module · Drag between sockets to connect · Drag titles to move · Middle-drag to pan · Ctrl+wheel to zoom",
        );
        let places = (self.nav.get().and_then(|nav| nav()))
            .map_or_else(|| -> Follow { Rc::new(|_, _| Ok(())) }, |nav| nav.places());
        let line =
            crate::components::status::line("grid-status", &status.read_only(), &hint, places)?;
        Ok(RegionLayout::new()
            .fixed()
            .top(tools)
            .center(center)
            .bottom(line)
            .key("grid-body"))
    }

    fn root(&self) -> Result<WidgetId, Error> {
        self.root
            .borrow()
            .clone()
            .ok_or_else(|| "Studio closed".into())
    }

    pub(super) fn refresh(self: &Rc<Self>, ui: &mut Runtime, view: Workspace) -> Result<(), Error> {
        let host = ui
            .find_descendant(&self.root()?, &host(view))?
            .ok_or("Grid workspace missing")?;
        let body = self.body(ui, view)?;
        ui.reconcile_children(&host, vec![body])?;
        Ok(())
    }

    pub(super) fn history(
        self: &Rc<Self>,
        ui: &mut Runtime,
        old: &ProjectSnapshot,
    ) -> Result<(), Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let before = old.document().data();
        let after = snapshot.document().data();
        for (id, memory) in self.memories.borrow().iter() {
            memory.follow(layouts(before, *id), layouts(after, *id))?;
        }
        let bindings = |data: &perty_project::document::ProjectCandidate| {
            data.patterns
                .iter()
                .map(|p| {
                    (
                        p.id,
                        p.note_graph,
                        p.notes
                            .iter()
                            .filter_map(|n| n.note_graph.map(|graph| (n.id, graph)))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let tracks = |data: &perty_project::document::ProjectCandidate| -> Vec<_> {
            data.tracks.iter().map(|track| track.id()).collect()
        };
        for (view, changed) in [
            (
                Workspace::Notes,
                before.note_graphs != after.note_graphs || bindings(before) != bindings(after),
            ),
            // The Scope menu lists the tracks.
            (
                Workspace::Modulation,
                before.mod_grids != after.mod_grids || tracks(before) != tracks(after),
            ),
        ] {
            if changed
                || self
                    .selected(view)?
                    .is_some_and(|id| layouts(before, id) != layouts(after, id))
            {
                self.refresh(ui, view)?;
            }
        }
        Ok(())
    }

    pub(super) fn submit(
        self: &Rc<Self>,
        ui: &mut Runtime,
        view: Workspace,
        edit: GridEdit,
    ) -> Result<(), Error> {
        self.commit(ui, view, vec![ProjectOperation::Grid(edit)], None)
    }

    fn commit(
        self: &Rc<Self>,
        ui: &mut Runtime,
        view: Workspace,
        operations: Vec<ProjectOperation>,
        select: Option<Object>,
    ) -> Result<(), Error> {
        let before = self.owner.borrow().core.snapshot();
        let previous = self.objects.current(view)?;
        let memories = self.memories.borrow().clone();
        let states = self.states.borrow().clone();
        (self.owner.borrow_mut()).apply_all(AtomicEdit::new(operations))?;
        let after = self.owner.borrow().core.snapshot();
        if after.revision() == before.revision() {
            return Ok(());
        }
        let mut show = || -> Result<(), Error> {
            let data = after.document().data();
            let old = before.document().data();
            if let Some(object) = select {
                self.objects.select(object)?.ok_or("Missing grid binding")?;
            }
            if let Some(g) = data
                .note_graphs
                .iter()
                .find(|g| Grid::find(old, g.id).is_none())
            {
                self.objects.select(Object::UnboundGrid(g.id))?;
            }
            if let Some(g) = data
                .mod_grids
                .iter()
                .find(|g| Grid::find(old, g.data().id).is_none())
            {
                self.objects.select(Object::Modulation(g.data().id, None))?;
            }
            self.refresh(ui, view)?;
            super::canvas::refresh_parameters(ui, &self.owner, &self.root()?)
        };
        if let Err(error) = show() {
            let recovery = (|| -> Result<(), Error> {
                // Restore the selection before publishing the old document so a
                // discarded graph never produces a selection-removed warning.
                let cleared = self.objects.restore_selection(view, None);
                crate::song::restore(&mut self.owner.borrow_mut(), after.revision())?;
                self.memories.replace(memories);
                self.states.replace(states);
                self.objects.restore_selection(view, previous)?;
                cleared?;
                self.refresh(ui, view)?;
                super::canvas::refresh_parameters(ui, &self.owner, &self.root()?)
            })();
            if let Err(repair) = recovery {
                return Err(format!("{error}. Grid recovery failed: {repair}").into());
            }
            return Err(error);
        }
        Ok(())
    }

    fn save(&self, id: GraphId) -> Result<(), Error> {
        let memories = self.memories.borrow();
        self.save_as(id, memories.get(&id).ok_or("Grid closed")?)
    }

    /// Saves the positions, then moves the cards and shows them all.
    fn arrange(&self, id: GraphId, actions: &Signal<Option<CanvasAction>>) -> Result<(), Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let grid = Grid::find(snapshot.document().data(), id).ok_or("Grid removed")?;
        let (positions, proposed) = {
            let memories = self.memories.borrow();
            let memory = memories.get(&id).ok_or("Grid closed")?;
            (memory.arranged(grid.links().into_iter())?, memory.fork())
        };
        for &(node, point) in &positions {
            proposed.place_at(node, point);
        }
        self.save_as(id, &proposed)?;
        actions.set(Some(CanvasAction::Arrange(positions)))?;
        Ok(())
    }

    fn save_as(&self, id: GraphId, memory: &CanvasMemory<GridEdit>) -> Result<(), Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let edits =
            memory.position_edits(layouts(snapshot.document().data(), id), |node, position| {
                Some(ProjectOperation::Editor(EditorEdit::SetGridPosition {
                    graph: id,
                    node,
                    position,
                }))
            })?;
        if !edits.is_empty() {
            self.owner.borrow_mut().apply_all(AtomicEdit::new(edits))?;
        }
        Ok(())
    }
}
fn host(view: Workspace) -> String {
    format!("{}-host", view.destination().0)
}

//! The grid tabs' toolbars. Actions use stable project IDs, including the
//! explicit Note Grid output.
use super::*;
use crate::app::canvas_tools::view_tools;
use crate::app::workspace::Editor;
use crate::components::toolbar::{self, Tools};
use pert_ui::{Icon, Menu, MenuItem, component::EventContext};
use perty_project::{
    document::Track,
    mod_grid::{ModGridCandidate, ModGridScope},
    note_grid::NoteGridOutput,
};

impl Editors {
    pub(super) fn tools(
        self: &Rc<Self>,
        ui: &Runtime,
        view: Workspace,
        grid: Option<Grid<'_>>,
        status: &Signal<String>,
        state: &super::panels::State,
    ) -> Result<Element, Error> {
        let nav = self.nav.get().and_then(|nav| nav());
        let nav = nav.ok_or("Navigation closed")?;
        let create = if view == Workspace::Notes {
            GridEdit::CreateNote
        } else {
            GridEdit::CreateMod
        };
        let new = toolbar::primary(
            "new-grid",
            self.icons.tools.grid_new.clone(),
            "New grid",
            format!("Create an empty {}", view.destination().1),
            self.action(view, status, create, None),
        );
        let mut tools = Tools::default()
            .subject(self.objects.navigator(&nav, view)?)?
            .group([new]);
        if let Some(grid) = grid {
            tools = tools.group(self.modules(ui, view, grid, status)?);
            tools = tools.group(match grid {
                Grid::Notes(notes) => self.note_routing(ui, notes, grid, status, &state.gate)?,
                Grid::Mod(modulation) => vec![self.scope(ui, modulation, status)?],
            });
        }
        if let Some(grid) = grid {
            let id = grid.id();
            let (weak, message) = (Rc::downgrade(self), status.clone());
            let actions = state.actions.clone();
            let arrange = move |_: &mut EventContext| {
                if let Some(editors) = weak.upgrade() {
                    message.set(match editors.arrange(id, &actions) {
                        Ok(()) => String::new(),
                        Err(error) => format!("Could not arrange modules. {error}"),
                    })?;
                }
                Ok(())
            };
            let actions = state.actions.clone();
            let send = move |action| actions.set(Some(action)).map(drop);
            tools = tools.group(view_tools(&self.icons, "grid", true, arrange, send));
        }
        // A Mod Grid also reaches notes through the patterns that trigger it.
        let mut links = vec![self.objects.related(&nav, view)];
        if view == Workspace::Modulation {
            links.push(nav.link(Editor::Preview(Workspace::Patterns)));
        }
        Ok(tools.links(links).build(ui, "grid-tools")?)
    }

    /// Adds and removes modules and cables.
    fn modules(
        self: &Rc<Self>,
        ui: &Runtime,
        view: Workspace,
        grid: Grid<'_>,
        status: &Signal<String>,
    ) -> Result<Vec<Element>, Error> {
        let graph = grid.id();
        let names = grid::Names::new(grid)?;
        let key = format!("{}-add-module", view.destination().0);
        let add = Menu::new(ui, "Add module", self.palette(view, grid, status, false)?)?;
        let mut tools = vec![toolbar::explained(
            &key,
            add,
            "Add a module. Right-click the canvas to add one at the pointer",
        )];
        let cables: Vec<_> = names
            .routes(grid)?
            .into_iter()
            .map(|route| {
                let edge = route.edge;
                let edit = GridEdit::Disconnect { graph, edge };
                let run = self.action(view, status, edit, None);
                MenuItem::new(format!("edge-{}", edge.as_u64()), route.label, run)
            })
            .collect();
        let modules: Vec<_> = names
            .into_nodes()
            .map(|(node, title)| {
                let edit = GridEdit::Remove { graph, node };
                let run = self.action(view, status, edit, None);
                MenuItem::new(format!("remove-{}", node.as_u64()), title, run)
            })
            .collect();
        if !modules.is_empty() {
            let menu = Menu::icon(ui, Icon::Delete, "Remove a module", modules)?;
            tools.push(menu.key("remove-module"));
        }
        if !cables.is_empty() {
            let icon = self.icons.tools.cable_remove.clone();
            let menu = Menu::icon(ui, icon, "Disconnect a cable", cables)?;
            tools.push(menu.key("disconnect"));
        }
        Ok(tools)
    }

    /// Whether a Mod Grid runs once for the project or once for each chosen track.
    fn scope(
        self: &Rc<Self>,
        ui: &Runtime,
        grid: &ModGridCandidate,
        status: &Signal<String>,
    ) -> Result<Element, Error> {
        let graph = grid.id;
        let snapshot = self.owner.borrow().core.snapshot();
        let global = grid.scope == ModGridScope::Global;
        // A global grid ignores any tracks that a loaded project lists for it.
        let assigned = if global {
            &[][..]
        } else {
            &grid.assigned_tracks
        };
        let choose = |scope, tracks| {
            let edit = GridEdit::Scope {
                graph,
                scope,
                tracks,
            };
            self.action(Workspace::Modulation, status, edit, None)
        };
        let mut items = vec![
            MenuItem::new("global", "Global", choose(ModGridScope::Global, vec![]))
                .selected_signal(ui.signal(global)),
            MenuItem::separator(),
        ];
        let mut names = Vec::new();
        for track in &snapshot.document().data().tracks {
            let count = assigned.iter().filter(|id| **id == track.id()).count();
            let name = match track {
                Track::Instrument(track) => &track.metadata.name,
                Track::Automation(track) if count > 0 => &track.metadata.name,
                Track::Automation(_) => continue,
            };
            let mut tracks = assigned.to_vec();
            if count > 0 {
                tracks.retain(|id| *id != track.id());
                names.push(name.as_str());
            } else {
                tracks.push(track.id());
            }
            let label = if count > 1 {
                format!("{name} × {count}")
            } else {
                name.clone()
            };
            items.push(
                MenuItem::new(
                    format!("track-{}", track.id().as_u64()),
                    label,
                    choose(ModGridScope::Track, tracks),
                )
                .checked_signal(ui.signal(count > 0)),
            );
        }
        let label = match names.as_slice() {
            _ if global => "Scope · Global".to_owned(),
            [] => "Scope · No tracks".to_owned(),
            [name] => format!("Scope · {name}"),
            names => format!("Scope · {} tracks", names.len()),
        };
        Ok(toolbar::explained(
            "scope",
            Menu::new(ui, label, items)?,
            "Run this grid once for the project, or once for each chosen track",
        ))
    }

    /// Which patterns a Note Grid processes and which module they hear.
    fn note_routing(
        self: &Rc<Self>,
        ui: &Runtime,
        notes: &perty_project::note_grid::NoteGrid,
        grid: Grid<'_>,
        status: &Signal<String>,
        gate: &Signal<bool>,
    ) -> Result<Vec<Element>, Error> {
        let graph = notes.id;
        let names = grid::Names::new(grid)?;
        let name = |node| names.node(node).map(str::to_owned);
        let weak = Rc::downgrade(self);
        let message = status.clone();
        let bindings = pert_ui::Dynamic::new(self.objects.revision(), move |cx, _| {
            let Some(editors) = weak.upgrade() else {
                return Label::new("").key("closed");
            };
            match editors.patterns(cx, graph, &message) {
                Ok(Some(menu)) => menu,
                Ok(None) => Label::new("No available patterns").key("none"),
                Err(error) => Label::new(error.to_string()).key("error"),
            }
        });
        let choose = |output| {
            self.action(
                Workspace::Notes,
                status,
                GridEdit::Output { graph, output },
                None,
            )
        };
        let mut outputs = vec![MenuItem::new(
            "source",
            "Source",
            choose(NoteGridOutput::Source),
        )];
        for node in notes.nodes.iter().filter(|n| n.config.stream_output()) {
            outputs.push(MenuItem::new(
                format!("node-{}", node.id.as_u64()),
                name(node.id)?,
                choose(NoteGridOutput::Node(node.id)),
            ));
        }
        let output = match notes.output {
            NoteGridOutput::Source => "Source".to_owned(),
            NoteGridOutput::Node(node) => name(node)?,
        };
        let output = Menu::new(ui, format!("Output · {output}"), outputs)?;
        Ok(vec![
            toolbar::explained(
                "pattern-menu",
                bindings,
                "Choose the patterns whose notes pass through this grid",
            ),
            toolbar::explained("output", output, "Choose the module whose notes are heard"),
            toolbar::toggle(
                "gate",
                gate,
                self.icons.tools.gate.clone(),
                "Draw gate cables instead of note cables",
            ),
        ])
    }
}

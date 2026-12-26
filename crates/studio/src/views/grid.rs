//! Translate native grid addresses at the edge of the shared canvas.
use super::{
    graph::{Adapter, Cable, Endpoint, GraphCanvas, Origin, Scene, land},
    module::{self, ModuleSpec, Socket},
    outline::ModuleNavigation,
    ports::Signal,
};
use crate::{document::Error, song::Song};
use perty_project::{
    authoring::{
        operations::GridEdit, parameter_fields::grid::GridSource, presentation::PortDirection,
    },
    document::ProjectCandidate,
    editor::NodeLayout,
    graph::GraphEndpoint,
    identity::{GraphId, NodeId},
    mod_grid::ModGridCandidate,
    note_grid::{NoteGrid, NoteGridOutput, NoteInput, NoteSignal},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Grid<'a> {
    Notes(&'a NoteGrid),
    Mod(&'a ModGridCandidate),
}
impl<'a> Grid<'a> {
    pub fn find(data: &'a ProjectCandidate, id: GraphId) -> Option<Self> {
        data.note_graphs
            .iter()
            .find(|g| g.id == id)
            .map(Self::Notes)
            .or_else(|| {
                data.mod_grids
                    .iter()
                    .map(|g| g.data())
                    .find(|g| g.id == id)
                    .map(Self::Mod)
            })
    }
    pub fn id(self) -> GraphId {
        match self {
            Self::Notes(g) => g.id,
            Self::Mod(g) => g.id,
        }
    }
    pub fn nodes(self) -> Vec<(NodeId, GridSource<'a>)> {
        match self {
            Self::Notes(g) => g
                .nodes
                .iter()
                .map(|n| (n.id, GridSource::Note(&n.config)))
                .collect(),
            Self::Mod(g) => g
                .nodes
                .iter()
                .map(|n| (n.id, GridSource::Mod(&n.config)))
                .collect(),
        }
    }
}

impl Grid<'_> {
    /// The modules that each cable joins, from output to input.
    pub fn links(self) -> Vec<(NodeId, NodeId)> {
        match self {
            Self::Notes(g) => g.edges.iter().map(|e| (e.from, e.to)).collect(),
            Self::Mod(g) => (g.edges.iter().map(|e| (e.from.node, e.to.node))).collect(),
        }
    }
}

mod names;
pub(crate) use names::{Names, title};

pub(crate) fn layouts(data: &ProjectCandidate, id: GraphId) -> &[NodeLayout] {
    data.editor
        .layouts
        .iter()
        .find(|l| l.scope.graph() == Some(id))
        .map_or(&[], |l| &l.nodes)
}

pub(crate) struct GridAdapter {
    owner: std::rc::Weak<RefCell<Song>>,
    graph: GraphId,
    addresses: Vec<(Endpoint, String)>,
    occupied: Vec<Endpoint>,
    gate: pert_ui::ReadSignal<bool>,
}
impl Adapter for GridAdapter {
    type Connection = GridEdit;
    const NAME: &'static str = "Grid";
    fn connect(&self, from: Endpoint, to: Endpoint) -> Result<GridEdit, &'static str> {
        if from.module == to.module {
            return Err("Choose a different module");
        }
        if self.occupied.contains(&to) {
            return Err("Disconnect the existing input first");
        }
        let address = |ep| {
            self.addresses
                .iter()
                .find(|(e, _)| *e == ep)
                .map(|(_, key)| key.clone())
                .ok_or("Unknown socket")
        };
        let graph = self.graph;
        let key = |ep| address(ep)?.try_into().map_err(|_| "Invalid port key");
        match (from.port.signal, to.port.signal) {
            (Signal::Notes, Signal::Notes) => Ok(GridEdit::NoteCable {
                graph,
                from: from.module,
                to: to.module,
                signal: NoteSignal::Notes,
                input: NoteInput::Notes,
            }),
            (Signal::Value, Signal::Value) => Ok(GridEdit::NoteCable {
                graph,
                from: from.module,
                to: to.module,
                signal: if self.gate.get().map_err(|_| "Grid closed")? {
                    NoteSignal::Gate
                } else {
                    NoteSignal::Value
                },
                input: NoteInput::Control(key(to)?),
            }),
            (Signal::Notes | Signal::Value, _) | (_, Signal::Notes | Signal::Value) => {
                Err("Match note streams or control ports")
            }
            _ => {
                if !from
                    .port
                    .signal
                    .native()
                    .zip(to.port.signal.native())
                    .is_some_and(|(source, dest)| source.can_drive(dest))
                {
                    return Err("Incompatible modulation signals");
                }
                let endpoint = |ep: Endpoint| {
                    Ok::<_, &'static str>(GraphEndpoint {
                        node: ep.module,
                        port: key(ep)?,
                    })
                };
                Ok(GridEdit::ModCable {
                    graph,
                    from: endpoint(from)?,
                    to: endpoint(to)?,
                })
            }
        }
    }
    fn hint(&self, edit: &GridEdit) -> Result<&'static str, &'static str> {
        let owner = self.owner.upgrade().ok_or("Grid closed")?;
        let snapshot = owner.borrow().core.snapshot();
        edit.preview_cable(snapshot.document().data())
    }
}

fn cables(
    grid: Grid<'_>,
    sockets: &mut BTreeMap<NodeId, Vec<Socket>>,
) -> Result<Vec<Cable>, Error> {
    use PortDirection::{Input, Output};
    let mut end = |node, key: &str, direction, signal| {
        let list = sockets.get_mut(&node).ok_or("Missing grid endpoint")?;
        Ok::<_, Error>(Endpoint::new(node, land(list, key, direction, signal)?))
    };
    match grid {
        Grid::Notes(g) => g
            .edges
            .iter()
            .map(|e| {
                let (key, signal) = match e.signal {
                    NoteSignal::Notes => ("notes", Signal::Notes),
                    NoteSignal::Gate | NoteSignal::Value => ("value", Signal::Value),
                };
                let target = match &e.input {
                    NoteInput::Notes => "notes",
                    NoteInput::Control(key) => key.as_str(),
                };
                Ok(Cable {
                    id: e.id,
                    signal: if e.signal == NoteSignal::Gate {
                        Signal::Gate
                    } else {
                        signal
                    },
                    from: end(e.from, key, Output, signal)?,
                    to: end(e.to, target, Input, signal)?,
                })
            })
            .collect(),
        Grid::Mod(g) => g
            .edges
            .iter()
            .map(|e| {
                let from = end(e.from.node, e.from.port.as_str(), Output, Signal::Control)?;
                Ok(Cable {
                    id: e.id,
                    signal: from.port.signal,
                    from,
                    to: end(e.to.node, e.to.port.as_str(), Input, Signal::Control)?,
                })
            })
            .collect(),
    }
}

pub(crate) fn canvas(
    ui: &mut pert_ui::Runtime,
    owner: &Rc<RefCell<Song>>,
    grid: Grid<'_>,
    navigation: &ModuleNavigation,
    origin: Origin,
    saved: &[NodeLayout],
    gate: pert_ui::ReadSignal<bool>,
) -> Result<GraphCanvas<GridAdapter>, Error> {
    let mut sockets = BTreeMap::new();
    let mut specs = Vec::new();
    let mut categories = BTreeMap::new();
    for (id, source) in grid.nodes() {
        let spec = ModuleSpec::grid(id, source)?;
        sockets.insert(id, spec.kind.sockets()?);
        if let Some(info) = spec.kind.info {
            categories.insert(id, info.category);
        }
        specs.push((id, spec, title(id, source)?));
    }
    let mut scene = Scene::default();
    scene.cables = cables(grid, &mut sockets)?;
    let mut addresses = Vec::new();
    for (id, spec, title) in specs {
        let ports = sockets.remove(&id).ok_or("Missing grid sockets")?;
        let output = matches!(grid,Grid::Notes(g) if g.output==NoteGridOutput::Node(id));
        let chrome = spec
            .kind
            .chrome(&navigation.icons, &title, output.then_some("Output"));
        let links = scene.links(id, &ports, navigation, |node| {
            categories.get(&node).copied()
        });
        let panel = module::panel(ui, owner, spec, &title, links, None, &mut scene.live)?;
        let frame = scene.frame(ui, id, chrome, panel, &ports)?;
        scene.push(id, frame);
        addresses.extend(
            ports
                .into_iter()
                .filter(|s| s.text.is_some())
                .map(|s| (Endpoint::new(id, s.port), s.name)),
        );
    }
    let adapter = GridAdapter {
        owner: Rc::downgrade(owner),
        graph: grid.id(),
        addresses,
        occupied: scene.cables.iter().map(|c| c.to).collect(),
        gate,
    };
    Ok(GraphCanvas::new(adapter, scene, navigation, origin, saved)?)
}

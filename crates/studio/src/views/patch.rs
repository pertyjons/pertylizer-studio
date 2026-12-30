//! Instrument-specific projection and connection rules for the shared canvas.
use super::graph::{Adapter, Cable, Endpoint, GraphCanvas, Origin, Scene};
use super::module_frame::Chrome;
use crate::components::status::Message;
use crate::song::Song;
use pert_ui::{Runtime, component::*};
use perty_project::{
    authoring::operations::GraphConnection,
    document::{InstrumentInstance, ProjectCandidate},
    editor::{EditorLayoutScope, NodeLayout},
    graph::GraphEndpoint,
    identity::{GraphId, NodeId},
};
use std::{cell::RefCell, rc::Rc};

use perty_project::authoring::parameter_domains;

pub(super) fn chrome(
    icons: &crate::icons::Icons,
    title: &str,
    kind: &super::module::ModuleType,
) -> Chrome {
    // A type without any route cannot be heard whatever its settings.
    let mut fields = parameter_domains::fields(kind.variant()).peekable();
    let silent = fields.peek().is_some()
        && fields.all(|field| field.playback_route.starts_with("Unavailable"));
    kind.chrome(icons, title, silent.then_some("No playback route yet"))
}

/// The saved layout entries of one instrument's modules.
pub(crate) fn saved_positions(
    data: &ProjectCandidate,
    instrument: &InstrumentInstance,
) -> Vec<NodeLayout> {
    let graphs = [instrument.patch.graph.id, instrument.channel.inserts.id];
    data.editor
        .layouts
        .iter()
        .filter(|layout| match layout.scope {
            EditorLayoutScope::Instrument { instrument: id } => id == instrument.id,
            EditorLayoutScope::Graph { graph } => graphs.contains(&graph),
        })
        .flat_map(|layout| layout.nodes.iter().cloned())
        .collect()
}

pub(crate) mod probes;
pub(crate) struct Patch {
    instrument: perty_project::identity::InstrumentId,
    menus: Rc<probes::Menus>,
    notice: Signal<Message>,
    song: Rc<RefCell<Song>>,
    sockets: Vec<(Endpoint, GraphId, GraphEndpoint)>,
    routes: ReadSignal<Vec<crate::scripting::matrix::RouteEnds>>,
    shown_route: Signal<Option<(NodeId, perty_project::mod_matrix::ModMatrixPosition)>>,
}

impl Adapter for Patch {
    type Connection = GraphConnection;
    const NAME: &'static str = "Patch canvas";
    fn inspect_audio(
        &self,
        cx: &mut EventContext,
        local: Point,
        node: NodeId,
        socket: Option<Endpoint>,
    ) -> Result<bool, RuntimeError> {
        self.probe(cx, local, node, socket)
    }
    fn connect(&self, from: Endpoint, to: Endpoint) -> Result<GraphConnection, &'static str> {
        let address = |ep: Endpoint| {
            self.sockets
                .iter()
                .find(|(socket, _, _)| socket.module == ep.module && socket.port == ep.port)
                .ok_or("Socket no longer available")
        };
        let (_, source_graph, from) = address(from)?;
        let (_, target_graph, to) = address(to)?;
        if source_graph != target_graph {
            return Err("Choose ports in the same graph");
        }
        Ok(GraphConnection {
            graph: *source_graph,
            from: from.clone(),
            to: to.clone(),
        })
    }
    fn hint(&self, cable: &GraphConnection) -> Result<&'static str, &'static str> {
        self.song.borrow().cable_hint(cable)
    }
    fn related(
        &self,
        cx: &mut UpdateContext,
        selected: Option<NodeId>,
    ) -> Result<Vec<NodeId>, RuntimeError> {
        let routes = cx.read_paint(&self.routes)?;
        Ok(match cx.read_paint(&self.shown_route.read_only())? {
            Some((matrix, slot)) if selected == Some(matrix) => routes
                .iter()
                .find(|r| r.matrix == matrix && r.slot == slot)
                .map(|route| route.ends().filter(|id| *id != matrix).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        })
    }
}

pub(crate) struct MonitorCard {
    pub card: CardBuilder,
    pub menus: Rc<probes::Menus>,
    pub notice: Signal<Message>,
    pub open: OpenMonitor,
}
type OpenMonitor = Rc<
    dyn Fn(
        &mut Runtime,
        perty_render::owned_patch::jobs::ObservationTarget,
    ) -> Result<(), RuntimeError>,
>;
pub(crate) type CardBuilder =
    Rc<dyn Fn(&Runtime, &perty_project::graph::GraphNode) -> Result<Option<Element>, RuntimeError>>;
mod names;
pub(crate) use names::PatchNames;
mod stockholm;
pub(crate) use stockholm::{Surroundings, instrument};

//! Resolve only authored audio observation points and already routed voice outputs.
use super::*;
use perty_engine::plan::VoiceInstanceIndex;
use perty_project::{
    authoring::{presentation::PortDirection, revision::ProjectRevision},
    graph::NodeDefinition,
    identity::InstrumentId,
};
use perty_render::owned_patch::jobs::ObservationTarget;

pub(crate) enum Action {
    Branch(GraphEndpoint),
    Listen(ObservationTarget),
}
pub(crate) struct Request {
    pub instrument: InstrumentId,
    pub revision: ProjectRevision,
    pub action: Action,
}
#[derive(Default)]
pub(crate) struct Menus {
    pub branch: RefCell<Option<pert_ui::ContextMenuController>>,
    pub listen: RefCell<Option<pert_ui::ContextMenuController>>,
    pub request: RefCell<Option<Request>>,
}
pub(crate) fn observer(node: &perty_project::graph::GraphNode) -> Option<ObservationTarget> {
    match node.definition {
        NodeDefinition::SignalMonitor(_) => Some(ObservationTarget::VoiceObserverNode {
            node: node.id,
            instance: VoiceInstanceIndex::FIRST,
        }),
        NodeDefinition::SpectrumAnalyzer(_)
        | NodeDefinition::LevelMeter(_)
        | NodeDefinition::Oscilloscope(_) => {
            Some(ObservationTarget::ObserverNode { node: node.id })
        }
        _ => None,
    }
}
// Both the outlet and its cable carry PatchNames::for_patch's resolved
// signal, including mixers driven exclusively by control sources.
pub(super) fn can_branch(
    port: crate::views::ports::Port,
    definition: &NodeDefinition,
    graph: &perty_project::graph::GraphDefinition,
    source: &GraphEndpoint,
) -> bool {
    port.direction == PortDirection::Output
        && port.signal == crate::views::ports::Signal::Audio
        && !matches!(definition, NodeDefinition::Script(_))
        && graph.edges.iter().any(|e| e.from == *source)
}

impl Patch {
    pub(super) fn probe(
        &self,
        cx: &mut EventContext,
        local: Point,
        id: NodeId,
        socket: Option<Endpoint>,
    ) -> Result<bool, RuntimeError> {
        let snapshot = self.song.borrow().core.snapshot();
        let Some(instrument) = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == self.instrument)
        else {
            return Ok(false);
        };
        let graph = &instrument.patch.graph;
        let Some(node) = graph
            .nodes
            .iter()
            .chain(&instrument.channel.inserts.nodes)
            .find(|n| n.id == id)
        else {
            return Ok(false);
        };
        let action = if let Some(target) = observer(node) {
            Action::Listen(target)
        } else if matches!(node.definition, NodeDefinition::StereoOutput(_))
            && graph.output.as_ref().is_some_and(|p| p.node == id)
        {
            Action::Listen(ObservationTarget::InstrumentVoiceOutput {
                instrument: self.instrument,
                instance: VoiceInstanceIndex::FIRST,
            })
        } else {
            let Some(output) = socket else {
                return Ok(false);
            };
            if output.port.direction != PortDirection::Output {
                return Ok(false);
            }
            let Some((_, _, source)) = self
                .sockets
                .iter()
                .find(|(s, g, _)| *s == output && *g == graph.id)
            else {
                return Ok(false);
            };
            if !can_branch(output.port, &node.definition, graph, source) {
                self.notice.set(
                    "Monitoring requires a connected voice audio output with a verified port"
                        .into(),
                )?;
                return Ok(true);
            }
            Action::Branch(source.clone())
        };
        let menus = &self.menus;
        let menu = match action {
            Action::Branch(_) => &menus.branch,
            Action::Listen(_) => &menus.listen,
        };
        let context = cx.command_context(pert_ui::CommandSource::Menu);
        if let Some(menu) = menu.borrow().as_ref()
            && menu.open(Some(local), &context)?
        {
            menus.request.replace(Some(Request {
                instrument: self.instrument,
                revision: snapshot.revision(),
                action,
            }));
        } else {
            self.notice.set("Monitor menu unavailable".into())?;
        }
        Ok(true)
    }
}

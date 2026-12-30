//! The effects of a track's instrument, a return or the master, in the order the sound
//! passes them.
use crate::{
    app::patch::canvas::creation::{factory, wet},
    document::Error,
};
use perty_files::native_project::NativeServiceError;
use perty_project::{
    authoring::{
        operations::{
            DeleteEntity, DiagnosticCode, EditorEdit, GraphEdit, GraphTarget, InstrumentGraph,
            NodeDraft, ProjectOperation as Op,
        },
        presentation::{Category, ModulePresentation, modules},
        revision::ProjectSnapshot,
    },
    document::ProjectCandidate,
    graph::{GraphDefinition, GraphNode},
    identity::{BusId, InstrumentId, NodeId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum ChainId {
    Channel(InstrumentId),
    Return(BusId),
    Master(BusId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Up,
    Down,
}

/// One chain as a snapshot holds it.
pub(super) struct Chain<'a> {
    id: ChainId,
    data: &'a ProjectCandidate,
    graph: &'a GraphDefinition,
    order: &'a [NodeId],
}

/// The effects that a chain can get. Analysis modules stay in Analyze and on the canvas.
pub(super) fn catalogue() -> impl Iterator<Item = &'static ModulePresentation> {
    modules().filter(|module| {
        module.instrument_graph == Some(InstrumentGraph::Channel)
            && module.category == Category::Effect
    })
}

impl ChainId {
    /// The key of the chain's page.
    pub fn key(self) -> String {
        match self {
            Self::Channel(id) => format!("effects-channel-{}", id.as_u64()),
            Self::Return(id) => format!("effects-return-{}", id.as_u64()),
            Self::Master(id) => format!("effects-master-{}", id.as_u64()),
        }
    }

    pub(super) fn read(self, s: &ProjectSnapshot) -> Result<Chain<'_>, Error> {
        let data = s.document().data();
        let (graph, order) = match self {
            Self::Channel(id) => {
                let instrument = (data.instruments.iter())
                    .find(|instrument| instrument.id == id)
                    .ok_or("Instrument removed")?;
                let channel = &instrument.channel;
                (&channel.inserts, &channel.insert_order)
            }
            Self::Return(id) => {
                let bus = super::strips::bus(data, id)?;
                (&bus.effects, &bus.effect_order)
            }
            Self::Master(id) if id == data.master.id => {
                (&data.master.effects, &data.master.effect_order)
            }
            Self::Master(_) => return Err("Master bus removed".into()),
        };
        Ok(Chain {
            id: self,
            data,
            graph,
            order,
        })
    }
}

impl<'a> Chain<'a> {
    pub fn nodes(&self) -> Result<Vec<&'a GraphNode>, Error> {
        (self.order.iter())
            .map(|id| {
                (self.graph.nodes.iter())
                    .find(|node| node.id == *id)
                    .ok_or_else(|| "The effect order names a missing effect".into())
            })
            .collect()
    }

    /// Adds an effect last. Tracks already play dry, so the first effect of a return
    /// passes only its own sound.
    pub fn add(&self, kind: &str) -> Result<Vec<Op>, Error> {
        if !catalogue().any(|module| module.variant == kind) {
            return Err(format!("{kind} is not an effect").into());
        }
        let factory = if self.order.is_empty() && matches!(self.id, ChainId::Return(_)) {
            wet(kind)?
        } else {
            factory(kind, None)?
        };
        Ok(vec![Op::AddNode {
            graph: GraphTarget::Existing(self.graph.id),
            draft: NodeDraft {
                description: String::new(),
                factory,
            },
        }])
    }

    /// Exchanges an effect with its neighbour. At the end of the chain nothing changes.
    pub fn shift(&self, node: NodeId, direction: Direction) -> Result<Vec<Op>, Error> {
        let at = self.position(node)?;
        let other = match direction {
            Direction::Up => at.checked_sub(1),
            Direction::Down => Some(at + 1).filter(|next| *next < self.order.len()),
        };
        let Some(other) = other else {
            return Ok(Vec::new());
        };
        let mut order = self.order.to_vec();
        order.swap(at, other);
        Ok(vec![self.set_order(order)])
    }

    /// Removes an effect with its cables and saved position. What names it from outside
    /// the chain stays and refuses the edit.
    pub fn remove(&self, node: NodeId) -> Result<Vec<Op>, Error> {
        self.position(node)?;
        let graph = self.graph.id;
        let mut ops: Vec<_> = (self.data.editor.layouts.iter())
            .filter(|layout| {
                layout.nodes.iter().any(|placed| placed.node == node)
                    || layout.groups.iter().any(|group| {
                        group.members.contains(&node)
                            || (group.inputs.iter().chain(&group.outputs))
                                .any(|port| port.node == node)
                    })
            })
            .map(|layout| {
                Op::Editor(EditorEdit::RemoveNodeReferences {
                    layout: layout.id,
                    node,
                })
            })
            .collect();
        ops.extend(
            (self.graph.edges.iter())
                .filter(|edge| edge.from.node == node || edge.to.node == node)
                .map(|edge| {
                    Op::Graph(GraphEdit::Disconnect {
                        graph,
                        edge: edge.id,
                    })
                }),
        );
        if (self.graph.output.as_ref()).is_some_and(|output| output.node == node) {
            ops.push(Op::Graph(GraphEdit::SetOutput {
                graph,
                output: None,
            }));
        }
        let kept = self.order.iter().copied().filter(|id| *id != node);
        ops.push(self.set_order(kept.collect()));
        ops.push(Op::Delete(DeleteEntity::Node { graph, node }));
        Ok(ops)
    }

    fn position(&self, node: NodeId) -> Result<usize, Error> {
        (self.order.iter().position(|id| *id == node)).ok_or_else(|| "Effect removed".into())
    }

    fn set_order(&self, order: Vec<NodeId>) -> Op {
        Op::Graph(GraphEdit::SetEffectOrder {
            graph: self.graph.id,
            order,
        })
    }
}

/// Whether an edit was refused because something still refers to what it removes.
pub(in crate::app) fn in_use(error: &Error) -> bool {
    matches!(
        error.downcast_ref::<NativeServiceError>(),
        Some(NativeServiceError::IncompleteEdit(diagnostics))
            if diagnostics.iter().any(|d| d.code == DiagnosticCode::ReferenceInUse)
    )
}

/// Why an effect stays.
pub(super) fn refusal(error: &Error) -> String {
    if in_use(error) {
        "This effect is still used by automation, a Mod Grid or a clip. Remove that first."
            .to_owned()
    } else {
        error.to_string()
    }
}

#[cfg(test)]
mod tests;

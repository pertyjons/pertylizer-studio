//! The effects of a track's instrument, a return or the master, in the order the sound
//! passes them.
use crate::{
    app::{
        patch::canvas::creation::{factory, wet},
        removal,
    },
    components::status::Message,
    document::Error,
};
use perty_project::{
    authoring::{
        operations::{GraphEdit, GraphTarget, InstrumentGraph, NodeDraft, ProjectOperation as Op},
        presentation::{Category, ModulePresentation, modules},
        revision::ProjectSnapshot,
    },
    document::ProjectCandidate,
    graph::{Effect, EffectChain},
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
    chain: &'a EffectChain,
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
        let chain = match self {
            Self::Channel(id) => {
                let instrument = (data.instruments.iter())
                    .find(|instrument| instrument.id == id)
                    .ok_or("Instrument removed")?;
                &instrument.channel.inserts
            }
            Self::Return(id) => &super::strips::bus(data, id)?.effects,
            Self::Master(id) if id == data.master.id => &data.master.effects,
            Self::Master(_) => return Err("Master bus removed".into()),
        };
        Ok(Chain {
            id: self,
            data,
            chain,
        })
    }
}

impl<'a> Chain<'a> {
    pub fn effects(&self) -> &'a [Effect] {
        &self.chain.effects
    }

    /// Adds an effect last. Tracks already play dry, so the first effect of a return
    /// passes only its own sound.
    pub fn add(&self, kind: &str) -> Result<Vec<Op>, Error> {
        if !catalogue().any(|module| module.variant == kind) {
            return Err(format!("{kind} is not an effect").into());
        }
        let factory = if self.chain.effects.is_empty() && matches!(self.id, ChainId::Return(_)) {
            wet(kind)?
        } else {
            factory(kind, None)?
        };
        Ok(vec![Op::AddNode {
            graph: GraphTarget::Existing(self.chain.id),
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
            Direction::Down => Some(at + 1).filter(|next| *next < self.chain.effects.len()),
        };
        let Some(other) = other else {
            return Ok(Vec::new());
        };
        let mut order: Vec<NodeId> = self.chain.nodes().map(|n| n.id).collect();
        order.swap(at, other);
        Ok(vec![Op::Graph(GraphEdit::SetEffectOrder {
            graph: self.chain.id,
            order,
        })])
    }

    /// Toggles bypass on one effect in the chain.
    pub fn toggle_bypass(&self, node: NodeId) -> Result<Vec<Op>, Error> {
        let effect = self.chain.effect(node).ok_or("Effect removed")?;
        Ok(vec![Op::Graph(GraphEdit::SetEffectBypass {
            graph: self.chain.id,
            node,
            bypassed: !effect.bypassed,
        })])
    }

    /// Removes an effect with its saved position. What names it from outside
    /// the chain stays and refuses the edit.
    pub fn remove(&self, node: NodeId) -> Result<Vec<Op>, Message> {
        self.position(node)?;
        match self.id {
            ChainId::Channel(id) => removal::effect(self.data, self.chain.id, id, node),
            ChainId::Return(id) | ChainId::Master(id) => {
                removal::effect(self.data, self.chain.id, id, node)
            }
        }
    }

    fn position(&self, node: NodeId) -> Result<usize, Error> {
        (self.chain.effects.iter().position(|e| e.node.id == node))
            .ok_or_else(|| "Effect removed".into())
    }
}

#[cfg(test)]
mod tests;

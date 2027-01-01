//! New settings for a playing plan: the same graph with other prepared values.
//!
//! The edited graph is compiled whole under the identity of the plan that plays, and is
//! accepted only when nothing but settings differs. The renderer then exchanges the plan
//! between two quanta and keeps every node state, history and voice. No list of fields
//! decides what may change; the two compiled plans do.
use crate::{
    compile::{RenderConfig, compile_as},
    diagnostics::CompileError,
    ir::GraphIr,
    node::kernels::{NodeState, PreparedNode, history_frames},
    plan::{CompiledPlan, ControlRate, NodeSlot, NodeStep, PlanOp, VoiceInstanceIndex},
};
use std::{collections::BTreeMap, sync::Arc};
use thiserror::Error;

/// Why an edit needs a new plan instead of new settings.
#[derive(Debug, Error)]
pub enum SettingsRefusal {
    #[error("the edited graph does not compile: {0}")]
    Compile(#[from] CompileError),
    #[error("the edit changes the structure of the plan")]
    Structure,
    #[error("the edit changes the memory or the tables of a {0}")]
    History(NodeName),
    #[error("the edit changes what the state of a {0} starts from")]
    State(NodeName),
    #[error("the edit changes a value that a {0} takes at exact samples")]
    SampleControl(NodeName),
}

/// The settings were prepared for another plan than the one that plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the settings were prepared for another plan than the one that plays")]
pub struct StaleSettings;

/// Why checked settings do not play yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SettingsNotTaken {
    /// Something that was sent before must reach the renderer first.
    #[error("an earlier change is on its way to the renderer")]
    Busy,
    #[error(transparent)]
    Stale(#[from] StaleSettings),
}

/// The kind of a prepared node, for a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeName(String);

impl NodeName {
    fn of(node: &PreparedNode) -> Self {
        let text = format!("{node:?}");
        let end = text.find([' ', '{', '(']).unwrap_or(text.len());
        Self(text[..end].to_owned())
    }
}

impl std::fmt::Display for NodeName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Settings checked against the plan they replace, ready for the audio thread.
///
/// It holds both plans, so the exchange allocates nothing and frees nothing. Drop it off
/// the audio thread after the exchange.
#[derive(Debug)]
#[must_use]
pub struct SettingsUpdate {
    from: Arc<CompiledPlan>,
    to: Arc<CompiledPlan>,
    /// The count of `to` that the renderer takes, against its count of `from`.
    pub(crate) exchanged: Arc<CompiledPlan>,
}

impl SettingsUpdate {
    /// Compile `ir` and compare it with the plan that plays. Off the audio thread only.
    pub fn prepare(
        running: &Arc<CompiledPlan>,
        ir: &GraphIr,
        config: &RenderConfig,
    ) -> Result<Self, SettingsRefusal> {
        let next = compile_as(ir, config, running.id()).into_plan()?;
        if !next.differs_only_in_settings(running) {
            return Err(SettingsRefusal::Structure);
        }
        let mut checked = vec![false; next.prepared_nodes().len()];
        for op in next.ops() {
            let PlanOp::Node(step) = op else { continue };
            let record = step.prepared().index();
            let (Some(old), Some(new), Some(checked)) = (
                running.prepared_nodes().get(record),
                next.prepared_nodes().get(record),
                checked.get_mut(record),
            ) else {
                return Err(SettingsRefusal::Structure);
            };
            // The voices of one node share the record.
            if !std::mem::replace(checked, true) && old != new {
                check_node(old, new)?;
            }
        }
        let targets = running.parameter_targets().iter();
        for (old, new) in targets.zip(next.parameter_targets()) {
            // A kernel keeps such a value in its state from the last edge that wrote it.
            if old.base != new.base && new.rate == ControlRate::Sample {
                let node = next.prepared_for_node(new.node);
                return Err(node.map_or(SettingsRefusal::Structure, |node| {
                    SettingsRefusal::SampleControl(NodeName::of(node))
                }));
            }
        }
        let to = Arc::new(next);
        Ok(Self {
            from: Arc::clone(running),
            exchanged: Arc::clone(&to),
            to,
        })
    }

    /// The plan with the new settings.
    #[must_use]
    pub fn plan(&self) -> &Arc<CompiledPlan> {
        &self.to
    }

    /// Whether `plan` is the one to replace, and the exchange has not been made yet.
    pub(crate) fn replaces(&self, plan: &Arc<CompiledPlan>) -> bool {
        Arc::ptr_eq(&self.from, plan) && Arc::ptr_eq(&self.to, &self.exchanged)
    }
}

/// Whether the state and history that `old` built still serve `new`.
///
/// Building both states answers it for a new node kind too. A value that a voice takes when its
/// note starts, such as the pan of a key, changes with the next note.
fn check_node(old: &PreparedNode, new: &PreparedNode) -> Result<(), SettingsRefusal> {
    if std::mem::discriminant(old) != std::mem::discriminant(new) {
        return Err(SettingsRefusal::Structure);
    }
    if history_frames(old) != history_frames(new) || !crate::node::same_tables(old, new) {
        return Err(SettingsRefusal::History(NodeName::of(new)));
    }
    if first_state(old) != first_state(new) || !NodeState::serves(old, new) {
        return Err(SettingsRefusal::State(NodeName::of(new)));
    }
    Ok(())
}

/// The states outside the voices that `new` takes over from `old`: those that both plans have
/// and that mean the same in both. Everything else starts afresh.
pub(crate) fn lasting_states(old: &CompiledPlan, new: &CompiledPlan) -> Vec<(NodeSlot, NodeSlot)> {
    let (before, after) = (steps(old), steps(new));
    let found: BTreeMap<_, _> = old.lasting().iter().copied().collect();
    let serves = |from: NodeSlot, into: NodeSlot| {
        let (a, b) = (before.get(&from.index())?, after.get(&into.index())?);
        let was = old.prepared_nodes().get(a.prepared().index())?;
        let is = new.prepared_nodes().get(b.prepared().index())?;
        // The registers of a script belong to its own program.
        let same = a.out_layout() == b.out_layout()
            && a.processing_rate == b.processing_rate
            && !matches!(is, PreparedNode::Script { .. })
            && check_node(was, is).is_ok();
        same.then_some((from, into))
    };
    let pairs = new.lasting().iter();
    pairs
        .filter_map(|(identity, into)| serves(*found.get(identity)?, *into))
        .collect()
}

fn steps(plan: &CompiledPlan) -> BTreeMap<usize, &NodeStep> {
    let nodes = plan.ops().iter().filter_map(|op| match op {
        PlanOp::Node(step) => Some((step.node().index(), step)),
        _ => None,
    });
    nodes.collect()
}

/// The state of the second voice, which also shows a seed that only later voices use.
fn first_state(node: &PreparedNode) -> NodeState {
    let mut state = NodeState::initial(node);
    state.initialize_noise_instance(node, VoiceInstanceIndex::measured(1));
    state
}

#[cfg(test)]
mod tests;

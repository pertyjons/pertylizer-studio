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
    plan::{CompiledPlan, ControlRate, PlanOp},
    quantities::ChannelLayout,
};
use std::sync::Arc;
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
    /// Rows of the target table whose stored base differs.
    pub(crate) rows: Box<[usize]>,
    /// State records whose prepared record differs.
    pub(crate) states: Box<[usize]>,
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
        let mut states = Vec::new();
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
            if old == new {
                continue;
            }
            // The voices of one node share the record.
            if !std::mem::replace(checked, true) {
                check_node(old, new, step.out_layout())?;
            }
            states.push(step.node().index());
        }
        let mut rows = Vec::new();
        let targets = running.parameter_targets().iter();
        for (row, (old, new)) in targets.zip(next.parameter_targets()).enumerate() {
            if old.base == new.base {
                continue;
            }
            // A kernel keeps such a value in its state from the last edge that wrote it.
            if new.rate == ControlRate::Sample {
                let node = next.prepared_for_node(new.node);
                return Err(node.map_or(SettingsRefusal::Structure, |node| {
                    SettingsRefusal::SampleControl(NodeName::of(node))
                }));
            }
            rows.push(row);
        }
        let to = Arc::new(next);
        Ok(Self {
            states: states.into(),
            rows: rows.into(),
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

    pub(crate) fn replaces(&self, plan: &Arc<CompiledPlan>) -> bool {
        Arc::ptr_eq(&self.from, plan)
    }
}

/// Whether the state and history that `old` built still serve `new`.
///
/// Both questions are answered by building them, so a new node kind needs no entry here.
fn check_node(
    old: &PreparedNode,
    new: &PreparedNode,
    layout: ChannelLayout,
) -> Result<(), SettingsRefusal> {
    if std::mem::discriminant(old) != std::mem::discriminant(new) {
        return Err(SettingsRefusal::Structure);
    }
    let tables = history(new, layout);
    if tables.is_none() || tables != history(old, layout) {
        return Err(SettingsRefusal::History(NodeName::of(new)));
    }
    let state = NodeState::initial(new);
    if state != NodeState::initial(old) && !state.follows_slots() {
        return Err(SettingsRefusal::State(NodeName::of(new)));
    }
    Ok(())
}

/// The memory a node starts with, or `None` where it cannot be built.
fn history(node: &PreparedNode, layout: ChannelLayout) -> Option<Vec<f32>> {
    let mut buffer = vec![0.0; history_frames(node) * layout.channels()];
    crate::node::initialize_history(node, &mut buffer).then_some(buffer)
}

#[cfg(test)]
mod tests;

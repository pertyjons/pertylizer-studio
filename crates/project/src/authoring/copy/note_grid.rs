//! Saved Note Grid copies preserve authoring data without compiling or admitting it.

use super::{
    CopyContext, CopyModelBindings, CopyModelError, editor::associated_layout, graph::owned,
};
use crate::{
    editor::GraphLayout,
    identity_table::EntityIdentity,
    note_grid::{
        Arpeggiator, ChordSelection, NoteGrid, NoteGridConfig, NoteGridEdge, NoteGridNode,
        NoteGridOutput, NoteInput, NoteSignal,
    },
};
use std::collections::BTreeSet;

/// Combined captured destination graphs and a delta of fresh associated layouts.
/// Append the layouts exactly once when composing individual deltas. When using
/// CopyIdentityPlan::copy_editor, use its aggregate instead of these deltas.
/// A whole candidate must still pass custody and root validation before publication.
#[derive(Debug)]
#[must_use]
pub struct CopiedNoteGrids {
    /// Captured destination graph pool plus selected fresh graphs.
    pub graphs: Vec<NoteGrid>,
    /// Selected fresh layouts only; existing destination layouts are not included.
    pub layouts: Vec<GraphLayout>,
}
impl CopyContext {
    pub fn copy_note_grids(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedNoteGrids, CopyModelError> {
        bindings.check_plan(self)?;
        let source = self.source.project()?.data();
        let mut graphs = Vec::new();
        let mut layouts = Vec::new();
        for graph in source
            .note_graphs
            .iter()
            .filter(|g| self.closure.contains(g.id))
        {
            graphs.push(copy_graph(self, graph)?);
        }
        for layout in source.editor.layouts.iter().filter(|layout| {
            source.note_graphs.iter().any(|graph| {
                Some(graph.id) == layout.scope.graph() && self.closure.contains(graph.id)
            })
        }) {
            if !self.closure.contains(layout.id) {
                return Err(CopyModelError::LayoutNotSelected(layout.id));
            }
            layouts.push(associated_layout(self, layout)?);
        }
        verify_coverage(self, &graphs, &layouts)?;
        let destination = self.destination.document().data();
        graphs.extend(destination.note_graphs.iter().cloned());
        graphs.sort_by_key(|g| g.id);
        Ok(CopiedNoteGrids { graphs, layouts })
    }
}
fn copy_graph(plan: &CopyContext, graph: &NoteGrid) -> Result<NoteGrid, CopyModelError> {
    let NoteGrid {
        id,
        name,
        description,
        color,
        nodes,
        edges,
        output,
    } = graph;
    Ok(NoteGrid {
        id: owned(plan, *id)?,
        name: name.clone(),
        description: description.clone(),
        color: *color,
        nodes: nodes
            .iter()
            .map(|node| {
                let NoteGridNode {
                    id,
                    description,
                    config,
                } = node;
                classify_config(config);
                Ok(NoteGridNode {
                    id: owned(plan, *id)?,
                    description: description.clone(),
                    config: config.clone(),
                })
            })
            .collect::<Result<_, CopyModelError>>()?,
        edges: edges
            .iter()
            .map(|edge| {
                let NoteGridEdge {
                    id,
                    from,
                    to,
                    signal,
                    input,
                } = edge;
                Ok(NoteGridEdge {
                    id: owned(plan, *id)?,
                    from: owned(plan, *from)?,
                    to: owned(plan, *to)?,
                    signal: match signal {
                        NoteSignal::Notes => NoteSignal::Notes,
                        NoteSignal::Value => NoteSignal::Value,
                        NoteSignal::Gate => NoteSignal::Gate,
                    },
                    input: match input {
                        NoteInput::Notes => NoteInput::Notes,
                        NoteInput::Control(port) => NoteInput::Control(port.clone()),
                    },
                })
            })
            .collect::<Result<_, CopyModelError>>()?,
        output: match output {
            NoteGridOutput::Source => NoteGridOutput::Source,
            NoteGridOutput::Node(id) => NoteGridOutput::Node(owned(plan, *id)?),
        },
    })
}
fn classify_config(config: &NoteGridConfig) {
    match config {
        NoteGridConfig::ScaleQuantize { root: _, mask: _ } => {}
        NoteGridConfig::Chord {
            intervals: _,
            selection,
            strum: _,
            direction: _,
        } => match selection {
            ChordSelection::All | ChordSelection::Prefix(_) => {}
        },
        NoteGridConfig::Arpeggiator(arp) => {
            let Arpeggiator {
                mode: _,
                rate: _,
                octaves: _,
                gate: _,
                swing: _,
                velocity: _,
                latch: _,
                legato: _,
                continuous_phase: _,
                custom: _,
            } = arp;
        }
        NoteGridConfig::Humanize {
            velocity: _,
            gate: _,
            seed: _,
        } => {}
        NoteGridConfig::Euclidean {
            steps: _,
            pulses: _,
            rotation: _,
            step_length: _,
            pitch: _,
            velocity: _,
        } => {}
        NoteGridConfig::ProbabilityGate {
            probability: _,
            seed: _,
        } => {}
        NoteGridConfig::NoteLfo {
            shape: _,
            period: _,
            phase: _,
            depth: _,
        } => {}
        NoteGridConfig::StepLfo {
            steps: _,
            step_length: _,
        } => {}
        NoteGridConfig::Envelope {
            attack: _,
            decay: _,
            peak: _,
            trigger: _,
        } => {}
        NoteGridConfig::Script { source: _ } => {}
        NoteGridConfig::Delay {
            version: _,
            delay: _,
            repeats: _,
            feedback: _,
        } => {}
        NoteGridConfig::Ratchet {
            step_length: _,
            count: _,
            decay: _,
        } => {}
    }
}
fn identities<'a>(
    graphs: &[NoteGrid],
    layouts: impl IntoIterator<Item = &'a GraphLayout>,
) -> Vec<EntityIdentity> {
    let mut ids = Vec::new();
    for graph in graphs {
        ids.push(EntityIdentity::of(graph.id));
        ids.extend(graph.nodes.iter().map(|n| EntityIdentity::of(n.id)));
        ids.extend(graph.edges.iter().map(|e| EntityIdentity::of(e.id)));
    }
    for layout in layouts {
        ids.push(EntityIdentity::of(layout.id));
        ids.extend(layout.groups.iter().map(|g| EntityIdentity::of(g.id)));
    }
    ids
}
fn verify_coverage(
    plan: &CopyContext,
    graphs: &[NoteGrid],
    layouts: &[GraphLayout],
) -> Result<(), CopyModelError> {
    let source = plan.source.project()?.data();
    let associated = source.editor.layouts.iter().filter(|l| {
        source
            .note_graphs
            .iter()
            .any(|g| Some(g.id) == l.scope.graph())
    });
    let source_ids: BTreeSet<_> = identities(&source.note_graphs, associated)
        .into_iter()
        .collect();
    let mut remaining: BTreeSet<_> = plan
        .mappings()
        .filter(|(s, _)| source_ids.contains(s))
        .map(|(_, d)| d)
        .collect();
    for id in identities(graphs, layouts) {
        if !remaining.remove(&id) {
            return Err(CopyModelError::NoteGridCoverage(id));
        }
    }
    if let Some(missing) = remaining.first() {
        return Err(CopyModelError::NoteGridCoverage(*missing));
    }
    Ok(())
}

impl super::CopyIdentityPlan {
    pub fn copy_note_grids(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedNoteGrids, CopyModelError> {
        self.context.copy_note_grids(bindings)
    }
}

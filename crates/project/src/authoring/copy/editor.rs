//! Owned-only associated graph editor intent, never layout reattachment.

use super::{CopyContext, CopyModelBindings, CopyModelError, graph::owned};
use crate::{
    editor::{
        EditorLayoutScope, EditorMetadata, EditorRowGrid, ExposedPort, GraphLayout, ModuleGroup,
        NodeLayout, NoteLaneIntent,
    },
    identity_table::EntityIdentity,
};
use std::collections::BTreeSet;

pub(super) fn associated_layout(
    plan: &CopyContext,
    source: &GraphLayout,
) -> Result<GraphLayout, CopyModelError> {
    let GraphLayout {
        version,
        id,
        scope,
        nodes,
        groups,
        viewport,
    } = source;
    Ok(GraphLayout {
        version: *version,
        id: owned(plan, *id)?,
        scope: match scope {
            EditorLayoutScope::Graph { graph } => EditorLayoutScope::Graph {
                graph: owned(plan, *graph)?,
            },
            EditorLayoutScope::Instrument { instrument } => EditorLayoutScope::Instrument {
                instrument: owned(plan, *instrument)?,
            },
        },
        nodes: copy_layout_nodes(plan, nodes)?,
        groups: copy_layout_groups(plan, groups)?,
        viewport: *viewport,
    })
}

pub(super) fn copy_layout_nodes(
    plan: &CopyContext,
    nodes: &[NodeLayout],
) -> Result<Vec<NodeLayout>, CopyModelError> {
    nodes
        .iter()
        .map(|node| {
            let NodeLayout { node, position } = node;
            Ok(NodeLayout {
                node: owned(plan, *node)?,
                position: *position,
            })
        })
        .collect::<Result<Vec<_>, CopyModelError>>()
}
pub(super) fn copy_layout_groups(
    plan: &CopyContext,
    groups: &[ModuleGroup],
) -> Result<Vec<ModuleGroup>, CopyModelError> {
    groups
        .iter()
        .map(|group| {
            let ModuleGroup {
                id,
                name,
                color,
                position,
                collapsed,
                members,
                inputs,
                outputs,
            } = group;
            Ok(ModuleGroup {
                id: owned(plan, *id)?,
                name: name.clone(),
                color: *color,
                position: *position,
                collapsed: *collapsed,
                members: members
                    .iter()
                    .map(|node| owned(plan, *node))
                    .collect::<Result<Vec<_>, _>>()?,
                inputs: inputs
                    .iter()
                    .map(|port| exposed_port(plan, port))
                    .collect::<Result<Vec<_>, _>>()?,
                outputs: outputs
                    .iter()
                    .map(|port| exposed_port(plan, port))
                    .collect::<Result<Vec<_>, _>>()?,
            })
        })
        .collect::<Result<Vec<_>, CopyModelError>>()
}
fn exposed_port(plan: &CopyContext, source: &ExposedPort) -> Result<ExposedPort, CopyModelError> {
    let ExposedPort { label, node, port } = source;
    Ok(ExposedPort {
        label: label.clone(),
        node: owned(plan, *node)?,
        port: port.clone(),
    })
}

/// Explicit disposition of project-level focus and row-grid intent during a merge.
/// Layout and note-lane fragments always follow their selected copied entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorProjectIntentCopy {
    KeepDestination,
    CopySource,
}

impl CopyContext {
    /// Prepare the single combined editor section. Do not append the individual
    /// model layout deltas as well; they describe the same newly mapped layouts.
    pub fn copy_editor(
        &self,
        bindings: &CopyModelBindings<'_>,
        project_intent: EditorProjectIntentCopy,
    ) -> Result<EditorMetadata, CopyModelError> {
        self.copy_editor_excluding(bindings, project_intent, &BTreeSet::new())
    }
    pub(super) fn copy_editor_excluding(
        &self,
        bindings: &CopyModelBindings<'_>,
        project_intent: EditorProjectIntentCopy,
        removed_layouts: &BTreeSet<crate::identity::EditorLayoutId>,
    ) -> Result<EditorMetadata, CopyModelError> {
        bindings.check_plan(self)?;
        let EditorMetadata {
            focused_instrument,
            layouts,
            row_grid,
            note_lanes,
        } = &self.source.project()?.data().editor;
        let EditorRowGrid {
            rows: _,
            ticks_per_row: _,
        } = row_grid;
        let mut generated = Vec::new();
        for layout in layouts {
            let graphs = layout
                .scope
                .graphs(&self.source.project()?.data().instruments)
                .map_err(|error| CopyModelError::SourceDocument(Box::new(error)))?;
            let selected = self.closure.contains(layout.id)
                || self
                    .closure
                    .entities()
                    .any(|identity| identity == layout.scope.root())
                || graphs.iter().any(|graph| self.closure.contains(*graph));
            if !selected {
                continue;
            }
            if !self.closure.contains(layout.id) {
                return Err(CopyModelError::LayoutNotSelected(layout.id));
            }
            match layout.scope {
                EditorLayoutScope::Graph { graph } if !self.closure.contains(graph) => {
                    return Err(CopyModelError::EditorGraphNotSelected {
                        layout: layout.id,
                        graph,
                    });
                }
                EditorLayoutScope::Instrument { instrument }
                    if !self.closure.contains(instrument) =>
                {
                    return Err(CopyModelError::EditorInstrumentNotSelected {
                        layout: layout.id,
                        instrument,
                    });
                }
                _ => {}
            }
            generated.push(associated_layout(self, layout)?);
        }
        editor_coverage(self, layouts, &generated)?;
        let destination = &self.destination.document().data().editor;
        let (focused_instrument, row_grid) = match project_intent {
            EditorProjectIntentCopy::KeepDestination => {
                (destination.focused_instrument, destination.row_grid)
            }
            EditorProjectIntentCopy::CopySource => (
                focused_instrument
                    .map(|id| bindings.references().required(id))
                    .transpose()?,
                *row_grid,
            ),
        };
        let copied_lanes = note_lanes
            .iter()
            .filter(|intent| self.closure.contains(intent.note))
            .map(|intent| {
                let NoteLaneIntent { note, lane } = intent;
                Ok(NoteLaneIntent {
                    note: owned(self, *note)?,
                    lane: *lane,
                })
            })
            .collect::<Result<Vec<_>, CopyModelError>>()?;
        Ok(EditorMetadata {
            focused_instrument,
            row_grid,
            layouts: destination
                .layouts
                .iter()
                .filter(|layout| !removed_layouts.contains(&layout.id))
                .cloned()
                .chain(generated)
                .collect(),
            note_lanes: destination
                .note_lanes
                .iter()
                .copied()
                .chain(copied_lanes)
                .collect(),
        })
    }
}
fn editor_coverage(
    plan: &CopyContext,
    source: &[GraphLayout],
    generated: &[GraphLayout],
) -> Result<(), CopyModelError> {
    let ids = |layouts: &[GraphLayout]| {
        layouts
            .iter()
            .flat_map(|layout| {
                std::iter::once(EntityIdentity::of(layout.id))
                    .chain(layout.groups.iter().map(|g| EntityIdentity::of(g.id)))
            })
            .collect::<BTreeSet<_>>()
    };
    let source_ids = ids(source);
    let mut remaining: BTreeSet<_> = plan
        .mappings()
        .filter(|(s, _)| source_ids.contains(s))
        .map(|(_, d)| d)
        .collect();
    for layout in generated {
        for id in std::iter::once(EntityIdentity::of(layout.id))
            .chain(layout.groups.iter().map(|g| EntityIdentity::of(g.id)))
        {
            if !remaining.remove(&id) {
                return Err(CopyModelError::EditorCoverage(id));
            }
        }
    }
    if let Some(missing) = remaining.first() {
        return Err(CopyModelError::EditorCoverage(*missing));
    }
    Ok(())
}

impl super::CopyIdentityPlan {
    /// Prepare the single combined editor section. Do not append the individual
    /// model layout deltas as well; they describe the same newly mapped layouts.
    pub fn copy_editor(
        &self,
        bindings: &CopyModelBindings<'_>,
        project_intent: EditorProjectIntentCopy,
    ) -> Result<EditorMetadata, CopyModelError> {
        self.context.copy_editor(bindings, project_intent)
    }
}

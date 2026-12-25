//! Persisted presentation intent and typed references; no frontend widget state.

#[path = "snapshot_storage/editor.rs"]
mod snapshot_backing;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use crate::{
    document::{DocumentError, DocumentWalk, InstrumentInstance},
    identity::{EditorLayoutId, GraphId, GroupId, InstrumentId, NodeId},
    identity_table::EntityIdentity,
    schema::required_option,
    values::{CanvasCoordinate, PortKey, ProjectColor, ViewZoom},
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanvasPosition {
    pub x: CanvasCoordinate,
    pub y: CanvasCoordinate,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Viewport {
    pub origin: CanvasPosition,
    pub zoom: ViewZoom,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeLayout {
    pub node: NodeId,
    pub position: CanvasPosition,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExposedPort {
    pub label: String,
    pub node: NodeId,
    pub port: PortKey,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleGroup {
    pub id: GroupId,
    pub name: String,
    #[serde(deserialize_with = "required_option")]
    pub color: Option<ProjectColor>,
    pub position: CanvasPosition,
    pub collapsed: bool,
    pub members: Vec<NodeId>,
    pub inputs: Vec<ExposedPort>,
    pub outputs: Vec<ExposedPort>,
}
/// Checked component format. Unversioned single-graph layouts are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
#[must_use]
pub struct EditorLayoutVersion;
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("unsupported editor layout version; expected 2")]
pub struct EditorLayoutVersionError;
impl TryFrom<u32> for EditorLayoutVersion {
    type Error = EditorLayoutVersionError;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if value == 2 {
            Ok(Self)
        } else {
            Err(EditorLayoutVersionError)
        }
    }
}
impl From<EditorLayoutVersion> for u32 {
    fn from(_: EditorLayoutVersion) -> Self {
        2
    }
}

/// An instrument surface spans precisely its owned patch and channel insert graphs.
/// Graph scope also supports Note Grids and bus graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[must_use]
pub enum EditorLayoutScope {
    Graph { graph: GraphId },
    Instrument { instrument: InstrumentId },
}
impl EditorLayoutScope {
    pub const fn graph(self) -> Option<GraphId> {
        match self {
            Self::Graph { graph } => Some(graph),
            Self::Instrument { .. } => None,
        }
    }
    pub(crate) fn root(self) -> EntityIdentity {
        match self {
            Self::Graph { graph } => EntityIdentity::of(graph),
            Self::Instrument { instrument } => EntityIdentity::of(instrument),
        }
    }
    pub(crate) fn graphs(
        self,
        instruments: &[InstrumentInstance],
    ) -> Result<Vec<GraphId>, DocumentError> {
        match self {
            Self::Graph { graph } => Ok(vec![graph]),
            Self::Instrument { instrument } => instruments
                .iter()
                .find(|instance| instance.id == instrument)
                .map(|instance| vec![instance.patch.graph.id, instance.channel.inserts.id])
                .ok_or(DocumentError::EditorInstrumentMissing(instrument)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphLayout {
    pub version: EditorLayoutVersion,
    pub id: EditorLayoutId,
    pub scope: EditorLayoutScope,
    pub nodes: Vec<NodeLayout>,
    pub groups: Vec<ModuleGroup>,
    #[serde(deserialize_with = "required_option")]
    pub viewport: Option<Viewport>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorMetadata {
    #[serde(deserialize_with = "required_option")]
    pub focused_instrument: Option<InstrumentId>,
    pub layouts: Vec<GraphLayout>,
    pub row_grid: EditorRowGrid,
    /// Absence of an entry means unassigned editor lane, never lane zero.
    pub note_lanes: Vec<NoteLaneIntent>,
}

impl EditorMetadata {
    pub(crate) fn canonicalize(&mut self) {
        self.note_lanes.sort_by_key(|entry| entry.note);
        for layout in &mut self.layouts {
            layout.nodes.sort_by_key(|node| node.node);
        }
    }
    pub(crate) fn walk(
        &self,
        walk: &mut DocumentWalk,
        instruments: &[InstrumentInstance],
    ) -> Result<(), DocumentError> {
        for entry in &self.note_lanes {
            walk.reference(entry.note, "editor.note_lane");
        }
        if let Some(id) = self.focused_instrument {
            walk.reference(id, "editor.focused_instrument");
        }
        walk_graph_layouts(&self.layouts, walk, instruments)
    }
    pub(crate) fn validate_structure(
        &self,
        instruments: &[InstrumentInstance],
    ) -> Result<(), DocumentError> {
        if u64::from(self.row_grid.rows.as_u32())
            .checked_mul(self.row_grid.ticks_per_row.as_u64())
            .is_none()
        {
            return Err(DocumentError::EditorGridOverflow);
        }
        let lanes: BTreeSet<_> = self.note_lanes.iter().map(|entry| entry.note).collect();
        if lanes.len() != self.note_lanes.len() {
            return Err(DocumentError::DuplicateNoteLane);
        }
        validate_graph_layouts(&self.layouts, instruments)
    }
}

/// Shared layout census without project-only focus or sequencer lane state.
/// Graph scopes may still name project-owned graphs; enclosing admission must
/// resolve and authorize those references.
pub(crate) fn walk_graph_layouts(
    layouts: &[GraphLayout],
    walk: &mut DocumentWalk,
    instruments: &[InstrumentInstance],
) -> Result<(), DocumentError> {
    for layout in layouts {
        walk.root(layout.id);
        let graphs = match layout.scope {
            EditorLayoutScope::Graph { graph } => {
                walk.reference(graph, "layout.scope.graph");
                vec![graph]
            }
            EditorLayoutScope::Instrument { instrument } => {
                walk.reference(instrument, "layout.scope.instrument");
                layout.scope.graphs(instruments)?
            }
        };
        for node in &layout.nodes {
            walk.editor_node_reference(node.node, graphs.clone(), "layout.node");
        }
        for group in &layout.groups {
            walk.owned(group.id, layout.id);
            for id in &group.members {
                walk.editor_node_reference(*id, graphs.clone(), "group.member");
            }
            for port in group.inputs.iter().chain(&group.outputs) {
                walk.editor_node_reference(port.node, graphs.clone(), "group.exposed_port");
            }
        }
    }
    Ok(())
}

/// Shared layout/group structure checks, including conflicts across layouts.
pub(crate) fn validate_graph_layouts(
    layouts: &[GraphLayout],
    instruments: &[InstrumentInstance],
) -> Result<(), DocumentError> {
    let mut graphs = BTreeSet::new();
    for layout in layouts {
        for graph in layout.scope.graphs(instruments)? {
            if !graphs.insert(graph) {
                return Err(DocumentError::DuplicateGraphLayout(graph));
            }
        }
        let mut grouped_nodes = BTreeSet::new();
        for group in &layout.groups {
            let members: BTreeSet<_> = group.members.iter().copied().collect();
            let inputs: BTreeSet<_> = group
                .inputs
                .iter()
                .map(|port| (port.node, &port.port))
                .collect();
            let outputs: BTreeSet<_> = group
                .outputs
                .iter()
                .map(|port| (port.node, &port.port))
                .collect();
            if members.len() != group.members.len()
                || inputs.len() != group.inputs.len()
                || outputs.len() != group.outputs.len()
            {
                return Err(DocumentError::DuplicateGroupReference);
            }
            for node in &group.members {
                if !grouped_nodes.insert(*node) {
                    return Err(DocumentError::GroupMembershipConflict(*node));
                }
            }
            for port in group.inputs.iter().chain(&group.outputs) {
                if !members.contains(&port.node) {
                    return Err(DocumentError::ExposedPortNotMember {
                        group: group.id,
                        node: port.node,
                    });
                }
            }
        }
        let unique: BTreeSet<_> = layout.nodes.iter().map(|node| node.node).collect();
        if unique.len() != layout.nodes.len() {
            return Err(DocumentError::DuplicateNodeLayout);
        }
    }
    Ok(())
}

/// Presentation grid dimensions are separate from musical clip duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct EditorRowCount(std::num::NonZeroU32);
impl EditorRowCount {
    pub const fn as_u32(self) -> u32 {
        self.0.get()
    }
}
impl TryFrom<u32> for EditorRowCount {
    type Error = crate::values::ValueError;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        std::num::NonZeroU32::new(value)
            .map(Self)
            .ok_or(crate::values::ValueError::Range)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct EditorTicksPerRow(std::num::NonZeroU64);
impl EditorTicksPerRow {
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
impl TryFrom<u64> for EditorTicksPerRow {
    type Error = crate::values::ValueError;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(crate::values::ValueError::Range)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorRowGrid {
    pub rows: EditorRowCount,
    pub ticks_per_row: EditorTicksPerRow,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct VoiceLaneIndex(u8);
impl VoiceLaneIndex {
    pub const fn new(value: u8) -> Self {
        Self(value)
    }
    pub const fn as_u8(self) -> u8 {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteLaneIntent {
    pub note: crate::identity::NoteId,
    pub lane: VoiceLaneIndex,
}

impl GraphLayout {
    /// An import fills exactly this graph surface, including when it has no nodes.
    pub fn targets_graph(&self, graph: GraphId) -> bool {
        self.scope.graph() == Some(graph)
    }
}

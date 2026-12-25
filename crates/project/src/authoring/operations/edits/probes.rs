//! Direct record comparisons exclude the contents of separately owned records.
//! A no-op parent edit alongside a real child edit cannot invent parent effects.
//! Captured effect order belongs to the graph view, even where its serialized
//! array is stored on the containing channel or bus.
use super::*;
use crate::authoring::parameter_fields::grid::GridSource;
use crate::document::{ChannelStrip, InstrumentInstance, PatchDefinition};

fn node(data: &ProjectCandidate, id: NodeId) -> Option<&crate::graph::GraphNode> {
    data.dsp_nodes().find(|n| n.id == id)
}
fn edge(data: &ProjectCandidate, id: EdgeId) -> Option<&crate::graph::GraphEdge> {
    data.dsp_graph_captures()
        .flat_map(|g| &g.graph().edges)
        .find(|e| e.id == id)
}
fn instrument(data: &ProjectCandidate, id: InstrumentId) -> Option<&InstrumentInstance> {
    data.instruments.iter().find(|i| i.id == id)
}
fn patch(data: &ProjectCandidate, id: PatchId) -> Option<&PatchDefinition> {
    data.instruments
        .iter()
        .map(|i| &i.patch)
        .find(|p| p.id == id)
}
fn channel(data: &ProjectCandidate, id: ChannelId) -> Option<&ChannelStrip> {
    data.instruments
        .iter()
        .map(|i| &i.channel)
        .find(|c| c.id == id)
}
fn grid_edge(
    data: &ProjectCandidate,
    id: EdgeId,
) -> (
    Option<&crate::note_grid::NoteGridEdge>,
    Option<&crate::mod_grid::ModGridEdge>,
) {
    (
        data.note_graphs
            .iter()
            .flat_map(|g| &g.edges)
            .find(|e| e.id == id),
        data.mod_grids
            .iter()
            .flat_map(|g| &g.data().edges)
            .find(|e| e.id == id),
    )
}

// Strip independently compared configurations and edge contents. Keep membership,
// order and descriptions in the graph record.
fn note_grid(data: &ProjectCandidate, id: GraphId) -> Option<&crate::note_grid::NoteGrid> {
    data.note_graphs.iter().find(|g| g.id == id)
}
fn mod_grid(data: &ProjectCandidate, id: GraphId) -> Option<&crate::mod_grid::ModGridCandidate> {
    data.mod_grids.iter().map(|g| g.data()).find(|g| g.id == id)
}
fn grid_changed(old: &ProjectCandidate, new: &ProjectCandidate, id: GraphId) -> bool {
    match (note_grid(old, id), note_grid(new, id)) {
        (Some(a), Some(b)) => {
            return a.name != b.name
                || a.description != b.description
                || a.color != b.color
                || a.output != b.output
                || !a
                    .nodes
                    .iter()
                    .map(|n| (n.id, &n.description))
                    .eq(b.nodes.iter().map(|n| (n.id, &n.description)))
                || !a
                    .edges
                    .iter()
                    .map(|e| e.id)
                    .eq(b.edges.iter().map(|e| e.id));
        }
        (None, None) => {}
        _ => return true,
    }
    match (mod_grid(old, id), mod_grid(new, id)) {
        (Some(a), Some(b)) => {
            a.name != b.name
                || a.description != b.description
                || a.color != b.color
                || a.scope != b.scope
                || a.version != b.version
                || a.assigned_tracks != b.assigned_tracks
                || !a
                    .nodes
                    .iter()
                    .map(|n| (n.id, &n.description))
                    .eq(b.nodes.iter().map(|n| (n.id, &n.description)))
                || !a
                    .edges
                    .iter()
                    .map(|e| e.id)
                    .eq(b.edges.iter().map(|e| e.id))
        }
        (None, None) => false,
        _ => true,
    }
}
fn graph_changed(old: &ProjectCandidate, new: &ProjectCandidate, id: GraphId) -> bool {
    let a = old.dsp_graph_captures().find(|g| g.graph().id == id);
    let b = new.dsp_graph_captures().find(|g| g.graph().id == id);
    match (a, b) {
        (Some(a), Some(b)) => {
            a.role() != b.role()
                || a.processing_order() != b.processing_order()
                || a.graph().output != b.graph().output
                || !a
                    .graph()
                    .nodes
                    .iter()
                    .map(|n| n.id)
                    .eq(b.graph().nodes.iter().map(|n| n.id))
                || !a
                    .graph()
                    .edges
                    .iter()
                    .map(|e| e.id)
                    .eq(b.graph().edges.iter().map(|e| e.id))
        }
        (None, None) => grid_changed(old, new, id),
        _ => true,
    }
}
fn track_changed(a: &Track, b: &Track) -> bool {
    match (a, b) {
        (Track::Instrument(a), Track::Instrument(b)) => {
            a.metadata != b.metadata
                || a.instrument != b.instrument
                || a.mix != b.mix
                || a.sends != b.sends
                || !a
                    .automation
                    .iter()
                    .map(|l| l.id)
                    .eq(b.automation.iter().map(|l| l.id))
        }
        (Track::Automation(a), Track::Automation(b)) => {
            a.metadata != b.metadata
                || a.enabled != b.enabled
                || a.target != b.target
                || !a
                    .automation
                    .iter()
                    .map(|l| l.id)
                    .eq(b.automation.iter().map(|l| l.id))
        }
        _ => true,
    }
}
fn optional_changed<T>(a: Option<&T>, b: Option<&T>, changed: impl FnOnce(&T, &T) -> bool) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => changed(a, b),
        (None, None) => false,
        _ => true,
    }
}
pub(in crate::authoring::operations) fn changed(
    entity: EditedEntity,
    old: &ProjectCandidate,
    new: &ProjectCandidate,
) -> bool {
    match entity {
        EditedEntity::Song => {
            old.metadata.name != new.metadata.name || old.transport != new.transport
        }
        EditedEntity::ProjectEditor => {
            old.editor.focused_instrument != new.editor.focused_instrument
                || old.editor.row_grid != new.editor.row_grid
                || old.editor.note_lanes != new.editor.note_lanes
        }
        EditedEntity::Group(id) => group(old, id) != group(new, id),
        EditedEntity::Layout(id) => optional_changed(
            old.editor.layouts.iter().find(|l| l.id == id),
            new.editor.layouts.iter().find(|l| l.id == id),
            |a, b| {
                a.version != b.version
                    || a.scope != b.scope
                    || a.nodes != b.nodes
                    || a.viewport != b.viewport
                    || !a
                        .groups
                        .iter()
                        .map(|g| g.id)
                        .eq(b.groups.iter().map(|g| g.id))
            },
        ),
        EditedEntity::Sample(id) => {
            old.sampling.samples().iter().find(|s| s.id() == id)
                != new.sampling.samples().iter().find(|s| s.id() == id)
        }
        EditedEntity::SampleMap(id) => {
            let a = old.sampling.maps().iter().find(|m| m.id() == id);
            let b = new.sampling.maps().iter().find(|m| m.id() == id);
            optional_changed(a, b, |a, b| {
                a.name() != b.name()
                    || a.selection() != b.selection()
                    || !a
                        .zones()
                        .iter()
                        .map(|z| z.id())
                        .eq(b.zones().iter().map(|z| z.id()))
            })
        }
        EditedEntity::SampleZone(id) => {
            old.sampling
                .maps()
                .iter()
                .flat_map(|m| m.zones())
                .find(|z| z.id() == id)
                != new
                    .sampling
                    .maps()
                    .iter()
                    .flat_map(|m| m.zones())
                    .find(|z| z.id() == id)
        }
        EditedEntity::Track(id) => optional_changed(
            old.tracks.iter().find(|t| t.id() == id),
            new.tracks.iter().find(|t| t.id() == id),
            track_changed,
        ),
        EditedEntity::Placement(id) => {
            old.placements.iter().find(|p| p.id() == id)
                != new.placements.iter().find(|p| p.id() == id)
        }
        EditedEntity::Node(id) => {
            node(old, id) != node(new, id) || GridSource::find(old, id) != GridSource::find(new, id)
        }
        EditedEntity::Graph(id) => graph_changed(old, new, id),
        EditedEntity::Edge(id) => {
            edge(old, id) != edge(new, id) || grid_edge(old, id) != grid_edge(new, id)
        }
        EditedEntity::Lane(id) => automation::find_lane(old, id) != automation::find_lane(new, id),
        EditedEntity::Note(id) => note(old, id) != note(new, id),
        EditedEntity::Pattern(id) => optional_changed(
            old.patterns.iter().find(|p| p.id == id),
            new.patterns.iter().find(|p| p.id == id),
            |a, b| {
                a.name != b.name
                    || a.description != b.description
                    || a.length != b.length
                    || a.note_graph != b.note_graph
                    || a.note_order != b.note_order
                    || !a
                        .notes
                        .iter()
                        .map(|n| n.id)
                        .eq(b.notes.iter().map(|n| n.id))
                    || !a
                        .node_slots
                        .iter()
                        .map(|s| s.id)
                        .eq(b.node_slots.iter().map(|s| s.id))
                    || !a
                        .automation
                        .iter()
                        .map(|l| l.id)
                        .eq(b.automation.iter().map(|l| l.id))
            },
        ),
        EditedEntity::Clip(id) => optional_changed(
            old.automation_clips.iter().find(|c| c.id == id),
            new.automation_clips.iter().find(|c| c.id == id),
            |a, b| {
                a.name != b.name
                    || a.description != b.description
                    || a.length != b.length
                    || !a
                        .node_slots
                        .iter()
                        .map(|s| s.id)
                        .eq(b.node_slots.iter().map(|s| s.id))
                    || !a
                        .lanes
                        .iter()
                        .map(|l| l.id)
                        .eq(b.lanes.iter().map(|l| l.id))
            },
        ),
        EditedEntity::Instrument(id) => {
            optional_changed(instrument(old, id), instrument(new, id), |a, b| {
                a.name != b.name
                    || a.description != b.description
                    || a.category != b.category
                    || a.color != b.color
                    || a.performance != b.performance
                    || a.trim != b.trim
                    || a.patch.id != b.patch.id
                    || a.channel.id != b.channel.id
            })
        }
        EditedEntity::Patch(id) => optional_changed(patch(old, id), patch(new, id), |a, b| {
            a.metadata != b.metadata || a.output_trim != b.output_trim || a.graph.id != b.graph.id
        }),
        EditedEntity::Channel(id) => {
            optional_changed(channel(old, id), channel(new, id), |a, b| {
                a.mix != b.mix || a.inserts.id != b.inserts.id
            })
        }
        EditedEntity::Bus(id) => {
            if old.master.id == id || new.master.id == id {
                old.master.id != new.master.id
                    || old.master.volume != new.master.volume
                    || old.master.effects.id != new.master.effects.id
            } else {
                optional_changed(
                    old.returns.iter().find(|b| b.id == id),
                    new.returns.iter().find(|b| b.id == id),
                    |a, b| {
                        a.metadata != b.metadata
                            || a.mix != b.mix
                            || a.effects.id != b.effects.id
                            || a.sends != b.sends
                    },
                )
            }
        }
    }
}
pub(in crate::authoring::operations) fn present(
    entity: EditedEntity,
    data: &ProjectCandidate,
) -> bool {
    match entity {
        EditedEntity::ProjectEditor | EditedEntity::Song => true,
        EditedEntity::Group(id) => group(data, id).is_some(),
        EditedEntity::Layout(id) => data.editor.layouts.iter().any(|l| l.id == id),
        EditedEntity::Sample(id) => data.sampling.samples().iter().any(|s| s.id() == id),
        EditedEntity::SampleMap(id) => data.sampling.maps().iter().any(|m| m.id() == id),
        EditedEntity::SampleZone(id) => data
            .sampling
            .maps()
            .iter()
            .flat_map(|m| m.zones())
            .any(|z| z.id() == id),
        EditedEntity::Track(id) => data.tracks.iter().any(|t| t.id() == id),
        EditedEntity::Placement(id) => data.placements.iter().any(|p| p.id() == id),
        EditedEntity::Node(id) => node(data, id).is_some() || GridSource::find(data, id).is_some(),
        EditedEntity::Graph(id) => {
            graph_ref(data, id).is_some()
                || note_grid(data, id).is_some()
                || mod_grid(data, id).is_some()
        }
        EditedEntity::Edge(id) => edge(data, id).is_some() || grid_edge(data, id) != (None, None),
        EditedEntity::Lane(id) => automation::find_lane(data, id).is_some(),
        EditedEntity::Note(id) => note(data, id).is_some(),
        EditedEntity::Pattern(id) => data.patterns.iter().any(|p| p.id == id),
        EditedEntity::Clip(id) => data.automation_clips.iter().any(|c| c.id == id),
        EditedEntity::Instrument(id) => instrument(data, id).is_some(),
        EditedEntity::Patch(id) => patch(data, id).is_some(),
        EditedEntity::Channel(id) => channel(data, id).is_some(),
        EditedEntity::Bus(id) => data.master.id == id || data.returns.iter().any(|b| b.id == id),
    }
}
pub(in crate::authoring::operations) fn compile_impact(
    entity: EditedEntity,
    old: &ProjectCandidate,
    new: &ProjectCandidate,
) -> CompileImpact {
    match entity {
        EditedEntity::ProjectEditor | EditedEntity::Group(_) => CompileImpact::None,
        EditedEntity::Layout(_) => CompileImpact::None,
        EditedEntity::Sample(_) | EditedEntity::SampleMap(_) | EditedEntity::SampleZone(_) => {
            CompileImpact::Plan
        }
        EditedEntity::Track(id) => match (
            old.tracks.iter().find(|t| t.id() == id),
            new.tracks.iter().find(|t| t.id() == id),
        ) {
            (Some(Track::Instrument(a)), Some(Track::Instrument(b))) => {
                if a.instrument != b.instrument
                    || a.sends != b.sends
                    || !a
                        .automation
                        .iter()
                        .map(|l| l.id)
                        .eq(b.automation.iter().map(|l| l.id))
                {
                    CompileImpact::Plan
                } else if a.mix != b.mix {
                    CompileImpact::Controls
                } else {
                    CompileImpact::None
                }
            }
            (Some(Track::Automation(a)), Some(Track::Automation(b))) => {
                if a.enabled != b.enabled
                    || a.target != b.target
                    || !a
                        .automation
                        .iter()
                        .map(|l| l.id)
                        .eq(b.automation.iter().map(|l| l.id))
                {
                    CompileImpact::Plan
                } else {
                    CompileImpact::None
                }
            }
            _ => CompileImpact::Plan,
        },
        EditedEntity::Node(id) => match (node(old, id), node(new, id)) {
            (Some(a), Some(b)) if a.definition == b.definition => CompileImpact::None,
            (Some(a), Some(b)) => match (&a.definition, &b.definition) {
                (NodeDefinition::Amplifier(a), NodeDefinition::Amplifier(b))
                    if a.cv_bipolar == b.cv_bipolar =>
                {
                    CompileImpact::Controls
                }
                (NodeDefinition::Oscillator(a), NodeDefinition::Oscillator(b)) => {
                    let mut controls = a.clone();
                    controls.frequency = b.frequency;
                    if controls == *b {
                        CompileImpact::Controls
                    } else {
                        CompileImpact::Plan
                    }
                }
                _ => CompileImpact::Plan,
            },
            _ => CompileImpact::Plan,
        },
        EditedEntity::Instrument(id) => match (instrument(old, id), instrument(new, id)) {
            (Some(a), Some(b))
                if a.performance == b.performance
                    && a.patch.id == b.patch.id
                    && a.channel.id == b.channel.id =>
            {
                if a.trim != b.trim {
                    CompileImpact::Controls
                } else {
                    CompileImpact::None
                }
            }
            _ => CompileImpact::Plan,
        },
        EditedEntity::Patch(id) => match (patch(old, id), patch(new, id)) {
            (Some(a), Some(b)) if a.graph.id == b.graph.id => {
                if a.output_trim != b.output_trim {
                    CompileImpact::Controls
                } else {
                    CompileImpact::None
                }
            }
            _ => CompileImpact::Plan,
        },
        EditedEntity::Channel(id) => match (channel(old, id), channel(new, id)) {
            (Some(a), Some(b)) if a.inserts.id == b.inserts.id => CompileImpact::Controls,
            _ => CompileImpact::Plan,
        },
        EditedEntity::Bus(id) => {
            if old.master.id == id && new.master.id == id {
                if old.master.effects.id == new.master.effects.id {
                    CompileImpact::Controls
                } else {
                    CompileImpact::Plan
                }
            } else {
                match (
                    old.returns.iter().find(|b| b.id == id),
                    new.returns.iter().find(|b| b.id == id),
                ) {
                    (Some(a), Some(b)) if a.sends == b.sends && a.effects.id == b.effects.id => {
                        if a.mix != b.mix {
                            CompileImpact::Controls
                        } else {
                            CompileImpact::None
                        }
                    }
                    _ => CompileImpact::Plan,
                }
            }
        }
        EditedEntity::Song
        | EditedEntity::Placement(_)
        | EditedEntity::Graph(_)
        | EditedEntity::Edge(_)
        | EditedEntity::Note(_)
        | EditedEntity::Lane(_)
        | EditedEntity::Pattern(_)
        | EditedEntity::Clip(_) => CompileImpact::Plan,
    }
}

fn note(data: &ProjectCandidate, id: NoteId) -> Option<(PatternId, &crate::notes::Note)> {
    data.patterns
        .iter()
        .find_map(|p| p.notes.iter().find(|n| n.id == id).map(|n| (p.id, n)))
}

fn group(
    data: &ProjectCandidate,
    id: crate::identity::GroupId,
) -> Option<(crate::identity::EditorLayoutId, &crate::editor::ModuleGroup)> {
    data.editor
        .layouts
        .iter()
        .find_map(|l| l.groups.iter().find(|g| g.id == id).map(|g| (l.id, g)))
}

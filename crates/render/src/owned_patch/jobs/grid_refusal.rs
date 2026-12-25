//! Names the grid module that a preparation failure belongs to.
//! Failures without a module keep the technical description of their cause.
use super::*;
use perty_project::{
    authoring::{
        parameter_fields::grid::GridSource,
        presentation::{node_title, note_grid},
    },
    identity::{GraphId, NodeId, PatternId},
    note_arpeggiator::ArpeggiatorError,
    note_controls::NoteControlError,
    note_grid::{EnvelopeTrigger, NoteGrid, NoteGridAnalysisError, NoteGridConfig, NoteGridNode},
    note_intervals::NoteIntervalError,
    note_script::NoteScriptError,
    note_shaping::NoteShapeError,
    note_transforms::{NoteTransformError, ScriptedNoteTransformError},
    pattern_source::PatternSourceError,
    placement_source::PlacementSourceError,
};
use perty_script::span::LineCol;

/// Explains why notes or modulation in `snapshot` could not be compiled.
pub(super) fn compilation(snapshot: &ProjectSnapshot, fault: &Fault) -> JobError {
    if let Fault::ModGrid {
        graph,
        node,
        refusal,
    } = fault
    {
        return modulation(snapshot, *graph, *node, refusal).unwrap_or_else(|| preparation(fault));
    }
    let Fault::Source {
        placement,
        source: PlacementSourceError::Intervals(error),
    } = fault
    else {
        return preparation(fault);
    };
    let pattern = snapshot
        .document()
        .data()
        .placements
        .iter()
        .find_map(|placed| match placed {
            Placement::Pattern(placed) if placed.id == *placement => Some(placed.pattern),
            _ => None,
        });
    named(snapshot, pattern, error).unwrap_or_else(|| preparation(fault))
}

fn modulation(
    snapshot: &ProjectSnapshot,
    graph: GraphId,
    node: Option<NodeId>,
    refusal: &ModGridRefusal,
) -> Option<JobError> {
    let data = snapshot.document().data();
    let grid = data
        .mod_grids
        .iter()
        .map(|grid| grid.data())
        .find(|grid| grid.id == graph)?;
    let module = match node {
        Some(id) => {
            let node = grid.nodes.iter().find(|node| node.id == id)?;
            let name = GridSource::Mod(&node.config).short_name().ok()?;
            format!("{} in {}", node_title(name, id), grid.name)
        }
        None => grid.name.clone(),
    };
    let reason = match refusal {
        ModGridRefusal::SharedInstrument { track } => {
            let name = data.tracks.iter().find_map(|entry| match entry {
                Track::Instrument(entry) if entry.id == *track => Some(&entry.metadata.name),
                _ => None,
            })?;
            format!("cannot change {name} alone, because other tracks play the same instrument")
        }
        _ => refusal.to_string(),
    };
    Some(JobError::GridModule { module, reason })
}

/// Explains why one pattern could not be prepared for its loop.
pub(super) fn pattern(
    snapshot: &ProjectSnapshot,
    pattern: PatternId,
    error: &PatternSourceError,
) -> JobError {
    let named = match error {
        PatternSourceError::Intervals(error) => named(snapshot, Some(pattern), error),
        _ => None,
    };
    named.unwrap_or_else(|| preparation(error))
}

fn named(
    snapshot: &ProjectSnapshot,
    pattern: Option<PatternId>,
    error: &NoteIntervalError,
) -> Option<JobError> {
    const WORK: &str = "needs too much processing to play";
    let refuse = |id, reason: &dyn Fn(&NoteGridNode) -> String| {
        let (graph, node) = find(snapshot, id)?;
        refusal(graph, node, reason(node))
    };
    let error = match error {
        NoteIntervalError::Work { node, .. }
        | NoteIntervalError::Shape(NoteShapeError::Work { node, .. }) => {
            return refuse((*node)?, &|_| WORK.into());
        }
        NoteIntervalError::Shape(NoteShapeError::Transform(error)) => error,
        _ => return None,
    };
    match error {
        ScriptedNoteTransformError::Control(error) => control(error, &refuse),
        ScriptedNoteTransformError::Script { node, cause, .. } => match cause {
            NoteScriptError::Control(error) => control(error, &refuse),
            _ => refuse(*node, &|node| script(node, cause)),
        },
        ScriptedNoteTransformError::Arpeggiator { node, cause } => {
            refuse(*node, &|_| match cause {
                ArpeggiatorError::Collision { .. } => "places two steps on the same tick".into(),
                _ => cause.to_string(),
            })
        }
        ScriptedNoteTransformError::Transform(error) => match error {
            NoteTransformError::Analysis(NoteGridAnalysisError::Cycle) => {
                let (graph, node) = feedback(snapshot, pattern?)?;
                refusal(
                    graph,
                    node,
                    "a stream onset trigger here listens to its own result. Use source onset"
                        .into(),
                )
            }
            NoteTransformError::FanOut {
                node,
                required,
                capacity,
            } => refuse(*node, &|node| {
                let (required, capacity) = (required.get(), capacity.get());
                match node.config {
                    NoteGridConfig::Arpeggiator(_) => {
                        format!("has {required} custom offsets. The limit is {capacity}")
                    }
                    _ => {
                        format!("makes {required} notes from each note. The limit is {capacity}")
                    }
                }
            }),
            NoteTransformError::Material {
                node,
                required,
                capacity,
            } => refuse((*node)?, &|_| {
                format!(
                    "makes too many notes, {}. The limit is {}",
                    required.get(),
                    capacity.get()
                )
            }),
            NoteTransformError::Work { node, .. } => refuse((*node)?, &|_| WORK.into()),
            NoteTransformError::Pitch { node, .. } => refuse(*node, &|_| {
                "makes a note outside the MIDI range, 0 to 127".into()
            }),
            NoteTransformError::Arithmetic { node } => refuse(*node, &|_| {
                "makes a note time or velocity that is out of range".into()
            }),
            NoteTransformError::Unsupported { node, .. } => {
                refuse(*node, &|_| "cannot be played yet".into())
            }
            NoteTransformError::Occurrence { node, cause } => refuse(*node, &|_| cause.to_string()),
            _ => None,
        },
        ScriptedNoteTransformError::MissingProjectSeed | ScriptedNoteTransformError::Clock(_) => {
            None
        }
    }
}

type Refuse<'a> = dyn Fn(NodeId, &dyn Fn(&NoteGridNode) -> String) -> Option<JobError> + 'a;

fn control(error: &NoteControlError, refuse: &Refuse<'_>) -> Option<JobError> {
    match error {
        NoteControlError::StepCapacity {
            node,
            required,
            capacity,
            ..
        } => refuse(*node, &|_| {
            format!(
                "has {} steps. The limit is {}",
                required.get(),
                capacity.get()
            )
        }),
        NoteControlError::Unsupported { node, .. } => {
            refuse(*node, &|_| "cannot be played yet".into())
        }
        NoteControlError::Arithmetic { node, .. } => {
            refuse(*node, &|_| "produces a value that is out of range".into())
        }
    }
}

/// The compiler's first error with its place in the saved source.
fn script(node: &NoteGridNode, cause: &NoteScriptError) -> String {
    if let NoteScriptError::Compilation { diagnostics } = cause
        && let NoteGridConfig::Script { source } = &node.config
        && let Some(first) = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.is_error())
            .or_else(|| diagnostics.first())
    {
        let at = LineCol::resolve(source, first.span.start);
        return format!("line {}, column {}: {}", at.line, at.col, first.message);
    }
    cause.to_string()
}

fn refusal(graph: &NoteGrid, node: &NoteGridNode, reason: String) -> Option<JobError> {
    let title = node_title(note_grid::module(&node.config)?.short_name, node.id);
    Some(JobError::GridModule {
        module: format!("{title} in {}", graph.name),
        reason,
    })
}

fn find(snapshot: &ProjectSnapshot, id: NodeId) -> Option<(&NoteGrid, &NoteGridNode)> {
    let mut graphs = snapshot.document().data().note_graphs.iter();
    graphs.find_map(|graph| Some((graph, graph.nodes.iter().find(|node| node.id == id)?)))
}

/// Cables cannot form a loop, so the module that closes one is an envelope that
/// follows the final stream and steers part of it. Names it if it is the only one.
fn feedback(snapshot: &ProjectSnapshot, pattern: PatternId) -> Option<(&NoteGrid, &NoteGridNode)> {
    let data = snapshot.document().data();
    let pattern = data.patterns.iter().find(|entry| entry.id == pattern)?;
    let used = |graph: &&NoteGrid| {
        pattern.note_graph == Some(graph.id)
            || pattern
                .notes
                .iter()
                .any(|note| note.note_graph == Some(graph.id))
    };
    let mut found = data.note_graphs.iter().filter(used).flat_map(|graph| {
        graph
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.config,
                    NoteGridConfig::Envelope {
                        trigger: EnvelopeTrigger::StreamOnset,
                        ..
                    }
                ) && graph.edges.iter().any(|edge| edge.from == node.id)
            })
            .map(move |node| (graph, node))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

//! Frozen cache construction from 3cc00592; receiver/type/visibility adapters only.
use super::*;
use std::collections::BTreeMap;
pub(super) struct OriginalCache<'a> {
    pub(super) programs: BTreeMap<NodeId, PreparedScript<'a>>,
    pub(super) work: NoteTransformWork,
}
pub(super) fn prepare(
    document: &ProjectDocument,
    graphs: impl Iterator<Item = GraphId>,
    graph_limits: NoteGridAnalysisLimits,
    source_work: NoteTransformWork,
) -> Result<OriginalCache<'_>, ScriptedNoteTransformError> {
    let mut cache = OriginalCache {
        programs: BTreeMap::new(),
        work: NoteTransformWork::new(0),
    };
    for graph in graphs {
        let analysis = document
            .analyze_note_graph(graph, graph_limits)
            .map_err(NoteTransformError::from)?;
        let data = document
            .data()
            .note_graphs
            .iter()
            .find(|g| g.id == graph)
            .ok_or(NoteTransformError::Analysis(
                NoteGridAnalysisError::NotNoteGraph(graph),
            ))?;
        for node in analysis.stream_spine() {
            let Some(NoteGridConfig::Script { source }) =
                data.nodes.iter().find(|n| n.id == *node).map(|n| &n.config)
            else {
                continue;
            };
            let required = cache
                .work
                .get()
                .checked_add(source.len())
                .and_then(|n| n.checked_add(1))
                .filter(|n| *n <= source_work.get())
                .ok_or(NoteTransformError::Work {
                    node: Some(*node),
                    capacity: source_work,
                })?;
            cache.work = NoteTransformWork::new(required);
            let mut controls = [None; 4];
            for edge in data.edges.iter().filter(|e| e.to == *node) {
                let crate::note_grid::NoteInput::Control(port) = &edge.input else {
                    continue;
                };
                let index = match port.as_str() {
                    "in1" => 0,
                    "in2" => 1,
                    "in3" => 2,
                    "in4" => 3,
                    _ => {
                        return Err(ScriptedNoteTransformError::Script {
                            graph,
                            node: *node,
                            cause: NoteScriptError::Binding,
                        });
                    }
                };
                let config = data
                    .nodes
                    .iter()
                    .find(|n| n.id == edge.from)
                    .map(|n| &n.config)
                    .ok_or(NoteTransformError::Analysis(
                        NoteGridAnalysisError::MissingNode(edge.from),
                    ))?;
                let control =
                    ControlSource::prepare(graph, edge.from, config).map_err(|cause| {
                        ScriptedNoteTransformError::Script {
                            graph,
                            node: *node,
                            cause: NoteScriptError::Control(cause),
                        }
                    })?;
                let slot = controls
                    .get_mut(index)
                    .ok_or(ScriptedNoteTransformError::Script {
                        graph,
                        node: *node,
                        cause: NoteScriptError::Binding,
                    })?;
                if slot.replace(control).is_some() {
                    return Err(ScriptedNoteTransformError::Script {
                        graph,
                        node: *node,
                        cause: NoteScriptError::Binding,
                    });
                }
            }
            let script = PreparedScript::compile(graph, source, controls).map_err(|cause| {
                ScriptedNoteTransformError::Script {
                    graph,
                    node: *node,
                    cause,
                }
            })?;
            cache.programs.insert(*node, script);
        }
    }
    Ok(cache)
}

pub(super) fn diagnostics(cache: &OriginalCache<'_>) -> Vec<NoteScriptDiagnostic> {
    cache
        .programs
        .iter()
        .flat_map(|(node, script)| {
            script
                .diagnostics
                .iter()
                .cloned()
                .map(|diagnostic| NoteScriptDiagnostic {
                    graph: script.graph,
                    node: *node,
                    diagnostic,
                })
        })
        .collect()
}

pub(super) fn imported(
    document: &ProjectDocument,
    graphs: impl Iterator<Item = GraphId>,
    graph_limits: NoteGridAnalysisLimits,
    source_work: NoteTransformWork,
) -> Result<CheckedImportedNoteSources, ScriptedNoteTransformError> {
    let graphs: Vec<_> = graphs.collect();
    let mut inactive_scripts = Vec::new();
    for graph in &graphs {
        let analysis = document
            .analyze_note_graph(*graph, graph_limits)
            .map_err(NoteTransformError::from)?;
        let data = document
            .data()
            .note_graphs
            .iter()
            .find(|g| g.id == *graph)
            .ok_or(NoteTransformError::Analysis(
                NoteGridAnalysisError::NotNoteGraph(*graph),
            ))?;
        for node in &data.nodes {
            if analysis.active_nodes().contains(&node.id) && node.config.value_output() {
                let _checked = ControlSource::prepare(*graph, node.id, &node.config)?;
            }
            if matches!(node.config, NoteGridConfig::Script { .. })
                && !analysis.stream_spine().contains(&node.id)
            {
                inactive_scripts.push(crate::note_script::InactiveNoteScript {
                    graph: *graph,
                    node: node.id,
                });
            }
        }
    }
    let cache = prepare(document, graphs.into_iter(), graph_limits, source_work)?;
    let diagnostics = cache
        .programs
        .iter()
        .flat_map(|(node, script)| {
            script
                .diagnostics
                .iter()
                .cloned()
                .map(|diagnostic| NoteScriptDiagnostic {
                    graph: script.graph,
                    node: *node,
                    diagnostic,
                })
        })
        .collect();
    Ok(CheckedImportedNoteSources {
        diagnostics,
        inactive_scripts,
    })
}

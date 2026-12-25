//! Test-only original cache/control/program preparation from 9a9c87af.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
type ControlGraph<'a> = BTreeMap<NodeId, ControlSource<'a>>;
type ControlCache<'a> = BTreeMap<GraphId, ControlGraph<'a>>;
pub(super) struct Program<'a> {
    pub(super) stages: Vec<(NodeId, &'a NoteGridConfig)>,
    pub(super) controls: ControlGraph<'a>,
    pub(super) generator: Option<(NodeId, &'a NoteGridConfig)>,
    pub(super) requires_seeded: bool,
    pub(super) scripts: Option<&'a ScriptCache<'a>>,
}
fn prepare_sources(
    document: &ProjectDocument,
    placement: PlacementId,
    placement_pass: PlacementPass,
    transport_pass: TransportPass,
    capacity: NoteSourceCount,
    seeded: Option<&BTreeSet<NoteId>>,
) -> Result<PreparedNoteSources, NoteSourceError> {
    let selected = seeded
        .map(|ids| {
            let mut out =
                crate::note_sources::SelectedNoteIds::prepare(NoteSourceCount::new(ids.len()))?;
            for &id in ids {
                out.insert(id)?;
            }
            Ok::<_, NoteSourceError>(out)
        })
        .transpose()?;
    document.prepare_selected_sources(
        placement,
        placement_pass,
        transport_pass,
        capacity,
        selected.as_ref(),
    )
}
pub(super) fn generation(
    document: &ProjectDocument,
    placement: PlacementId,
    placement_pass: PlacementPass,
    transport_pass: TransportPass,
    limits: NoteTransformLimits,
) -> Result<(PreparedNoteSources, ControlCache<'_>, bool), ControlledNoteTransformError> {
    let Some(Placement::Pattern(placed)) = document
        .data()
        .placements
        .iter()
        .find(|p| p.id() == placement)
    else {
        return Err(NoteTransformError::Placement.into());
    };
    let pattern = document
        .data()
        .patterns
        .iter()
        .find(|p| p.id == placed.pattern)
        .ok_or(NoteTransformError::Placement)?;
    // Bound hosts before allocating graph-analysis/cache entries.
    if pattern.notes.len() > limits.sources.get() {
        return Err(NoteTransformError::Sources(NoteSourceError::Capacity {
            required: NoteSourceCount::new(pattern.notes.len()),
            capacity: limits.sources,
        })
        .into());
    }
    let pattern_requires = match pattern.note_graph {
        Some(graph) => {
            document
                .analyze_note_graph(graph, limits.graph)
                .map_err(NoteTransformError::from)?
                .seeded_input()
                == NoteGridSeedInput::Required
        }
        None => true,
    };
    let mut selected = BTreeSet::new();
    if pattern_requires {
        let mut inputs = BTreeMap::new();
        for note in &pattern.notes {
            let required = if let Some(graph) = note.note_graph {
                if let std::collections::btree_map::Entry::Vacant(entry) = inputs.entry(graph) {
                    entry.insert(
                        document
                            .analyze_note_graph(graph, limits.graph)
                            .map_err(NoteTransformError::from)?
                            .seeded_input()
                            == NoteGridSeedInput::Required,
                    );
                }
                *inputs.get(&graph).ok_or(NoteTransformError::Analysis(
                    NoteGridAnalysisError::NotNoteGraph(graph),
                ))?
            } else {
                true
            };
            if required {
                selected.insert(note.id);
            }
        }
    }
    let sources = prepare_sources(
        document,
        placement,
        placement_pass,
        transport_pass,
        limits.sources,
        Some(&selected),
    )
    .map_err(NoteTransformError::from)?;
    let mut controls = BTreeMap::new();
    let mut tempo_required = false;
    for graph in pattern.note_graph.into_iter().chain(
        pattern
            .notes
            .iter()
            .filter(|_| pattern_requires)
            .filter_map(|n| n.note_graph),
    ) {
        if let std::collections::btree_map::Entry::Vacant(entry) = controls.entry(graph) {
            let analysis = document
                .analyze_note_graph(graph, limits.graph)
                .map_err(NoteTransformError::from)?;
            tempo_required |= analysis
                .native_external_reads()
                .iter()
                .any(|read| read.source == crate::note_grid::NoteGridReadSource::Tempo);
            entry.insert(prepare_controls(document, graph, limits.graph)?);
        }
    }
    Ok((sources, controls, tempo_required))
}

pub(super) fn prepare_controls(
    document: &ProjectDocument,
    graph: GraphId,
    limits: NoteGridAnalysisLimits,
) -> Result<ControlGraph<'_>, ControlledNoteTransformError> {
    let analysis = document
        .analyze_note_graph(graph, limits)
        .map_err(NoteTransformError::from)?;
    let graph_data = document
        .data()
        .note_graphs
        .iter()
        .find(|g| g.id == graph)
        .ok_or(NoteTransformError::Analysis(
            NoteGridAnalysisError::NotNoteGraph(graph),
        ))?;
    let by_id: BTreeMap<_, _> = graph_data.nodes.iter().map(|n| (n.id, &n.config)).collect();
    let mut sources = BTreeMap::new();
    for node in analysis.stream_spine() {
        if !matches!(
            by_id.get(node),
            Some(NoteGridConfig::ProbabilityGate { .. })
        ) {
            continue;
        }
        for edge in graph_data.edges.iter().filter(|edge| {
            edge.to == *node && matches!(&edge.input, crate::note_grid::NoteInput::Control(_))
        }) {
            let config = *by_id.get(&edge.from).ok_or(NoteTransformError::Analysis(
                NoteGridAnalysisError::MissingNode(edge.from),
            ))?;
            let source = ControlSource::prepare(graph, edge.from, config)?;
            if sources.insert(*node, source).is_some() {
                return Err(
                    NoteTransformError::Analysis(NoteGridAnalysisError::InputWriter(*node)).into(),
                );
            }
        }
    }
    Ok(sources)
}

pub(super) fn program<'a>(
    document: &'a ProjectDocument,
    graph: GraphId,
    limits: NoteGridAnalysisLimits,
    controls: Option<&ControlGraph<'a>>,
    capability: ProgramCapabilities<'a>,
) -> Result<Program<'a>, NoteTransformError> {
    let analysis = document.analyze_note_graph(graph, limits)?;
    let graph_data = document
        .data()
        .note_graphs
        .iter()
        .find(|g| g.id == graph)
        .ok_or(NoteGridAnalysisError::NotNoteGraph(graph))?;
    let by_id: BTreeMap<_, _> = graph_data.nodes.iter().map(|n| (n.id, &n.config)).collect();
    let mut stages = Vec::new();
    let mut generator = None;
    for node in analysis.stream_spine() {
        let config = *by_id
            .get(node)
            .ok_or(NoteGridAnalysisError::MissingNode(*node))?;
        if matches!(config, NoteGridConfig::Euclidean { .. }) && capability.generation {
            generator = Some((*node, config));
            continue;
        }
        let fan_out = match config {
            NoteGridConfig::Arpeggiator(arp) if capability.arpeggiation => Some((
                if arp.mode == crate::note_grid::ArpMode::Custom {
                    arp.custom.len()
                } else {
                    0
                },
                16,
            )),
            NoteGridConfig::Script { .. }
                if capability
                    .scripts
                    .is_some_and(|cache| cache.programs.contains_key(node)) =>
            {
                None
            }
            NoteGridConfig::ScaleQuantize { .. } | NoteGridConfig::Delay { .. } => None,
            NoteGridConfig::Humanize { .. } if capability.seeded => None,
            NoteGridConfig::ProbabilityGate { .. }
                if capability.seeded
                    && (controls.is_some_and(|controls| controls.contains_key(node))
                        || !graph_data.edges.iter().any(|edge| {
                            edge.to == *node
                                && matches!(&edge.input, crate::note_grid::NoteInput::Control(_))
                        })) =>
            {
                None
            }
            NoteGridConfig::Chord {
                intervals,
                selection,
                ..
            } => Some((selection.active_intervals(intervals).len(), 8)),
            NoteGridConfig::Ratchet { count, .. } => Some((
                usize::try_from(count.get())
                    .map_err(|_| NoteTransformError::Arithmetic { node: *node })?,
                16,
            )),
            _ => return Err(NoteTransformError::Unsupported { graph, node: *node }),
        };
        if let Some((required, capacity)) = fan_out
            && required > capacity
        {
            return Err(NoteTransformError::FanOut {
                node: *node,
                required: NoteMaterialCount::new(required),
                capacity: NoteMaterialCount::new(capacity),
            });
        }
        stages.push((*node, config));
    }
    Ok(Program {
        stages,
        controls: controls.cloned().unwrap_or_default(),
        generator,
        requires_seeded: analysis.seeded_input() == NoteGridSeedInput::Required,
        scripts: capability.scripts,
    })
}

// Original first-encounter program-cache loop, with caller capability fields
// passed directly instead of being read from the Preparation wrapper.
pub(super) fn program_cache<'a>(
    document: &'a ProjectDocument,
    pattern: &crate::patterns::Pattern,
    requires_seeded: bool,
    limits: NoteGridAnalysisLimits,
    controls: Option<&ControlCache<'a>>,
    capability: ProgramCapabilities<'a>,
) -> Result<BTreeMap<GraphId, Program<'a>>, NoteTransformError> {
    let mut programs = BTreeMap::new();
    for graph in pattern.note_graph.into_iter().chain(
        pattern
            .notes
            .iter()
            .filter(|_| requires_seeded)
            .filter_map(|n| n.note_graph),
    ) {
        if let std::collections::btree_map::Entry::Vacant(entry) = programs.entry(graph) {
            entry.insert(program(
                document,
                graph,
                limits,
                controls.and_then(|cache| cache.get(&graph)),
                capability,
            )?);
        }
    }
    Ok(programs)
}

//! Counts scripts, macros and their edges.
use super::*;

/// Conservative storage upper bounds for Stage 8 macros, Scripts and fan-in sums.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub(in super::super) struct GraphStage8Counts {
    pub(in super::super) hosted_scripts: usize,
    pub(in super::super) standalone_scripts: usize,
    pub(in super::super) macro_nodes: usize,
    pub(in super::super) script_edges: usize,
    pub(in super::super) fan_in_nodes: usize,
}

impl GraphStage8Counts {
    pub(in super::super) const fn total_scripts(self) -> usize {
        self.hosted_scripts + self.standalone_scripts
    }
}

pub(in super::super) fn counts(graph: &GraphDefinition) -> Result<GraphStage8Counts> {
    let mut hosted_scripts = 0_usize;
    let mut standalone_scripts = 0_usize;
    let mut seen_macros = [false; 6];
    for node in &graph.nodes {
        match &node.definition {
            NodeDefinition::Script(_) => {
                standalone_scripts = standalone_scripts.checked_add(1).ok_or(
                    source_storage::SourceStorageError::Layout("standalone scripts"),
                )?;
            }
            NodeDefinition::ModMatrix(matrix) => {
                for slot in matrix.slots() {
                    if slot.script.is_some() {
                        hosted_scripts = hosted_scripts
                            .checked_add(1)
                            .ok_or(source_storage::SourceStorageError::Layout("hosted scripts"))?;
                    } else if slot.enabled
                        && slot.destination.is_some()
                        && let Some(ModulationSource::Macro(macro_source)) = &slot.source
                    {
                        seen_macros[macro_index(*macro_source)] = true;
                    }
                }
            }
            _ => {}
        }
    }
    let total_scripts = hosted_scripts
        .checked_add(standalone_scripts)
        .ok_or(source_storage::SourceStorageError::Layout("total scripts"))?;
    let macro_nodes = if total_scripts > 0 {
        ALL_MACROS.len()
    } else {
        seen_macros.iter().filter(|&&used| used).count()
    };
    let script_edges = total_scripts
        .checked_mul(perty_script::MAX_SOURCES)
        .ok_or(source_storage::SourceStorageError::Layout("script edges"))?;
    let mut fan_in_nodes = 0_usize;
    for (idx, edge) in graph.edges.iter().enumerate() {
        let earlier = graph.edges[..idx].iter().any(|prev| prev.to == edge.to);
        if earlier {
            continue;
        }
        if graph.edges[idx + 1..]
            .iter()
            .any(|later| later.to == edge.to)
        {
            // Lowering groups sums by engine port and domain. A dual-domain
            // socket may require both sums even for just two authored edges.
            // Quote before mixer promotion without allocating graph scratch.
            let dual = graph
                .nodes
                .iter()
                .find(|node| node.id == edge.to.node)
                .and_then(|node| {
                    oscillator_audio_modulation_port(
                        &node.definition,
                        edge.to.port.as_str(),
                        SignalDomain::Audio,
                    )
                })
                .is_some();
            fan_in_nodes = fan_in_nodes
                .checked_add(if dual { 2 } else { 1 })
                .ok_or(source_storage::SourceStorageError::Layout("fan-in nodes"))?;
        }
    }
    Ok(GraphStage8Counts {
        hosted_scripts,
        standalone_scripts,
        macro_nodes,
        script_edges,
        fan_in_nodes,
    })
}

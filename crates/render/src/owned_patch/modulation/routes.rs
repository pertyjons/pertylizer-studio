//! Collects and orders modulation routes.
use super::*;
use perty_project::mod_matrix::{ModMatrixPosition, ModMatrixSlot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum RouteSource {
    Signal {
        node: NodeId,
        port: PortId,
    },
    Macro(MacroSource),
    Parameter {
        node: NodeId,
        parameter: ParameterId,
        read: ParameterRead,
    },
    HostedScript {
        script_node: NodeId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in super::super) struct Route {
    pub identity: NativeModulationIdentity,
    pub matrix: NodeId,
    pub source: RouteSource,
    pub target: NodeId,
    pub parameter: ParameterId,
    pub depth: ModulationDepth,
}

impl Route {
    #[allow(dead_code)]
    pub(in super::super) const fn signal_source_node(self) -> Option<NodeId> {
        match self.source {
            RouteSource::Signal { node, .. } => Some(node),
            RouteSource::HostedScript { script_node } => Some(script_node),
            RouteSource::Macro(_) | RouteSource::Parameter { .. } => None,
        }
    }
}

/// Rows of the Mod Matrices in a patch that cannot be played, and why.
#[derive(Default)]
pub(in super::super) struct BrokenRows {
    rows: BTreeSet<(NodeId, ModMatrixPosition)>,
    pub(in super::super) faults: Vec<Fault>,
}

impl BrokenRows {
    fn insert(&mut self, matrix: NodeId, slot: &ModMatrixSlot, fault: Fault) {
        if self.rows.insert((matrix, slot.position)) {
            self.faults.push(fault);
        }
    }

    /// Takes a failure that belongs to the Script of one row, or gives it back.
    pub(in super::super) fn take(&mut self, graph: &GraphDefinition, fault: Fault) -> Result<()> {
        let of = |script: NodeId| match &fault {
            Fault::ScriptCompilation { script: failed, .. } => *failed == script,
            Fault::Unsupported { owner, .. } => *owner == EntityIdentity::of(script),
            _ => false,
        };
        let row = playable_rows(graph, self)
            .find(|(_, slot)| slot.script.as_ref().is_some_and(|script| of(script.id())));
        let Some((matrix, slot)) = row else {
            return Err(fault);
        };
        self.insert(matrix, slot, fault);
        Ok(())
    }
}

/// The enabled rows that are not known to be broken.
fn playable_rows<'a>(
    graph: &'a GraphDefinition,
    broken: &BrokenRows,
) -> impl Iterator<Item = (NodeId, &'a ModMatrixSlot)> {
    graph
        .nodes
        .iter()
        .filter_map(|node| match &node.definition {
            NodeDefinition::ModMatrix(matrix) => Some((node.id, matrix)),
            _ => None,
        })
        .flat_map(|(id, matrix)| matrix.slots().iter().map(move |slot| (id, slot)))
        .filter(|(id, slot)| slot.enabled && !broken.rows.contains(&(*id, slot.position)))
}

fn is_active_hosted_script(
    graph: &GraphDefinition,
    audible: &BTreeSet<NodeId>,
    broken: &BrokenRows,
    script_id: NodeId,
) -> bool {
    playable_rows(graph, broken).any(|(_, slot)| {
        slot.script
            .as_ref()
            .is_some_and(|script| script.id() == script_id)
            && (slot.destination.as_ref()).is_some_and(|to| audible.contains(&to.node))
    })
}

/// Adds everything that the audible modules listen to: sources of Mod Matrix rows,
/// what Scripts read, and the cables into them.
fn audible_nodes(
    graph: &GraphDefinition,
    active: &BTreeSet<NodeId>,
    broken: &BrokenRows,
) -> BTreeSet<NodeId> {
    let mut audible = active.clone();
    loop {
        let before = audible.len();
        for (_, slot) in playable_rows(graph, broken) {
            let Some(destination) = &slot.destination else {
                continue;
            };
            if !audible.contains(&destination.node)
                && !is_active_hosted_script(graph, &audible, broken, destination.node)
            {
                continue;
            }
            if let Some(hosted) = &slot.script {
                for target in hosted.definition().bindings().referenced_nodes() {
                    if graph.nodes.iter().any(|n| n.id == target) {
                        audible.insert(target);
                    }
                }
                continue;
            }
            match &slot.source {
                Some(ModulationSource::Signal { node, .. }) => {
                    if let Some(src) = graph.nodes.iter().find(|n| n.id == *node)
                        && is_control_modulation_source(&src.definition)
                    {
                        audible.insert(src.id);
                    }
                }
                Some(ModulationSource::Parameter { address, .. }) => {
                    if graph.nodes.iter().any(|n| n.id == address.node) {
                        audible.insert(address.node);
                    }
                }
                Some(ModulationSource::Macro(_)) | None => {}
            }
        }
        for node in &graph.nodes {
            if let NodeDefinition::Script(script) = &node.definition
                && audible.contains(&node.id)
            {
                for target in script.bindings().referenced_nodes() {
                    if graph.nodes.iter().any(|n| n.id == target) {
                        audible.insert(target);
                    }
                }
            }
        }
        for edge in &graph.edges {
            if audible.contains(&edge.to.node) {
                audible.insert(edge.from.node);
            }
        }
        if audible.len() == before {
            break;
        }
    }
    audible
}

pub(in super::super) fn routes(
    graph: &GraphDefinition,
    active: &mut BTreeSet<NodeId>,
    ns: ProjectNamespace,
    limits: &NativeLimits,
    extra_edges: EdgeCount,
    broken: &mut BrokenRows,
) -> Result<Vec<Route>> {
    // A broken row must not keep anything else alive, so start again without it.
    let (audible, mut routes) = loop {
        let audible = audible_nodes(graph, active, broken);
        let mut routes = Vec::new();
        let mut failed = Vec::new();
        for (matrix, slot) in playable_rows(graph, broken) {
            match route(graph, &audible, broken, ns, matrix, slot) {
                Ok(route) => routes.extend(route),
                Err(fault) => failed.push((matrix, slot, fault)),
            }
        }
        if failed.is_empty() {
            break (audible, routes);
        }
        for (matrix, slot, fault) in failed {
            broken.insert(matrix, slot, fault);
        }
    };
    *active = audible;
    routes.sort_by_key(|route| route.identity);
    let combined = graph
        .edges
        .len()
        .checked_add(routes.len())
        .and_then(|count| count.checked_add(usize::try_from(extra_edges.get()).ok()?))
        .ok_or(Fault::Overflow("combined modulation edges"))?;
    let required = EdgeCount::measured(
        u32::try_from(combined).map_err(|_| Fault::Overflow("combined modulation edges"))?,
    );
    if required > limits.graph_edges {
        return Err(Fault::GraphEdges {
            required,
            limit: limits.graph_edges,
        });
    }
    Ok(routes)
}

/// One row of a Mod Matrix, or none when it changes nothing.
fn route(
    graph: &GraphDefinition,
    audible: &BTreeSet<NodeId>,
    broken: &BrokenRows,
    ns: ProjectNamespace,
    matrix: NodeId,
    slot: &ModMatrixSlot,
) -> Result<Option<Route>> {
    let Some(destination) = &slot.destination else {
        return Ok(None);
    };
    let dest_active = audible.contains(&destination.node)
        || is_active_hosted_script(graph, audible, broken, destination.node);
    // Nothing hears a module outside the way to the output.
    if !dest_active {
        return Ok(None);
    }
    let (parameter, unit, scale) =
        resolve_parameter_target(graph, destination.node, &destination.parameter, matrix)?;
    let (source, depth_amount) = if let Some(hosted) = &slot.script {
        (
            RouteSource::HostedScript {
                script_node: hosted.id(),
            },
            scale,
        )
    } else {
        let Some(src) = &slot.source else {
            return Ok(None);
        };
        let resolved_source = match src {
            ModulationSource::Signal { node, port } => {
                let source_node = graph
                    .nodes
                    .iter()
                    .find(|n| n.id == *node)
                    .ok_or_else(|| unsupported(matrix, "modulation source binding"))?;
                if !is_control_modulation_source(&source_node.definition) {
                    return Err(unsupported(matrix, "modulation source kind"));
                }
                let outlet = super::super::scripts::modulation_outlet(
                    &source_node.definition,
                    port.as_str(),
                )
                .ok_or_else(|| unsupported(matrix, "modulation source port"))?;
                RouteSource::Signal {
                    node: source_node.id,
                    port: outlet,
                }
            }
            ModulationSource::Macro(macro_source) => RouteSource::Macro(*macro_source),
            ModulationSource::Parameter { address, layer } => {
                let (src_param, _, _) =
                    resolve_parameter_target(graph, address.node, &address.parameter, matrix)
                        .map_err(|_| unsupported(matrix, "modulation source parameter"))?;
                RouteSource::Parameter {
                    node: address.node,
                    parameter: src_param,
                    read: map_parameter_layer(*layer),
                }
            }
        };
        (resolved_source, slot.amount.as_bipolar().as_f32() * scale)
    };
    Ok(Some(Route {
        identity: NativeModulationIdentity::new(
            checked(LogicalNodeIdentity::new(ns, matrix.as_u64()))?,
            slot.position,
        ),
        matrix,
        source,
        target: destination.node,
        parameter,
        depth: checked(ModulationDepth::new(unit, depth_amount))?,
    }))
}

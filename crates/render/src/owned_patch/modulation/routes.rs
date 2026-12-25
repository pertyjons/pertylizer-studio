//! Collects and orders modulation routes.
use super::*;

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

fn is_active_hosted_script(
    graph: &GraphDefinition,
    audible: &NativeSet<NodeId>,
    script_id: NodeId,
) -> bool {
    for candidate in &graph.nodes {
        let NodeDefinition::ModMatrix(matrix) = &candidate.definition else {
            continue;
        };
        for slot in matrix.slots() {
            if slot.enabled
                && let Some(dest) = &slot.destination
                && let Some(script) = &slot.script
                && script.id() == script_id
                && audible.contains(&dest.node)
            {
                return true;
            }
        }
    }
    false
}

pub(in super::super) fn routes(
    graph: &GraphDefinition,
    active: &mut NativeSet<NodeId>,
    ns: CoreNamespace,
    limits: &NativeLimits,
    extra_edges: EdgeCount,
) -> Result<Vec<Route>> {
    let quote = RouteStorageQuote::for_graph(graph, active.storage_entries())?;
    let mut audible = active.try_copy()?;
    let mut routes = source_storage::reserve(quote.entries, "modulation routes")?;
    let mut scratch = source_storage::reserve(quote.entries, "modulation sort scratch")?;
    // Fixed-point expansion (in-place on `audible`, zero extra allocation): pull in
    // sources of active Mod Matrix routes, Script binding targets, and upstream cables
    // feeding any newly-activated modulator (e.g. LFO -> LFO.rate or Envelope -> LFO.rate_cv).
    loop {
        let before = audible.len();
        for matrix in &graph.nodes {
            let NodeDefinition::ModMatrix(definition) = &matrix.definition else {
                continue;
            };
            for slot in definition.slots() {
                if !slot.enabled {
                    continue;
                }
                let Some(destination) = &slot.destination else {
                    continue;
                };
                if !audible.contains(&destination.node)
                    && !is_active_hosted_script(graph, &audible, destination.node)
                {
                    continue;
                }
                if let Some(hosted) = &slot.script {
                    for target in hosted.definition().bindings().referenced_nodes() {
                        if graph.nodes.iter().any(|n| n.id == target) {
                            audible.insert(target)?;
                        }
                    }
                    continue;
                }
                match &slot.source {
                    Some(ModulationSource::Signal { node, .. }) => {
                        if let Some(src) = graph.nodes.iter().find(|n| n.id == *node)
                            && is_control_modulation_source(&src.definition)
                        {
                            audible.insert(src.id)?;
                        }
                    }
                    Some(ModulationSource::Parameter { address, .. }) => {
                        if graph.nodes.iter().any(|n| n.id == address.node) {
                            audible.insert(address.node)?;
                        }
                    }
                    Some(ModulationSource::Macro(_)) | None => {}
                }
            }
        }
        for node in &graph.nodes {
            if let NodeDefinition::Script(script) = &node.definition
                && audible.contains(&node.id)
            {
                for target in script.bindings().referenced_nodes() {
                    if graph.nodes.iter().any(|n| n.id == target) {
                        audible.insert(target)?;
                    }
                }
            }
        }
        for edge in &graph.edges {
            if audible.contains(&edge.to.node) {
                audible.insert(edge.from.node)?;
            }
        }
        if audible.len() == before {
            break;
        }
    }
    for matrix in &graph.nodes {
        let NodeDefinition::ModMatrix(definition) = &matrix.definition else {
            continue;
        };
        for slot in definition.slots() {
            if !slot.enabled || slot.destination.is_none() {
                continue;
            }
            let Some(destination) = &slot.destination else {
                continue;
            };
            let dest_active = audible.contains(&destination.node)
                || is_active_hosted_script(graph, &audible, destination.node);
            if !dest_active {
                if slot.script.is_none() && slot.source.is_none() {
                    continue;
                }
                return Err(unsupported(
                    matrix.id,
                    "modulation target outside audible component",
                ));
            }
            let (parameter, unit, scale) = resolve_parameter_target(
                graph,
                destination.node,
                &destination.parameter,
                matrix.id,
            )?;
            let (source, depth_amount) = if let Some(hosted) = &slot.script {
                (
                    RouteSource::HostedScript {
                        script_node: hosted.id(),
                    },
                    scale,
                )
            } else {
                let Some(src) = &slot.source else {
                    continue;
                };
                let resolved_source = match src {
                    ModulationSource::Signal { node, port } => {
                        let source_node =
                            graph.nodes.iter().find(|n| n.id == *node).ok_or_else(|| {
                                unsupported(matrix.id, "modulation source binding")
                            })?;
                        if !is_control_modulation_source(&source_node.definition) {
                            return Err(unsupported(matrix.id, "modulation source kind"));
                        }
                        let outlet = super::super::scripts::modulation_outlet(
                            &source_node.definition,
                            port.as_str(),
                        )
                        .ok_or_else(|| unsupported(matrix.id, "modulation source port"))?;
                        RouteSource::Signal {
                            node: source_node.id,
                            port: outlet,
                        }
                    }
                    ModulationSource::Macro(macro_source) => RouteSource::Macro(*macro_source),
                    ModulationSource::Parameter { address, layer } => {
                        let (src_param, _, _) = resolve_parameter_target(
                            graph,
                            address.node,
                            &address.parameter,
                            matrix.id,
                        )
                        .map_err(|_| unsupported(matrix.id, "modulation source parameter"))?;
                        RouteSource::Parameter {
                            node: address.node,
                            parameter: src_param,
                            read: map_parameter_layer(*layer),
                        }
                    }
                };
                (resolved_source, slot.amount.as_bipolar().as_f32() * scale)
            };
            source_storage::push(
                &mut routes,
                Route {
                    identity: NativeModulationIdentity::new(
                        checked(LogicalNodeIdentity::new(ns, matrix.id.as_u64()))?,
                        slot.position,
                    ),
                    matrix: matrix.id,
                    source,
                    target: destination.node,
                    parameter,
                    depth: checked(ModulationDepth::new(unit, depth_amount))?,
                },
                "modulation routes",
            )?;
        }
    }
    for id in audible.iter() {
        active.insert(*id)?;
    }
    for route in &routes {
        source_storage::push(&mut scratch, *route, "modulation sort scratch")?;
    }
    stable_sort_routes(&mut routes, &mut scratch)?;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(in super::super) struct RouteStorageQuote {
    pub(in super::super) entries: SourceStorageEntries,
    pub(in super::super) construction: perty_project::authoring::recording::RuntimeBytes,
    pub(in super::super) prepared: perty_project::authoring::recording::RuntimeBytes,
}

impl RouteStorageQuote {
    pub(in super::super) fn for_graph(
        graph: &GraphDefinition,
        audible_entries: BindingEntries,
    ) -> Result<Self> {
        let count = graph.nodes.iter().try_fold(0usize, |sum, node| {
            let count = match &node.definition {
                NodeDefinition::ModMatrix(definition) => definition.slots().len(),
                _ => 0,
            };
            sum.checked_add(count)
                .ok_or(source_storage::SourceStorageError::Layout(
                    "modulation slots",
                ))
        })?;
        Self::for_entries(SourceStorageEntries::new(count), audible_entries)
    }
    pub(in super::super) fn for_entries(
        entries: SourceStorageEntries,
        audible_entries: BindingEntries,
    ) -> Result<Self> {
        let prepared = source_storage::bytes::<Route>(entries, "modulation routes")?;
        let construction = source_storage::add(
            source_storage::add(prepared, prepared)?,
            NativeBindings::<NodeId, ()>::required_heap(audible_entries)?,
        )?;
        Ok(Self {
            entries,
            construction,
            prepared,
        })
    }
}

pub(super) fn stable_sort_routes(routes: &mut [Route], scratch: &mut [Route]) -> Result<()> {
    if routes.len() != scratch.len() {
        return Err(source_storage::SourceStorageError::Capacity {
            name: "modulation sort scratch",
            limit: SourceStorageEntries::new(scratch.len()),
        }
        .into());
    }
    let n = routes.len();
    let mut width = 1usize;
    while width < n {
        let mut left = 0usize;
        while left < n {
            let mid = left.saturating_add(width).min(n);
            let end = mid.saturating_add(width).min(n);
            let (mut a, mut b) = (left, mid);
            for out in &mut scratch[left..end] {
                // Each output consumes a remaining record from [left, mid) or [mid, end).
                // If the left side is exhausted, the right side still has a record.
                if a < mid && (b >= end || routes[a].identity <= routes[b].identity) {
                    *out = routes[a];
                    a += 1;
                } else {
                    *out = routes[b];
                    b += 1;
                }
            }
            left = end;
        }
        routes.copy_from_slice(scratch);
        width = width.saturating_mul(2);
    }
    Ok(())
}

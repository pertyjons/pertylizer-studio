//! Collects and orders modulation routes.
use super::*;
use perty_project::{
    mod_matrix::{ModMatrixPosition, ModMatrixSlot, ModulationParameter},
    script_bindings::{ScriptBindingTable, ScriptBindingTarget},
};

/// What a route reads or moves: a module or a Script, or one row of a Mod Matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct Place {
    pub node: NodeId,
    pub row: Option<ModMatrixPosition>,
}

impl Place {
    fn new(graph: &GraphDefinition, node: NodeId, parameter: &ParameterSelector) -> Self {
        let owner = graph.nodes.iter().find(|candidate| candidate.id == node);
        let row = owner.and_then(|owner| driven::row(&owner.definition, parameter));
        Self { node, row }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum RouteSource {
    Signal {
        node: NodeId,
        port: PortId,
    },
    Macro(MacroSource),
    Parameter {
        place: Place,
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
    pub row: ModMatrixPosition,
    pub source: RouteSource,
    pub target: Place,
    pub parameter: ParameterId,
    /// The modulation at full amount.
    pub depth: ModulationDepth,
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

/// What the output hears.
#[derive(Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Audible {
    pub(in super::super) nodes: BTreeSet<NodeId>,
    /// The rows with an amount that something uses: the row itself, another row or a Script.
    pub(in super::super) rows: BTreeSet<(NodeId, ModMatrixPosition)>,
    /// The Scripts in the Mod Matrices.
    scripts: BTreeSet<NodeId>,
}

impl Audible {
    /// What the output of a graph hears when every row of its Mod Matrices can play.
    pub fn new(graph: &GraphDefinition) -> Self {
        let output = graph.output.iter().map(|output| output.node).collect();
        audible_nodes(graph, &output, &BrokenRows::default())
    }

    /// Whether the output hears a change of the parameter.
    #[must_use]
    pub fn hears(&self, graph: &GraphDefinition, target: &ModulationParameter) -> bool {
        self.has(Place::new(graph, target.node, &target.parameter))
    }

    fn has(&self, place: Place) -> bool {
        match place.row {
            Some(row) => self.rows.contains(&(place.node, row)),
            None => self.nodes.contains(&place.node) || self.scripts.contains(&place.node),
        }
    }

    /// The rows of a Mod Matrix play one by one, and the module itself not at all.
    fn listen(&mut self, graph: &GraphDefinition, place: Place) {
        let Place { node, row } = place;
        let found = graph.nodes.iter().find(|candidate| candidate.id == node);
        match (row, found.map(|node| &node.definition)) {
            (Some(row), _) => {
                self.rows.insert((node, row));
            }
            (None, None | Some(NodeDefinition::ModMatrix(_))) => {}
            (None, Some(_)) => {
                self.nodes.insert(node);
            }
        }
    }

    fn listen_to_bindings(&mut self, graph: &GraphDefinition, bindings: &ScriptBindingTable) {
        for binding in bindings.rows() {
            match &binding.target {
                ScriptBindingTarget::Parameter { address, .. } => {
                    self.listen(
                        graph,
                        Place::new(graph, address.node(), &address.selector()),
                    );
                }
                target => {
                    if let Some(node) = target.node() {
                        self.listen(graph, Place { node, row: None });
                    }
                }
            }
        }
    }

    fn len(&self) -> usize {
        self.nodes.len() + self.rows.len() + self.scripts.len()
    }
}

/// Adds everything that the audible modules listen to: sources of Mod Matrix rows,
/// what Scripts read, and the cables into them.
fn audible_nodes(
    graph: &GraphDefinition,
    active: &BTreeSet<NodeId>,
    broken: &BrokenRows,
) -> Audible {
    let mut audible = Audible {
        nodes: active.clone(),
        ..Audible::default()
    };
    loop {
        let before = audible.len();
        for (matrix, slot) in playable_rows(graph, broken) {
            let Some(destination) = &slot.destination else {
                continue;
            };
            if !audible.has(Place::new(graph, destination.node, &destination.parameter)) {
                continue;
            }
            // A Script plays at full depth, whatever the amount.
            if let Some(hosted) = &slot.script {
                audible.scripts.insert(hosted.id());
                audible.listen_to_bindings(graph, hosted.definition().bindings());
                continue;
            }
            if slot.source.is_some() {
                audible.rows.insert((matrix, slot.position));
            }
            match &slot.source {
                Some(ModulationSource::Signal { node, .. }) => {
                    if let Some(src) = graph.nodes.iter().find(|n| n.id == *node)
                        && is_control_modulation_source(&src.definition)
                    {
                        audible.nodes.insert(src.id);
                    }
                }
                Some(ModulationSource::Parameter { address, .. }) => {
                    audible.listen(graph, Place::new(graph, address.node, &address.parameter));
                }
                Some(ModulationSource::Macro(_)) | None => {}
            }
        }
        for node in &graph.nodes {
            if let NodeDefinition::Script(script) = &node.definition
                && audible.nodes.contains(&node.id)
            {
                audible.listen_to_bindings(graph, script.bindings());
            }
        }
        for edge in &graph.edges {
            if audible.nodes.contains(&edge.to.node) {
                audible.nodes.insert(edge.from.node);
            }
        }
        if audible.len() == before {
            break;
        }
    }
    audible
}

/// The routes that play, and everything that the output hears through them and through the
/// `active` modules.
pub(in super::super) fn routes(
    graph: &GraphDefinition,
    active: &BTreeSet<NodeId>,
    ns: ProjectNamespace,
    limits: &NativeLimits,
    extra_edges: EdgeCount,
    broken: &mut BrokenRows,
) -> Result<(Vec<Route>, Audible)> {
    // A broken row must not keep anything else alive, so start again without it.
    let (audible, mut routes) = loop {
        let audible = audible_nodes(graph, active, broken);
        let mut routes = Vec::new();
        let mut failed = Vec::new();
        for (matrix, slot) in playable_rows(graph, broken) {
            match route(graph, &audible, ns, matrix, slot) {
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
    routes.sort_by_key(|route| route.identity);
    // One modulation into the amount of the row, and one from it.
    let modulations = routes.iter().map(|route| match route.source {
        RouteSource::HostedScript { .. } => 1,
        _ => 2,
    });
    let combined = (graph.edges.len())
        .checked_add(modulations.sum())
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
    Ok((routes, audible))
}

/// One row of a Mod Matrix, or none when it changes nothing.
fn route(
    graph: &GraphDefinition,
    audible: &Audible,
    ns: ProjectNamespace,
    matrix: NodeId,
    slot: &ModMatrixSlot,
) -> Result<Option<Route>> {
    let Some(destination) = &slot.destination else {
        return Ok(None);
    };
    // Nothing hears a module outside the way to the output.
    let target = Place::new(graph, destination.node, &destination.parameter);
    if !audible.has(target) {
        return Ok(None);
    }
    let (parameter, unit, scale) =
        resolve_parameter_target(graph, destination.node, &destination.parameter, matrix)?;
    let source = if let Some(hosted) = &slot.script {
        RouteSource::HostedScript {
            script_node: hosted.id(),
        }
    } else {
        let Some(src) = &slot.source else {
            return Ok(None);
        };
        match src {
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
                let place = Place::new(graph, address.node, &address.parameter);
                if !audible.has(place) {
                    return Err(unsupported(matrix, "modulation source parameter"));
                }
                RouteSource::Parameter {
                    place,
                    parameter: src_param,
                    read: map_parameter_layer(*layer),
                }
            }
        }
    };
    Ok(Some(Route {
        identity: NativeModulationIdentity::new(
            checked(LogicalNodeIdentity::new(ns, matrix.as_u64()))?,
            slot.position,
        ),
        matrix,
        row: slot.position,
        source,
        target,
        parameter,
        depth: checked(ModulationDepth::new(unit, scale))?,
    }))
}

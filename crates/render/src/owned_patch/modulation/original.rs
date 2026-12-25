//! Frozen selector/routes from 3ece7c2d; import/caller adapters only.
use super::*;
fn native_key_original(owner: NodeId, value: &impl serde::Serialize) -> Result<String> {
    // Test consumer only: inspect the current type's own representation in each
    // isolated pending proposal. This is not a production persisted reader.
    let value = checked(serde_json::to_value(value))?;
    value
        .as_str()
        .or_else(|| value.get("native").and_then(serde_json::Value::as_str))
        .map(str::to_owned)
        .ok_or_else(|| unsupported(owner, "modulation parameter selector"))
}

pub(in super::super) fn routes_original(
    graph: &GraphDefinition,
    active: &mut NativeSet<NodeId>,
    ns: CoreNamespace,
    limits: &NativeLimits,
    extra_edges: EdgeCount,
) -> Result<Vec<Route>> {
    let audible = active.try_copy()?;
    let mut routes = Vec::new();
    for matrix in &graph.nodes {
        let NodeDefinition::ModMatrix(definition) = &matrix.definition else {
            continue;
        };
        for slot in definition.slots() {
            if !slot.enabled || slot.destination.is_none() {
                continue;
            }
            if slot.script.is_some() {
                return Err(unsupported(matrix.id, "modulation script"));
            }
            let (Some(source), Some(destination)) = (&slot.source, &slot.destination) else {
                continue;
            };
            if !audible.contains(&destination.node) {
                return Err(unsupported(
                    matrix.id,
                    "modulation target outside audible component",
                ));
            }
            let ModulationSource::Signal { node, port } = source else {
                return Err(unsupported(matrix.id, "modulation source kind"));
            };
            if port.as_str() != "out" {
                return Err(unsupported(matrix.id, "modulation source port"));
            }
            let source = graph
                .nodes
                .iter()
                .find(|n| n.id == *node)
                .ok_or_else(|| unsupported(matrix.id, "modulation source binding"))?;
            if !matches!(source.definition, NodeDefinition::Lfo(_)) {
                return Err(unsupported(matrix.id, "modulation source kind"));
            }
            if graph
                .edges
                .iter()
                .any(|edge| edge.from.node == source.id || edge.to.node == source.id)
            {
                return Err(unsupported(source.id, "direct LFO cable"));
            }
            let target = graph
                .nodes
                .iter()
                .find(|n| n.id == destination.node)
                .ok_or_else(|| unsupported(matrix.id, "modulation target binding"))?;
            let key = native_key_original(matrix.id, &destination.parameter)
                .map_err(|_| unsupported(matrix.id, "modulation parameter selector"))?;
            let (parameter, scale) = match (&target.definition, key.as_str()) {
                (NodeDefinition::Filter(_), "cutoff") => {
                    (parameters::FILTER_CUTOFF, CUTOFF_MOD_SEMITONES)
                }
                (NodeDefinition::Oscillator(_), "pitch") => {
                    (parameters::SAMPLER_PITCH, PITCH_MOD_SEMITONES)
                }
                (NodeDefinition::Oscillator(_), "detune") => {
                    (parameters::SAMPLER_PITCH, DETUNE_MOD_SEMITONES)
                }
                (NodeDefinition::Oscillator(_), "frequency") => {
                    (parameters::SAMPLER_PITCH, FREQUENCY_MOD_SEMITONES)
                }
                _ => return Err(unsupported(matrix.id, "modulation target law")),
            };
            routes.push(Route {
                identity: NativeModulationIdentity::new(
                    checked(LogicalNodeIdentity::new(ns, matrix.id.as_u64()))?,
                    slot.position,
                ),
                matrix: matrix.id,
                source: RouteSource::Signal {
                    node: source.id,
                    port: PortId::FIRST,
                },
                target: target.id,
                parameter,
                depth: checked(ModulationDepth::new(
                    ModulationUnit::Semitones,
                    slot.amount.as_bipolar().as_f32() * scale,
                ))?,
            });
            active.insert(source.id)?;
        }
    }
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

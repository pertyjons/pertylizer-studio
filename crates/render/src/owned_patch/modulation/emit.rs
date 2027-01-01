//! Gives the engine each route.
use super::*;
use crate::owned_patch::{driven::Players, order::SameQuantum, scripts::SharedSources};
use perty_engine::ir::{GraphIrBuilder, ModulationTiming};

/// Adds the routes, and says which route each modulation comes from. `prepass` says whether
/// the signal of a module is there before the modules that it modulates.
pub(in super::super) fn emit(
    mut builder: GraphIrBuilder,
    routes: &[Route],
    players: Players<'_>,
    shared: &SharedSources,
    prepass: impl Fn(NodeId) -> bool,
) -> Result<(GraphIrBuilder, Vec<NativeModulationIdentity>)> {
    let core = |place: Place| {
        let player = players.at(place.node, place.row);
        player.ok_or_else(|| unsupported(place.node, "execution address"))
    };
    // Modules that steer each other hear what the other gave in the quantum before.
    let mut order = SameQuantum::default();
    let mut current = |source, target| {
        if order.reads_late(source, target) {
            ModulationTiming::PreviousQuantum
        } else {
            ModulationTiming::CurrentQuantum
        }
    };
    let mut identities = Vec::new();
    for route in routes {
        let target = core(route.target)?;
        let signal = |node| core(Place { node, row: None });
        let mut timing = |node, source, target| {
            if prepass(node) {
                current(source, target)
            } else {
                ModulationTiming::PreviousQuantum
            }
        };
        let row = core(Place {
            node: route.matrix,
            row: Some(route.row),
        })?;
        let value = (row, parameters::SOURCE_VALUE);
        let whole = checked(ModulationDepth::new(ModulationUnit::Physical, 1.0))?;
        builder = match route.source {
            RouteSource::Signal { node, port } => {
                let source = signal(node)?;
                let timing = timing(node, source, row);
                builder.modulate_with_timing((source, port), value, whole, timing)
            }
            RouteSource::Macro(source) => {
                let source = *shared
                    .get(&source.into())
                    .ok_or_else(|| unsupported(route.matrix, "modulation macro binding"))?;
                let timing = ModulationTiming::CurrentQuantum;
                builder.modulate_with_timing((source, PortId::FIRST), value, whole, timing)
            }
            RouteSource::Parameter {
                place,
                parameter,
                read,
            } => builder.modulate_from_parameter((core(place)?, parameter), read, value, whole),
            RouteSource::HostedScript { script_node } => {
                let source = signal(script_node)?;
                let timing = timing(script_node, source, row);
                builder.modulate_with_timing((source, PortId::FIRST), value, whole, timing)
            }
        };
        builder = builder.modulate_with_timing(
            (row, PortId::FIRST),
            (target, route.parameter),
            route.depth,
            current(row, target),
        );
        identities.extend([route.identity; 2]);
    }
    Ok((builder, identities))
}

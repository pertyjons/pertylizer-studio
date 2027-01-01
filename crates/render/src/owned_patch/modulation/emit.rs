//! Gives the engine each route.
use super::*;
use crate::owned_patch::{driven::Players, scripts::SharedSources};
use perty_engine::ir::{GraphIrBuilder, ModulationTiming};

/// The modulations that read what their source gives in the same quantum.
#[derive(Default)]
struct Current(Vec<(CoreNode, CoreNode)>);

impl Current {
    fn reaches(&self, from: CoreNode, to: CoreNode) -> bool {
        let mut found = BTreeSet::from([from]);
        let mut waiting = vec![from];
        while let Some(node) = waiting.pop() {
            if node == to {
                return true;
            }
            for (_, next) in self.0.iter().filter(|(source, _)| *source == node) {
                if found.insert(*next) {
                    waiting.push(*next);
                }
            }
        }
        false
    }

    /// Modules that steer each other hear what the other gave in the quantum before.
    fn timing(&mut self, source: CoreNode, target: CoreNode) -> ModulationTiming {
        if self.reaches(target, source) {
            return ModulationTiming::PreviousQuantum;
        }
        self.0.push((source, target));
        ModulationTiming::CurrentQuantum
    }
}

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
    let mut current = Current::default();
    let mut identities = Vec::new();
    for route in routes {
        let target = core(route.target)?;
        let signal = |node| core(Place { node, row: None });
        let mut timing = |node, source, target| {
            if prepass(node) {
                current.timing(source, target)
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
            current.timing(row, target),
        );
        identities.extend([route.identity; 2]);
    }
    Ok((builder, identities))
}

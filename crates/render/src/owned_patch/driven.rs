//! How sources move the settings that the engine lists in one table.
use super::{automation::ValueMap, *};
use perty_engine::{
    ir::{ModulationUnit, ParameterId},
    node::{NodeKindId, ParameterUnit, driven},
};
use perty_project::authoring::parameter_domains;

macro_rules! modules {
    ($($kind:ident $name:literal)+) => {
        /// The module as the parameter table and the engine name it.
        fn kind(node: &NodeDefinition) -> Option<(&'static str, NodeKindId)> {
            Some(match node {
                $(NodeDefinition::$kind(_) => ($name, NodeKindId::$kind),)+
                _ => return None,
            })
        }
    };
}

include!("driven/modules.rs");

/// The settings of a module that every source can move.
pub(super) fn fields(
    node: &NodeDefinition,
) -> impl Iterator<Item = (&'static str, ParameterId, ParameterUnit)> {
    kind(node)
        .into_iter()
        .flat_map(|(_, kind)| driven::fields(kind))
}

pub(super) fn field(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ParameterUnit)> {
    let (_, parameter, unit) = fields(node).find(|(name, ..)| *name == key)?;
    Some((parameter, unit))
}

/// Whether every source can move this setting while it plays.
#[must_use]
pub fn is_driven(node: &NodeDefinition, key: &str) -> bool {
    field(node, key).is_some()
}

/// The values at the ends of the dial, and whether it is logarithmic.
fn travel(node: &NodeDefinition, key: &str) -> Option<(f32, f32, bool)> {
    let dial = parameter_domains::field(kind(node)?.0, &format!("/{key}"))?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let end = |end: i64| dial.to_native(end as f64) as f32;
    Some((
        end(dial.minimum?),
        end(dial.maximum?),
        dial.scale == "logarithmic",
    ))
}

/// The parameter, the unit, and the reach of a modulation of full depth.
pub(super) fn modulation(
    node: &NodeDefinition,
    key: &str,
) -> Option<(ParameterId, ModulationUnit, f32)> {
    let (parameter, unit) = field(node, key)?;
    let (unit, reach) = match unit {
        ParameterUnit::Hertz => (ModulationUnit::Semitones, 48.0),
        ParameterUnit::NormalizedValue => (ModulationUnit::Normalized, 1.0),
        ParameterUnit::BipolarValue => (ModulationUnit::Bipolar, 1.0),
        // The whole travel of the dial.
        _ => {
            let (min, max, _) = travel(node, key)?;
            (ModulationUnit::Physical, max - min)
        }
    };
    Some((parameter, unit, reach))
}

/// The parameter, and the values that a lane from bottom to top stands for: the travel of
/// its dial.
pub(super) fn automation(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ValueMap)> {
    let (parameter, _) = field(node, key)?;
    let (min, max, logarithmic) = travel(node, key)?;
    let map = if logarithmic {
        ValueMap::LogRange { min, max }
    } else {
        ValueMap::LinearRange { min, max }
    };
    Some((parameter, map))
}

#[cfg(test)]
mod tests;

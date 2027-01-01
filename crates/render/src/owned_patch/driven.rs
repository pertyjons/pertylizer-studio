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

/// The name that a setting has now. Projects from V1 have the others.
fn current<'a>(node: &NodeDefinition, key: &'a str) -> &'a str {
    match (node, key) {
        (NodeDefinition::Delay(_), "tone") => "high_cut_position",
        _ => key,
    }
}

pub(super) fn field(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ParameterUnit)> {
    let key = current(node, key);
    let (_, parameter, unit) = fields(node).find(|(name, ..)| *name == key)?;
    Some((parameter, unit))
}

/// Whether every source can move this setting while it plays.
#[must_use]
pub fn is_driven(node: &NodeDefinition, key: &str) -> bool {
    field(node, key).is_some()
}

/// The values that the travel of the dial goes through.
fn travel(node: &NodeDefinition, key: &str) -> Option<ValueMap> {
    let path = format!("/{}", current(node, key));
    let dial = parameter_domains::field(kind(node)?.0, &path)?;
    if dial.authored_type == "bool" {
        return Some(ValueMap::Bool);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let end = |end: i64| dial.to_native(end as f64) as f32;
    let (min, max) = (end(dial.minimum?), end(dial.maximum?));
    Some(match dial.scale {
        "logarithmic" => ValueMap::LogRange { min, max },
        "exponential" | "squared" | "quadratic (Studio)" => ValueMap::SquareRange { min, max },
        _ => ValueMap::LinearRange { min, max },
    })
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
        ParameterUnit::Gate => (ModulationUnit::Boolean, 1.0),
        // The whole travel of the dial.
        _ => {
            let travel = travel(node, key)?;
            (ModulationUnit::Physical, travel.map(1.0) - travel.map(0.0))
        }
    };
    Some((parameter, unit, reach))
}

/// The parameter, and the values that a lane from bottom to top stands for: the travel of
/// its dial.
pub(super) fn automation(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ValueMap)> {
    let (parameter, _) = field(node, key)?;
    Some((parameter, travel(node, key)?))
}

#[cfg(test)]
mod tests;

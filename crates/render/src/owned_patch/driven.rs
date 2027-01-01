//! How sources move the settings that the engine lists in one table.
use super::{automation::ValueMap, *};
use perty_engine::{
    ir::{ModulationUnit, ParameterId},
    node::{NodeKindId, ParameterUnit, driven},
};
use perty_project::authoring::parameter_domains::{self, DialCurve, current_key};

macro_rules! modules {
    ($($kind:ident $name:literal $played:ident)+) => {
        /// The module as the parameter table and the engine name it.
        fn kind(node: &NodeDefinition) -> Option<(&'static str, NodeKindId)> {
            Some(match node {
                $(NodeDefinition::$kind(_) => ($name, NodeKindId::$played),)+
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
    let key = current_key(node, key);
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
    let path = format!("/{}", current_key(node, key));
    let dial = parameter_domains::field(kind(node)?.0, &path)?;
    if dial.authored_type == "bool" {
        return Some(ValueMap::Bool);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let end = |end: i64| dial.to_native(end as f64) as f32;
    let (min, max) = (end(dial.minimum?), end(dial.maximum?));
    Some(match dial.curve() {
        DialCurve::Logarithmic => ValueMap::LogRange { min, max },
        DialCurve::Quadratic => ValueMap::SquareRange { min, max },
        DialCurve::Linear => ValueMap::LinearRange { min, max },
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
        ParameterUnit::LinearAmplitude => (ModulationUnit::Decibels, 24.0),
        // The whole travel of the dial, or from its middle to a side.
        _ => {
            let travel = travel(node, key)?;
            let (min, max) = (travel.map(0.0), travel.map(1.0));
            let reach = if min < 0.0 && max > 0.0 {
                max
            } else {
                max - min
            };
            (ModulationUnit::Physical, reach)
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

//! How sources move the settings that the engine lists in one table.
use super::{automation::ValueMap, *};
use perty_engine::{
    ir::{ModulationUnit, ParameterId},
    node::{NodeKindId, ParameterUnit, driven},
};

fn field(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ParameterUnit)> {
    let kind = match node {
        NodeDefinition::Eq(_) => NodeKindId::Eq,
        NodeDefinition::FormantFilter(_) => NodeKindId::FormantFilter,
        _ => return None,
    };
    driven::field(kind, key)
}

/// The parameter, the unit, and the reach of a modulation of full depth.
pub(super) fn modulation(
    node: &NodeDefinition,
    key: &str,
) -> Option<(ParameterId, ModulationUnit, f32)> {
    let (parameter, unit) = field(node, key)?;
    let (unit, reach) = match unit {
        ParameterUnit::Hertz => (ModulationUnit::Semitones, 48.0),
        ParameterUnit::Decibels => (ModulationUnit::Physical, 24.0),
        ParameterUnit::QualityFactor => (ModulationUnit::Physical, 10.0),
        ParameterUnit::NormalizedValue => (ModulationUnit::Normalized, 1.0),
        _ => return None,
    };
    Some((parameter, unit, reach))
}

/// The parameter, and the values that a lane from bottom to top stands for.
pub(super) fn automation(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ValueMap)> {
    let (parameter, unit) = field(node, key)?;
    let map = match unit {
        ParameterUnit::Hertz => ValueMap::LogRange {
            min: 20.0,
            max: 20_000.0,
        },
        ParameterUnit::Decibels => ValueMap::LinearRange {
            min: -24.0,
            max: 24.0,
        },
        ParameterUnit::QualityFactor => ValueMap::LinearRange {
            min: 0.05,
            max: 32.0,
        },
        ParameterUnit::NormalizedValue => ValueMap::Unit,
        _ => return None,
    };
    Some((parameter, map))
}

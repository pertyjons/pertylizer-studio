//! How sources move the settings that the engine lists in one table.
use super::{automation::ValueMap, *};
use perty_engine::{
    ir::{ModulationUnit, ParameterId},
    node::{NodeKindId, ParameterUnit, driven},
};
use perty_project::{
    authoring::parameter_domains::{self, DialCurve, current_key},
    graph::GraphNode,
    mod_matrix::ModMatrixPosition,
    parameter_reference::ParameterSelector,
    values::BipolarAmount,
};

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

/// A setting by its key, and the position of its entry where it is in a list.
fn setting(
    node: &NodeDefinition,
    key: &str,
) -> Option<(&'static parameter_domains::ParameterDomain, usize)> {
    parameter_domains::named(kind(node)?.0, current_key(node, key))
}

pub(super) fn field(node: &NodeDefinition, key: &str) -> Option<(ParameterId, ParameterUnit)> {
    let key = match node {
        // Each row is a node of its own, which has the amount.
        NodeDefinition::ModMatrix(_) => setting(node, key)?.0.path.rsplit('/').next()?,
        _ => current_key(node, key),
    };
    let (_, parameter, unit) = fields(node).find(|(name, ..)| *name == key)?;
    Some((parameter, unit))
}

/// The row of a Mod Matrix that a parameter belongs to.
pub(super) fn row(
    node: &NodeDefinition,
    selector: &ParameterSelector,
) -> Option<ModMatrixPosition> {
    let (NodeDefinition::ModMatrix(_), ParameterSelector::Native(key)) = (node, selector) else {
        return None;
    };
    let (_, position) = setting(node, key.as_str())?;
    Some(ModMatrixPosition::new(u16::try_from(position).ok()?))
}

/// The amount of a row. One that was removed has none, so what reads it gets zero.
pub(super) fn amount(
    graph: &GraphDefinition,
    matrix: NodeId,
    row: ModMatrixPosition,
) -> perty_engine::controller::BipolarValue {
    let slot = graph.nodes.iter().find_map(|node| match &node.definition {
        NodeDefinition::ModMatrix(found) if node.id == matrix => found.slot(row),
        _ => None,
    });
    slot.map_or(BipolarAmount::ZERO, |slot| slot.amount)
        .as_bipolar()
}

/// The identity of the node that plays a row of a Mod Matrix.
pub(super) fn row_identity(
    ns: ProjectNamespace,
    matrix: NodeId,
    row: ModMatrixPosition,
) -> Result<DerivedNodeIdentity> {
    checked(DerivedNodeIdentity::new(DerivedNodeRole::ModulationRow {
        owner: checked(LogicalNodeIdentity::new(ns, matrix.as_u64()))?,
        row: row.as_u16(),
    }))
}

/// The nodes that play a project.
#[derive(Clone, Copy)]
pub(super) struct Players<'a> {
    ns: ProjectNamespace,
    pub(super) authored: &'a BTreeMap<NodeId, CoreNode>,
    derived: &'a BTreeMap<DerivedNodeIdentity, CoreNode>,
}

impl<'a> Players<'a> {
    pub(super) fn new(
        snapshot: &ProjectSnapshot,
        authored: &'a BTreeMap<NodeId, CoreNode>,
        derived: &'a BTreeMap<DerivedNodeIdentity, CoreNode>,
    ) -> Self {
        Self {
            ns: namespace(snapshot),
            authored,
            derived,
        }
    }

    /// The node that plays a setting of a module.
    pub(super) fn of(self, node: &GraphNode, selector: &ParameterSelector) -> Option<CoreNode> {
        self.at(node.id, row(&node.definition, selector))
    }

    /// The node that plays a module, or one row of a Mod Matrix.
    pub(super) fn at(self, node: NodeId, row: Option<ModMatrixPosition>) -> Option<CoreNode> {
        let player = match row {
            Some(row) => self.derived.get(&row_identity(self.ns, node, row).ok()?),
            None => self.authored.get(&node),
        };
        player.copied()
    }
}

/// The path of a setting that the engine calls `name`.
pub(super) fn path(node: &NodeDefinition, name: &str) -> Option<String> {
    let (setting, position) = setting(node, name)?;
    Some(setting.path_at(position))
}

/// Whether every source can move this setting while it plays.
#[must_use]
pub fn is_driven(node: &NodeDefinition, key: &str) -> bool {
    field(node, key).is_some()
}

/// The same for the setting at a path.
pub(super) fn is_driven_at(node: &NodeDefinition, path: &str) -> bool {
    let found = kind(node).and_then(|(module, _)| parameter_domains::at(module, path));
    found.is_some_and(|(setting, position)| is_driven(node, &setting.key_at(position)))
}

/// The values that the travel of the dial goes through.
fn travel(node: &NodeDefinition, key: &str) -> Option<ValueMap> {
    let (dial, _) = setting(node, key)?;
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

/// Native travel of a module lane, using the same map as playback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomationScale(ValueMap);

impl AutomationScale {
    pub fn for_parameter(
        node: &NodeDefinition,
        key: &str,
    ) -> Option<(Self, &'static parameter_domains::ParameterDomain)> {
        let (_, map) = automation(node, key)?;
        let (domain, _) = setting(node, key)?;
        let (lo, hi) = (map.map(0.), map.map(1.));
        (lo.is_finite() && hi.is_finite() && lo < hi && !matches!(map, ValueMap::Bool))
            .then_some((Self(map), domain))
    }

    pub fn native(self, value: perty_project::sampling::UnitValue) -> f32 {
        self.0.map(value.as_normalized().as_f32())
    }

    pub fn normalized(self, native: f64) -> Option<perty_project::sampling::UnitValue> {
        let (lo, hi) = (f64::from(self.0.map(0.)), f64::from(self.0.map(1.)));
        if !(lo..=hi).contains(&native) {
            return None;
        }
        let fraction = (native - lo) / (hi - lo);
        let unit = match self.0 {
            ValueMap::LogRange { .. } if lo > 0. => (native / lo).ln() / (hi / lo).ln(),
            ValueMap::SquareRange { .. } => fraction.sqrt(),
            ValueMap::LinearRange { .. } => fraction,
            _ => return None,
        };
        perty_project::sampling::UnitValue::try_from(unit as f32).ok()
    }
}

#[cfg(test)]
mod tests;

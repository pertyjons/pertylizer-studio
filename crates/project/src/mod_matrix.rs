//! Fixed modulation parameter roles and genuinely owned Control Script nodes.
//!
//! These are authoring data, not a qualified routing compiler. In particular,
//! Script text never resolves graph identity by a legacy module address.

#[path = "snapshot_storage/mod_matrix.rs"]
mod snapshot_backing;

use crate::choices::{MacroSource, ModMatrixGridSize};
use serde::{Deserialize, Serialize, de};
use thiserror::Error;

use crate::{
    document::DocumentWalk,
    identity::{GraphId, NodeId, ScriptStateId},
    identity_table::{EntityIdentity, EntityOwner},
    parameter_reference::ParameterSelector,
    schema::required_option,
    scripts::{ScriptDefinition, ScriptDomain},
    values::{BipolarAmount, ParameterKey, PortKey, ValueError},
};

/// Position of a predefined parent-node parameter role, never an entity ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[must_use]
pub struct ModMatrixPosition(u8);

impl ModMatrixPosition {
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    pub fn parameter_key(self, role: ModMatrixParameter) -> Result<ParameterKey, ValueError> {
        let suffix = match role {
            ModMatrixParameter::Source => "source",
            ModMatrixParameter::Destination => "dest",
            ModMatrixParameter::Amount => "amount",
            ModMatrixParameter::Enabled => "enabled",
        };
        ParameterKey::try_from(format!("slot_{}_{suffix}", self.0 + 1))
    }
}

impl TryFrom<u8> for ModMatrixPosition {
    type Error = ModMatrixDataError;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        if value >= 16 {
            return Err(ModMatrixDataError::Position);
        }
        Ok(Self(value))
    }
}
impl From<ModMatrixPosition> for u8 {
    fn from(value: ModMatrixPosition) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModMatrixParameter {
    Source,
    Destination,
    Amount,
    Enabled,
}

/// A native descriptor key or retained Script ID on an explicit ordinary DSP node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModulationParameter {
    pub node: NodeId,
    pub parameter: ParameterSelector,
}

/// Same layer meanings as Sound Core's explicit Script parameter reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModulationParameterLayer {
    Base,
    Automated,
    PreviousResolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModulationSource {
    Macro(#[serde(with = "macro_source")] MacroSource),
    Signal {
        node: NodeId,
        port: PortKey,
    },
    Parameter {
        address: ModulationParameter,
        layer: ModulationParameterLayer,
    },
}

mod macro_source {
    use super::MacroSource;
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(value: &MacroSource, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value.id())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<MacroSource, D::Error> {
        let value = String::deserialize(deserializer)?;
        MacroSource::from_id(&value).ok_or_else(|| de::Error::custom("unknown modulation macro"))
    }
}

/// A real globally allocated node owned by its ModMatrix, not an inline seed tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ControlScriptFields")]
#[must_use]
pub struct ControlScriptNode {
    id: NodeId,
    description: String,
    definition: ScriptDefinition,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlScriptFields {
    id: NodeId,
    description: String,
    definition: ScriptDefinition,
}
impl TryFrom<ControlScriptFields> for ControlScriptNode {
    type Error = ModMatrixDataError;
    fn try_from(value: ControlScriptFields) -> Result<Self, Self::Error> {
        Self::new(value.id, value.description, value.definition)
    }
}
impl ControlScriptNode {
    pub fn new(
        id: NodeId,
        description: String,
        definition: ScriptDefinition,
    ) -> Result<Self, ModMatrixDataError> {
        if definition.domain() != ScriptDomain::Control {
            return Err(ModMatrixDataError::ScriptDomain);
        }
        Ok(Self {
            id,
            description,
            definition,
        })
    }
    pub const fn id(&self) -> NodeId {
        self.id
    }
    pub fn description(&self) -> &str {
        &self.description
    }
    pub fn definition(&self) -> &ScriptDefinition {
        &self.definition
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModMatrixSlot {
    pub position: ModMatrixPosition,
    #[serde(deserialize_with = "required_option")]
    pub source: Option<ModulationSource>,
    #[serde(deserialize_with = "required_option")]
    pub destination: Option<ModulationParameter>,
    pub amount: BipolarAmount,
    pub enabled: bool,
    #[serde(deserialize_with = "required_option")]
    pub script: Option<ControlScriptNode>,
}

/// All sixteen roles are retained. Grid size controls presentation only.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[must_use]
pub struct ModMatrixDefinition {
    grid_size: ModMatrixGridSize,
    slots: [ModMatrixSlot; 16],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModMatrixFields {
    grid_size: ModMatrixGridSize,
    slots: Vec<ModMatrixSlot>,
}
impl<'de> Deserialize<'de> for ModMatrixDefinition {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = ModMatrixFields::deserialize(deserializer)?;
        Self::new(fields.grid_size, fields.slots).map_err(de::Error::custom)
    }
}
impl ModMatrixDefinition {
    pub fn new(
        grid_size: ModMatrixGridSize,
        slots: Vec<ModMatrixSlot>,
    ) -> Result<Self, ModMatrixDataError> {
        let mut slots: [ModMatrixSlot; 16] =
            slots.try_into().map_err(|_| ModMatrixDataError::Coverage)?;
        slots.sort_by_key(|slot| slot.position);
        if slots
            .windows(2)
            .any(|pair| pair[0].position == pair[1].position)
        {
            return Err(ModMatrixDataError::Coverage);
        }
        Ok(Self { grid_size, slots })
    }
    /// Sixteen enabled routes with neither source nor destination and no
    /// amount, as a newly added matrix has them.
    pub fn empty(grid_size: ModMatrixGridSize) -> Self {
        let mut position = 0;
        let slots = std::array::from_fn(|_| {
            let slot = ModMatrixSlot {
                position: ModMatrixPosition(position),
                source: None,
                destination: None,
                amount: BipolarAmount::ZERO,
                enabled: true,
                script: None,
            };
            position += 1;
            slot
        });
        Self { grid_size, slots }
    }
    pub const fn grid_size(&self) -> ModMatrixGridSize {
        self.grid_size
    }
    pub fn slots(&self) -> &[ModMatrixSlot; 16] {
        &self.slots
    }

    pub(crate) fn walk(&self, parent: NodeId, graph: GraphId, walk: &mut DocumentWalk) {
        self.walk_with_role(parent, graph, walk, DocumentWalk::dsp_node_reference);
    }
    pub(crate) fn walk_in_mod_grid(&self, parent: NodeId, graph: GraphId, walk: &mut DocumentWalk) {
        self.walk_with_role(parent, graph, walk, DocumentWalk::mod_grid_module_reference);
    }
    fn walk_with_role(
        &self,
        parent: NodeId,
        graph: GraphId,
        walk: &mut DocumentWalk,
        role: fn(&mut DocumentWalk, NodeId, &'static str),
    ) {
        let owner = EntityOwner::Entity(EntityIdentity::of(graph));
        let mut reference = |node, field| {
            walk.owned_reference(node, owner, field);
            role(walk, node, field);
        };
        for slot in &self.slots {
            match &slot.source {
                Some(ModulationSource::Signal { node, .. }) => {
                    reference(*node, "mod_matrix.source.signal")
                }
                Some(ModulationSource::Parameter { address, .. }) => {
                    reference(address.node, "mod_matrix.source.parameter")
                }
                Some(ModulationSource::Macro(_)) | None => {}
            }
            if let Some(destination) = &slot.destination {
                reference(destination.node, "mod_matrix.destination");
            }
        }
        for slot in &self.slots {
            if let Some(script) = &slot.script {
                walk.owned(script.id, parent);
                walk.owned(script.definition.state(), script.id);
                for target in script.definition.bindings().referenced_nodes() {
                    walk.reference(target, "mod_matrix.script.binding.target");
                }
            }
        }
    }

    pub(crate) fn for_each_script<E>(
        &self,
        visit: &mut impl FnMut(NodeId, &ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        for slot in &self.slots {
            if let Some(script) = &slot.script {
                visit(script.id, &script.definition)?;
            }
        }
        Ok(())
    }
    pub(crate) fn for_each_script_mut<E>(
        &mut self,
        visit: &mut impl FnMut(NodeId, &mut ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        for slot in &mut self.slots {
            if let Some(script) = &mut slot.script {
                visit(script.id, &mut script.definition)?;
            }
        }
        Ok(())
    }

    /// Exhaustive field classification; ordinary references and owned children
    /// use separate callbacks from the shared operation's one typed mapping.
    pub(crate) fn rewrite<E>(
        &self,
        mut reference: impl FnMut(NodeId) -> Result<NodeId, E>,
        mut node: impl FnMut(NodeId) -> Result<NodeId, E>,
        mut state: impl FnMut(ScriptStateId) -> Result<ScriptStateId, E>,
    ) -> Result<Self, E> {
        let Self { grid_size, slots } = self;
        let mut slots = slots.clone();
        for slot in &mut slots {
            let ModMatrixSlot {
                position: _,
                source,
                destination,
                amount: _,
                enabled: _,
                script,
            } = slot;
            match source {
                Some(ModulationSource::Signal { node, port: _ }) => *node = reference(*node)?,
                Some(ModulationSource::Parameter { address, layer: _ }) => {
                    let ModulationParameter { node, parameter: _ } = address;
                    *node = reference(*node)?;
                }
                Some(ModulationSource::Macro(_)) | None => {}
            }
            if let Some(ModulationParameter { node, parameter: _ }) = destination {
                *node = reference(*node)?;
            }
            if let Some(child) = script {
                let ControlScriptNode {
                    id,
                    description: _,
                    definition,
                } = child;
                *id = node(*id)?;
                *definition =
                    definition.with_copied_state(state(definition.state())?, &mut node)?;
            }
        }
        Ok(Self {
            grid_size: *grid_size,
            slots,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ModMatrixDataError {
    #[error("a ModMatrix position must be an integer from 0 through 15")]
    Position,
    #[error("a ModMatrix must contain every fixed position exactly once")]
    Coverage,
    #[error("a ModMatrix child must be a Control Script")]
    ScriptDomain,
}

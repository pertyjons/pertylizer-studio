//! The rows of a Mod Matrix and the Control Scripts that they own.
//!
//! These are authoring data, not a qualified routing compiler. In particular,
//! Script text never resolves graph identity by a legacy module address.

use perty_core::modulation::MacroSource;
use serde::{Deserialize, Serialize, de};
use thiserror::Error;

use crate::{
    document::DocumentWalk,
    identity::{GraphId, NodeId},
    identity_table::{EntityIdentity, EntityOwner},
    parameter_reference::ParameterSelector,
    schema::required_option,
    scripts::{ScriptDefinition, ScriptDomain},
    values::{BipolarAmount, PortKey},
};

/// How many rows a Mod Matrix can have.
pub const MAX_SLOTS: usize = 64;

/// The number of a row, from 0. A row keeps it for life and no later row gets it, so what
/// moves the amount of one row never moves another.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
#[must_use]
pub struct ModMatrixPosition(u16);

impl ModMatrixPosition {
    pub const fn new(position: u16) -> Self {
        Self(position)
    }
    #[must_use]
    pub const fn as_u16(self) -> u16 {
        self.0
    }
    #[must_use]
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
    fn after(self) -> Self {
        Self(self.0.saturating_add(1))
    }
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

impl ModMatrixSlot {
    /// A row as it is before anything is chosen.
    pub fn empty(position: ModMatrixPosition) -> Self {
        Self {
            position,
            source: None,
            destination: None,
            amount: BipolarAmount::ZERO,
            enabled: true,
            script: None,
        }
    }
    fn is_empty(&self) -> bool {
        *self == Self::empty(self.position)
    }
}

/// The rows in use, in the order of their numbers.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[must_use]
pub struct ModMatrixDefinition {
    slots: Vec<ModMatrixSlot>,
    /// The number of the next row.
    next_slot: ModMatrixPosition,
}
/// How many rows a card showed before rows could be added.
#[derive(Deserialize)]
enum OldGridSize {
    Grid1x1,
    Grid2x2,
    Grid3x3,
    Grid4x4,
}
/// A project from before rows could be added has `grid_size`, all sixteen rows and no
/// `next_slot`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModMatrixFields {
    #[serde(default, deserialize_with = "present")]
    grid_size: Option<OldGridSize>,
    slots: Vec<ModMatrixSlot>,
    #[serde(default, deserialize_with = "present")]
    next_slot: Option<ModMatrixPosition>,
}
/// A field that may be left out, but not null.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}
impl<'de> Deserialize<'de> for ModMatrixDefinition {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = ModMatrixFields::deserialize(deserializer)?;
        match (fields.grid_size, fields.next_slot) {
            (Some(_), None) => {
                let mut rows: Vec<_> = (fields.slots.iter())
                    .map(|slot| slot.position.index())
                    .collect();
                rows.sort_unstable();
                if rows.into_iter().eq(0..16) {
                    Self::new(fields.slots)
                } else {
                    Err(ModMatrixDataError::OldRows)
                }
            }
            (None, Some(_)) if fields.slots.iter().any(ModMatrixSlot::is_empty) => {
                Err(ModMatrixDataError::Empty)
            }
            (None, Some(next)) => Self::numbered(fields.slots, next),
            _ => Err(ModMatrixDataError::NextSlot),
        }
        .map_err(de::Error::custom)
    }
}
impl ModMatrixDefinition {
    /// Rows without a source, a destination, a script and an amount are left out.
    pub fn new(slots: Vec<ModMatrixSlot>) -> Result<Self, ModMatrixDataError> {
        let used = slots.iter().filter(|slot| !slot.is_empty());
        let last = used.map(|slot| slot.position).max();
        let next = last.map_or_else(ModMatrixPosition::default, ModMatrixPosition::after);
        Self::numbered(slots, next)
    }
    fn numbered(
        mut slots: Vec<ModMatrixSlot>,
        next_slot: ModMatrixPosition,
    ) -> Result<Self, ModMatrixDataError> {
        slots.sort_by_key(|slot| slot.position);
        if (slots.windows(2)).any(|pair| pair[0].position == pair[1].position) {
            return Err(ModMatrixDataError::Repeated);
        }
        slots.retain(|slot| !slot.is_empty());
        if slots.len() > MAX_SLOTS {
            return Err(ModMatrixDataError::TooMany);
        }
        if (slots.last()).is_some_and(|last| last.position >= next_slot) {
            return Err(ModMatrixDataError::NextSlot);
        }
        Ok(Self { slots, next_slot })
    }
    /// The same matrix with other rows. A new one cannot have the number of one that is gone.
    pub fn with_slots(&self, slots: Vec<ModMatrixSlot>) -> Result<Self, ModMatrixDataError> {
        let next = Self::new(slots)?;
        let gone = |row| row < self.next_slot && self.slot(row).is_none();
        if next.slots.iter().any(|slot| gone(slot.position)) {
            return Err(ModMatrixDataError::NextSlot);
        }
        let next_slot = next.next_slot.max(self.next_slot);
        Ok(Self { next_slot, ..next })
    }
    #[must_use]
    pub fn slots(&self) -> &[ModMatrixSlot] {
        &self.slots
    }
    #[must_use]
    pub fn slot(&self, position: ModMatrixPosition) -> Option<&ModMatrixSlot> {
        self.slots.iter().find(|slot| slot.position == position)
    }
    pub(crate) fn script(&self, id: NodeId) -> Option<&ScriptDefinition> {
        let mut scripts = self.slots.iter().filter_map(|slot| slot.script.as_ref());
        scripts
            .find(|script| script.id == id)
            .map(|script| &script.definition)
    }
    pub(crate) fn script_mut(&mut self, id: NodeId) -> Option<&mut ScriptDefinition> {
        let mut scripts = self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.script.as_mut());
        scripts
            .find(|script| script.id == id)
            .map(|script| &mut script.definition)
    }
    /// The row that a new route gets, or none when the matrix is full.
    #[must_use]
    pub fn free_slot(&self) -> Option<ModMatrixPosition> {
        let free = self.slots.len() < MAX_SLOTS && self.next_slot.after() > self.next_slot;
        free.then_some(self.next_slot)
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ModMatrixDataError {
    #[error("a Mod Matrix has two rows with the same number")]
    Repeated,
    #[error("a saved row of a Mod Matrix must have something in it")]
    Empty,
    #[error("a Mod Matrix with a grid size must have the rows 0 to 15")]
    OldRows,
    #[error("a Mod Matrix can have {MAX_SLOTS} rows")]
    TooMany,
    #[error("the next row of a Mod Matrix must have a number of its own")]
    NextSlot,
    #[error("a ModMatrix child must be a Control Script")]
    ScriptDomain,
}

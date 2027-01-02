//! Native parameter discovery and single-field edits on the current document.
pub mod grid;
use super::{operations::ProjectOperation, parameter_domains};
use crate::{
    document::{ProjectCandidate, ProjectDocument},
    graph::NodeDefinition,
    identity::{GraphId, NodeId},
    mod_matrix::{ModMatrixDataError, ModMatrixDefinition, ModMatrixPosition, ModMatrixSlot},
    script_parameters::{ScriptKnobValue, ScriptStoredValue},
    scripts::{ScriptDefinition, ScriptDomain, ScriptParameterId},
    values::ParameterKey,
};
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FieldError {
    #[error("Invalid Note Grid field or cyclic dependency")]
    NoteGrid,
    #[error(transparent)]
    Preset(#[from] super::presentation::PresetError),
    #[error(transparent)]
    Grid(#[from] crate::mod_grid::ModGridDataError),
    #[error(transparent)]
    Matrix(#[from] ModMatrixDataError),
    #[error("unknown native parameter or node")]
    Unknown,
    #[error("parameter encoding is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("script parameter is unavailable: {0}")]
    Script(String),
    #[error("script parameter value is outside its active declaration")]
    Range,
    #[error(transparent)]
    State(#[from] crate::script_parameters::ScriptParameterStateError),
}

#[derive(Clone, Copy)]
pub enum ParameterOwner<'a> {
    Native(&'a NodeDefinition),
    Script {
        definition: &'a ScriptDefinition,
        hosted: bool,
    },
}

pub fn nodes(
    document: &ProjectDocument,
) -> impl Iterator<Item = (GraphId, NodeId, ParameterOwner<'_>)> {
    modules(document.data()).flat_map(|(graph, id, definition)| {
        let owner = match definition {
            NodeDefinition::Script(definition) => ParameterOwner::Script {
                definition,
                hosted: false,
            },
            node => ParameterOwner::Native(node),
        };
        let slots: &[_] = match definition {
            NodeDefinition::ModMatrix(matrix) => matrix.slots(),
            _ => &[],
        };
        std::iter::once((graph, id, owner)).chain(slots.iter().filter_map(move |slot| {
            let script = slot.script.as_ref()?;
            Some((
                graph,
                script.id(),
                ParameterOwner::Script {
                    definition: script.definition(),
                    hosted: true,
                },
            ))
        }))
    })
}

pub(super) fn script_owner(data: &ProjectCandidate, target: NodeId) -> Option<NodeId> {
    modules(data).find_map(|(_, id, def)| match def {
        NodeDefinition::Script(_) if id == target => Some(id),
        NodeDefinition::ModMatrix(m)
            if m.slots()
                .iter()
                .any(|s| s.script.as_ref().is_some_and(|s| s.id() == target)) =>
        {
            Some(id)
        }
        _ => None,
    })
}

fn modules(data: &ProjectCandidate) -> impl Iterator<Item = (GraphId, NodeId, &NodeDefinition)> {
    let patches = data.dsp_patch_graphs().flat_map(|graph| {
        graph
            .nodes
            .iter()
            .map(move |node| (graph.id, node.id, &node.definition))
    });
    let chains = data.dsp_effect_chains().flat_map(|(chain, _)| {
        chain
            .nodes()
            .map(move |node| (chain.id, node.id, &node.definition))
    });
    let grid = data.mod_grids.iter().flat_map(|grid| {
        grid.module_definitions()
            .map(|(id, def)| (grid.data().id, id, def))
    });
    patches.chain(chains).chain(grid)
}

// Work on the native codec's shortest decimal spelling. Going through f64 for
// untouched siblings would widen f32 values across strict decimal endpoints.
fn encoded_node(node: &impl serde::Serialize) -> Result<(String, Box<RawValue>), FieldError> {
    let encoded = serde_json::to_string(node)?;
    let fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(&encoded)?;
    fields.into_iter().next().ok_or(FieldError::Unknown)
}

fn replace(raw: &RawValue, keys: &[&str], value: &RawValue) -> Result<Box<RawValue>, FieldError> {
    let Some((key, next)) = keys.split_first() else {
        return Ok(value.to_owned());
    };
    if raw.get().starts_with('[') {
        let mut array: Vec<Box<RawValue>> = serde_json::from_str(raw.get())?;
        let index = key.parse::<usize>().map_err(|_| FieldError::Unknown)?;
        let child = array.get_mut(index).ok_or(FieldError::Unknown)?;
        *child = replace(child, next, value)?;
        Ok(serde_json::value::to_raw_value(&array)?)
    } else {
        let mut object: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw.get())?;
        let child = object.get_mut(*key).ok_or(FieldError::Unknown)?;
        *child = replace(child, next, value)?;
        Ok(serde_json::value::to_raw_value(&object)?)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldChange {
    path: String,
    encoded: String,
}
impl FieldChange {
    pub fn new(path: &str, encoded: &str) -> Result<Self, FieldError> {
        serde_json::from_str::<&RawValue>(encoded)?;
        Ok(Self {
            path: path.into(),
            encoded: encoded.into(),
        })
    }
    pub fn apply(&self, node: &mut NodeDefinition) -> Result<(), FieldError> {
        let (variant, config) = encoded_node(node)?;
        let (domain, position) =
            parameter_domains::at(&variant, &self.path).ok_or(FieldError::Unknown)?;
        if let NodeDefinition::ModMatrix(matrix) = node {
            **matrix = self.route(matrix, domain, position)?;
            return Ok(());
        }
        let keys: Vec<_> = self.path.trim_start_matches('/').split('/').collect();
        *node = self.decode(variant, &config, &keys)?;
        Ok(())
    }

    /// A Mod Matrix with one field of one row changed. A row begins with its first value.
    fn route(
        &self,
        matrix: &ModMatrixDefinition,
        domain: &parameter_domains::ParameterDomain,
        position: usize,
    ) -> Result<ModMatrixDefinition, FieldError> {
        let number = u16::try_from(position).map_err(|_| FieldError::Unknown)?;
        let position = ModMatrixPosition::new(number);
        let role = domain.path.rsplit('/').next().ok_or(FieldError::Unknown)?;
        let slot = matrix.slot(position).cloned();
        let slot = slot.unwrap_or_else(|| ModMatrixSlot::empty(position));
        let encoded = serde_json::value::to_raw_value(&slot)?;
        let changed = replace(&encoded, &[role], serde_json::from_str(&self.encoded)?)?;
        let mut slots = matrix.slots().to_vec();
        slots.retain(|slot| slot.position != position);
        slots.push(serde_json::from_str(changed.get())?);
        Ok(matrix.with_slots(slots)?)
    }

    fn decode<T: serde::de::DeserializeOwned>(
        &self,
        variant: String,
        config: &RawValue,
        keys: &[&str],
    ) -> Result<T, FieldError> {
        let replacement = replace(config, keys, serde_json::from_str(&self.encoded)?)?;
        let wrapped = serde_json::to_string(&BTreeMap::from([(variant, replacement)]))?;
        Ok(serde_json::from_str(&wrapped)?)
    }
}

/// Checked scalar ranges and labels indexed by persistent script parameter ID.
pub fn declarations(
    script: &ScriptDefinition,
) -> Result<Vec<(ScriptParameterId, perty_script::ScriptParamDecl)>, FieldError> {
    let control = script.domain() == ScriptDomain::Control;
    let (program, diagnostics) = perty_script::compile(
        script.source().as_str(),
        &perty_script::CompileOptions {
            control_ports: control,
            audio_rate: !control,
            ..Default::default()
        },
    );
    program
        .ok_or_else(|| FieldError::Script(format!("{diagnostics:?}")))?
        .params
        .into_iter()
        .map(|param| {
            if !param.min.is_finite()
                || !param.max.is_finite()
                || !param.default.is_finite()
                || !(param.min..=param.max).contains(&param.default)
            {
                return Err(FieldError::Script(format!(
                    "invalid range or default for {}",
                    param.name()
                )));
            }
            let name = ParameterKey::try_from(param.name().to_owned())
                .map_err(|e| FieldError::Script(e.to_string()))?;
            let id = script
                .parameters()
                .get(&name)
                .ok_or_else(|| FieldError::Script(format!("unreserved declaration {name:?}")))?;
            Ok((id, param))
        })
        .collect()
}

/// What a node holds for a setting: one value, or one for each entry of its list. A Mod
/// Matrix also has the row that a new route gets.
fn values(
    node: &NodeDefinition,
    object: &Value,
    domain: &parameter_domains::ParameterDomain,
) -> Result<Vec<(usize, Value)>, FieldError> {
    if let NodeDefinition::ModMatrix(matrix) = node {
        let free = matrix.free_slot().map(ModMatrixSlot::empty);
        return (matrix.slots().iter().chain(&free))
            .map(|slot| Ok((slot.position.index(), slot_value(slot, domain)?)))
            .collect();
    }
    (0..domain.entries())
        .map(|position| {
            let value = object.pointer(&domain.path_at(position));
            Ok((position, value.cloned().ok_or(FieldError::Unknown)?))
        })
        .collect()
}

/// What a row of a Mod Matrix holds for a setting.
fn slot_value(
    slot: &ModMatrixSlot,
    domain: &parameter_domains::ParameterDomain,
) -> Result<Value, FieldError> {
    let role = domain.path.trim_start_matches("/slots/*");
    // Through text, which keeps the digits of a binary32 number.
    let slot: Value = serde_json::from_str(&serde_json::to_string(slot)?)?;
    slot.pointer(role).cloned().ok_or(FieldError::Unknown)
}

/// The settings that a lane, a route or a script can point at, with the position of each entry
/// of a list: only the segments that an MSEG plays and the rows that a Mod Matrix has.
pub fn settings(
    node: &NodeDefinition,
) -> Result<Vec<(&'static parameter_domains::ParameterDomain, usize)>, FieldError> {
    let (variant, _) = encoded_node(node)?;
    let mut settings = Vec::new();
    for domain in parameter_domains::fields(&variant) {
        let positions: Vec<usize> = match node {
            NodeDefinition::ModMatrix(matrix) => {
                let slots = matrix.slots().iter();
                slots.map(|slot| slot.position.index()).collect()
            }
            NodeDefinition::Mseg(mseg) if domain.in_list() => {
                (0..usize::from(mseg.active_count().as_u8())).collect()
            }
            _ => (0..domain.entries()).collect(),
        };
        settings.extend(positions.into_iter().map(|position| (domain, position)));
    }
    Ok(settings)
}

fn native_descriptor(
    domain: &parameter_domains::ParameterDomain,
    position: usize,
    value: &Value,
) -> Result<Value, FieldError> {
    let mut descriptor = serde_json::to_value(domain)?;
    descriptor["path"] = domain.path_at(position).into();
    descriptor["choices"] = serde_json::to_value(domain.choices()?)?;
    descriptor["native_value"] = value.clone();
    descriptor["default_value"] = domain
        .default_at(position)
        .map_or(Ok(Value::Null), serde_json::from_str)?;
    if value.is_number() {
        descriptor["display_value"] = if domain.is_integer() {
            value.clone()
        } else {
            let native = serde_json::from_value::<f32>(value.clone())?;
            serde_json::from_str(&domain.display_text(native))?
        };
    }
    Ok(descriptor)
}

impl ParameterOwner<'_> {
    pub fn variant(self) -> Result<String, FieldError> {
        Ok(match self {
            Self::Native(node) => encoded_node(node)?.0,
            Self::Script { .. } => "script".into(),
        })
    }
    /// One of the `descriptors`. A row that a Mod Matrix no longer has reads as an empty one,
    /// so the edit that removed it can be read back.
    pub fn descriptor(self, path: &str) -> Result<Option<Value>, FieldError> {
        let found = self.descriptors()?.into_iter().find(|d| d["path"] == path);
        if let (None, Self::Native(NodeDefinition::ModMatrix(_))) = (&found, self)
            && let Some((domain, position)) = parameter_domains::at(&self.variant()?, path)
            && let Ok(number) = u16::try_from(position)
        {
            let slot = ModMatrixSlot::empty(ModMatrixPosition::new(number));
            let value = slot_value(&slot, domain)?;
            return Ok(Some(native_descriptor(domain, position, &value)?));
        }
        Ok(found)
    }
    pub fn descriptors(self) -> Result<Vec<Value>, FieldError> {
        match self {
            Self::Native(node) => {
                let (variant, encoded) = encoded_node(node)?;
                let object: Value = serde_json::from_str(encoded.get())?;
                let mut fields = Vec::new();
                for domain in parameter_domains::fields(&variant) {
                    for (position, value) in values(node, &object, domain)? {
                        fields.push(native_descriptor(domain, position, &value)?);
                    }
                }
                Ok(fields)
            }
            Self::Script { definition, hosted } => declarations(definition)?
                .into_iter()
                .map(|(id, param)| {
                    let stored = definition.parameter_state().value(id);
                    script_descriptor(id, &param, stored, hosted)
                })
                .collect(),
        }
    }

    pub fn operation(
        self,
        node: NodeId,
        path: &str,
        encoded: &str,
    ) -> Result<ProjectOperation, FieldError> {
        match self {
            Self::Native(definition) => {
                let (variant, _) = encoded_node(definition)?;
                parameter_domains::field(&variant, path).ok_or(FieldError::Unknown)?;
                Ok(ProjectOperation::SetParameterField {
                    node,
                    change: FieldChange::new(path, encoded)?,
                })
            }
            Self::Script { definition, .. } => {
                let id = path
                    .strip_prefix("/parameters/")
                    .ok_or(FieldError::Unknown)?
                    .to_owned()
                    .try_into()
                    .map_err(|_| FieldError::Unknown)?;
                let (_, param) = declarations(definition)?
                    .into_iter()
                    .find(|(key, _)| *key == id)
                    .ok_or(FieldError::Unknown)?;
                let token: &RawValue = serde_json::from_str(encoded)?;
                let compare = |bound: f32| {
                    crate::native::decimal::compare_integer(
                        token.get(),
                        bound.to_string().as_bytes(),
                    )
                    .map_err(|_| FieldError::Range)
                };
                if compare(param.min)?.is_lt() || compare(param.max)?.is_gt() {
                    return Err(FieldError::Range);
                }
                Ok(ProjectOperation::SetDeclaredScriptParameter {
                    node,
                    parameter: id,
                    value: serde_json::from_str(encoded)?,
                })
            }
        }
    }
}

fn script_descriptor(
    id: ScriptParameterId,
    param: &perty_script::ScriptParamDecl,
    stored: Option<ScriptKnobValue>,
    hosted: bool,
) -> Result<Value, FieldError> {
    let value = stored.map_or(param.default, ScriptKnobValue::as_f32);
    let in_range = (param.min..=param.max).contains(&value);
    // Keep the codec's shortest f32 spelling in defaults, readback and bounds.
    let number = |value: f32| serde_json::from_str::<Value>(&serde_json::to_string(&value)?);
    let percent = param.unit == perty_script::ParameterUnit::Percent;
    let unit = param.unit.suffix().trim();
    let display = |value: f32| {
        if percent {
            serde_json::from_str::<Value>(&parameter_domains::display_percent(value))
        } else {
            number(value)
        }
    };
    Ok(json!({
        "variant": "script",
        "hosted": hosted,
        "path": format!("/parameters/{}", id.as_u16()),
        "name": param.name(),
        "label": param.label,
        "description": param.tooltip,
        "display_unit": unit,
        "native_unit": if percent { "ratio" } else { unit },
        "native_minimum": number(param.min)?,
        "native_maximum": number(param.max)?,
        "minimum": display(param.min)?,
        "maximum": display(param.max)?,
        "default_value": number(param.default)?,
        "stored_value": stored.map(|v|number(v.as_f32())).transpose()?,
        "native_value": number(value)?,
        "display_value": display(value)?,
        "playback_diagnostic": (!in_range).then_some("Stored value lies outside the active declaration")
    }))
}

pub(super) fn change_script(
    definition: &mut ScriptDefinition,
    parameter: ScriptParameterId,
    value: ScriptKnobValue,
) -> Result<(), FieldError> {
    let (_, active) = declarations(definition)?
        .into_iter()
        .find(|(id, _)| *id == parameter)
        .ok_or(FieldError::Unknown)?;
    if !(active.min..=active.max).contains(&value.as_f32()) {
        return Err(FieldError::Range);
    }
    let mut values = definition.parameter_state().values().to_vec();
    values.retain(|row| row.id != parameter);
    values.push(ScriptStoredValue {
        id: parameter,
        value,
    });
    *definition = definition.with_values(values)?;
    Ok(())
}

#[cfg(test)]
mod tests;

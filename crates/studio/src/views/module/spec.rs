//! Studio projection of the V2 register. Type metadata can be used without
//! binding controls. Instance fields always come from the current snapshot.
mod ports;
use super::{
    editor,
    field::{self, Field},
};
use crate::{document::Error, views::module_frame::Chrome};
use perty_project::{
    authoring::{
        parameter_fields::ParameterOwner,
        presentation::{self, ModulePresentation, PortDirection},
    },
    graph::{GraphNode, NodeDefinition},
    identity::NodeId,
    mod_matrix::{ModMatrixDefinition, ModMatrixPosition},
    scripts::{ScriptDefinition, ScriptParameterId},
};
pub(super) use ports::PortSpec;

#[derive(Clone)]
pub(crate) struct ModuleType {
    variant: String,
    pub info: Option<&'static ModulePresentation>,
    pub(in crate::views) ports: Vec<PortSpec>,
}

impl ModuleType {
    pub fn of(definition: &NodeDefinition) -> Result<Self, Error> {
        let mut kind = Self::lookup(owner(definition).variant()?);
        if matches!(definition, NodeDefinition::Script(_)) {
            let ports = presentation::node_ports(definition)?;
            kind.ports = ports.iter().map(PortSpec::from).collect();
        }
        Ok(kind)
    }

    pub(in crate::views) fn lookup(variant: String) -> Self {
        Self {
            info: presentation::module(&variant),
            ports: presentation::ports(&variant)
                .iter()
                .map(PortSpec::from)
                .collect(),
            variant,
        }
    }

    pub(crate) fn name(&self) -> &str {
        self.info.map_or(self.variant(), |info| info.name)
    }

    pub fn variant(&self) -> &str {
        &self.variant
    }

    pub(in crate::views) fn chrome(
        &self,
        icons: &crate::icons::Icons,
        title: &str,
        notice: Option<&str>,
    ) -> Chrome {
        let category = self.info.map(|m| m.category);
        let mut status = category.map_or("Module", |c| c.name()).to_owned();
        if let Some(text) = notice {
            status.push_str(" • ");
            status.push_str(text);
        }
        Chrome {
            title: title.to_owned(),
            icon: icons.module(self.variant()),
            category,
            about: self.info.map_or_else(
                || self.variant.clone(),
                |m| format!("{} — {}", m.name, m.description),
            ),
            status,
        }
    }

    pub(super) fn outputs(&self) -> impl Iterator<Item = &PortSpec> {
        self.ports
            .iter()
            .filter(|p| p.direction == PortDirection::Output)
    }
}

/// What a Script declares to modulate, with the names it gives its parameters.
/// A Script that does not compile declares nothing.
pub(super) fn script_parameters(
    script: &ScriptDefinition,
) -> impl Iterator<Item = (ScriptParameterId, String)> {
    script_fields(script).map(|(id, label, _)| (id, label))
}

pub(super) fn script_fields(
    script: &ScriptDefinition,
) -> impl Iterator<Item = (ScriptParameterId, String, perty_script::ScriptParamDecl)> {
    perty_project::authoring::parameter_fields::declarations(script)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, param)| {
            let label = param
                .label
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| param.name().to_owned());
            (id, label, param)
        })
}

fn owner(definition: &NodeDefinition) -> ParameterOwner<'_> {
    match definition {
        NodeDefinition::Script(definition) => ParameterOwner::Script {
            definition,
            hosted: false,
        },
        other => ParameterOwner::Native(other),
    }
}

/// A hosted Script keeps its own node identity. Slot numbers only qualify labels and UI keys.
pub(super) struct Parameters {
    pub node: NodeId,
    pub slot: Option<ModMatrixPosition>,
    pub fields: Result<Vec<Field>, Error>,
}

impl Parameters {
    pub fn prefix(&self) -> String {
        self.slot
            .map_or_else(String::new, |slot| format!("slot-{}/", slot.as_u16() + 1))
    }

    pub fn read(node: NodeId, source: ParameterOwner<'_>) -> Self {
        Self {
            node,
            slot: None,
            fields: field::read(source),
        }
    }
}

pub(crate) struct ModuleSpec<'a> {
    pub kind: ModuleType,
    pub(super) groups: Vec<Parameters>,
    pub(super) editors: Vec<editor::Registered>,
    pub(super) extension: Extension<'a>,
}

pub(super) enum Extension<'a> {
    Standard,
    Script,
    Matrix(&'a ModMatrixDefinition),
    Cycle,
}

impl<'a> ModuleSpec<'a> {
    pub fn read(node: &'a GraphNode) -> Result<Self, Error> {
        Self::dsp(node.id, &node.definition)
    }

    pub fn grid(
        id: NodeId,
        source: perty_project::authoring::parameter_fields::grid::GridSource<'a>,
    ) -> Result<Self, Error> {
        use perty_project::{
            authoring::parameter_fields::grid::GridSource, mod_grid::ModGridConfig,
        };
        let group = Parameters {
            node: id,
            slot: None,
            fields: field::grid::read(source),
        };
        if let GridSource::Mod(ModGridConfig::Module { definition, .. }) = source {
            let mut spec = Self::dsp(id, definition)?;
            if matches!(definition.as_ref(), NodeDefinition::Script(_)) {
                spec.kind.ports = ports::grid(source);
            } else if matches!(definition.as_ref(), NodeDefinition::Mixer(_)) {
                for port in &mut spec.kind.ports {
                    port.signal = crate::views::ports::Signal::Control;
                    port.domain = "control";
                    if port.key == "out" {
                        port.name = "Control output";
                        port.description = "The mix of all control channels.";
                    }
                }
            }
            let root = spec
                .groups
                .first_mut()
                .ok_or("Missing hosted module parameters")?;
            if let Ok(fields) = &mut root.fields {
                let next = fields
                    .iter()
                    .map(|field| field.place.group)
                    .max()
                    .map_or(0, |group| group + 1);
                for mut field in group.fields? {
                    field.place.group = next;
                    fields.push(field);
                }
            } else {
                // A failed Script declaration must not hide the wrapper's seed.
                spec.groups.push(group);
            }
            return Ok(spec);
        }
        let info = source.info()?;
        let namespace = match source {
            GridSource::Note(_) => "note",
            GridSource::Mod(_) => "mod",
        };
        let variant = format!("{namespace}/{}", info.variant);
        let editors = editor::grid::registered(group.fields.as_deref().unwrap_or_default());
        Ok(Self {
            kind: ModuleType {
                variant,
                info: Some(info),
                ports: ports::grid(source),
            },
            groups: vec![group],
            editors,
            extension: Extension::Standard,
        })
    }

    fn dsp(id: NodeId, definition: &'a NodeDefinition) -> Result<Self, Error> {
        let kind = ModuleType::of(definition)?;
        let mut groups = vec![Parameters::read(id, owner(definition))];
        let extension = match definition {
            NodeDefinition::Script(_) => Extension::Script,
            NodeDefinition::Lfo(_) => Extension::Cycle,
            NodeDefinition::ModMatrix(matrix) => {
                for slot in matrix.slots() {
                    if let Some(script) = &slot.script {
                        let mut params = Parameters::read(
                            script.id(),
                            ParameterOwner::Script {
                                definition: script.definition(),
                                hosted: true,
                            },
                        );
                        params.slot = Some(slot.position);
                        groups.push(params);
                    }
                }
                Extension::Matrix(matrix)
            }
            _ => Extension::Standard,
        };
        let editors = editor::registered(kind.variant());
        Ok(Self {
            kind,
            groups,
            editors,
            extension,
        })
    }
}

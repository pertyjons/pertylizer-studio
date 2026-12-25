//! Studio projection of the V2 register. Type metadata can be used without
//! binding controls. Instance fields always come from the current snapshot.
mod ports;
use super::{
    editor,
    field::{self, Field, Kind},
};
use crate::{document::Error, views::module_frame::Chrome};
use perty_project::{
    authoring::{
        parameter_domains,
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
        Ok(Self::lookup(owner(definition).variant()?))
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

    /// The scalar controls addressable by both Script bindings and matrix routes.
    /// Each editor adds its own virtual targets and execution checks.
    pub(super) fn continuous(&self) -> Result<Vec<Continuous>, Error> {
        let mut fields = Vec::new();
        for domain in parameter_domains::fields(&self.variant) {
            let key = domain.path.trim_start_matches('/');
            if key.contains('/') || !matches!(field::kind(domain)?, Kind::Dial(_)) {
                continue;
            }
            let placed = self.info.and_then(|m| m.field(domain.path));
            fields.push(Continuous {
                key,
                label: placed
                    .as_ref()
                    .map_or_else(|| field::caption(key), |p| p.text.label.to_owned()),
                help: placed.map(|p| p.text.description),
            });
        }
        Ok(fields)
    }
}

/// What a Script declares to modulate, with the names it gives its parameters.
/// A Script that does not compile declares nothing.
pub(super) fn script_parameters(
    script: &ScriptDefinition,
) -> Result<Vec<(ScriptParameterId, String)>, Error> {
    let owner = ParameterOwner::Script {
        definition: script,
        hosted: false,
    };
    let mut parameters = Vec::new();
    for descriptor in owner.descriptors().unwrap_or_default() {
        let label = (descriptor["label"].as_str())
            .filter(|label| !label.trim().is_empty())
            .or_else(|| descriptor["name"].as_str());
        let id = (descriptor["path"].as_str()).and_then(|path| path.strip_prefix("/parameters/"));
        if let (Some(id), Some(label)) = (id, label) {
            parameters.push((id.to_owned().try_into()?, label.to_owned()));
        }
    }
    Ok(parameters)
}

pub(super) struct Continuous {
    pub key: &'static str,
    pub label: String,
    pub help: Option<&'static str>,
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
            .map_or_else(String::new, |slot| format!("slot-{}/", slot.as_u8() + 1))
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

//! Checked authored Script bindings in root and child Script definitions.
//!
//! Lexical selectors never resolve project identity. Targets are explicit and
//! graph-local; port/range/layout execution admission belongs to the compiler.

use perty_script::{compile::SourceInput, lexer::TokenKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    document::ProjectDocument,
    graph::{GraphDefinition, NodeDefinition},
    identity::{GraphId, NodeId},
    mod_matrix::ModulationParameterLayer,
    script_parameters::ScriptKnobValue,
    scripts::{ScriptDefinition, ScriptParameterId},
    values::{ParameterKey, PortKey, ValueError},
};

/// Lexical instance suffix, including zero as accepted by the existing parser.
/// This is not a node ordinal, display position or persistent identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ScriptModuleInstance(u32);
impl ScriptModuleInstance {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "SelectorFields")]
#[must_use]
pub struct ScriptModuleSelector {
    module: ParameterKey,
    instance: ScriptModuleInstance,
    member: ParameterKey,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectorFields {
    module: ParameterKey,
    instance: ScriptModuleInstance,
    member: ParameterKey,
}
impl TryFrom<SelectorFields> for ScriptModuleSelector {
    type Error = ScriptBindingError;
    fn try_from(value: SelectorFields) -> Result<Self, Self::Error> {
        Self::new(value.module, value.instance, value.member)
    }
}
impl ScriptModuleSelector {
    pub fn new(
        module: ParameterKey,
        instance: ScriptModuleInstance,
        member: ParameterKey,
    ) -> Result<Self, ScriptBindingError> {
        let (tokens, diagnostics) = perty_script::lexer::lex(module.as_str());
        if !diagnostics.is_empty()
            || !matches!(tokens.as_slice(), [token, end]
                if matches!(&token.kind, TokenKind::Ident(name) if name == module.as_str())
                && matches!(end.kind, TokenKind::Eof))
        {
            return Err(ScriptBindingError::ModuleName { module });
        }
        // Members deliberately permit parser keywords such as `out` and `state`.
        Ok(Self {
            module,
            instance,
            member,
        })
    }
    pub fn module(&self) -> &ParameterKey {
        &self.module
    }
    pub const fn instance(&self) -> ScriptModuleInstance {
        self.instance
    }
    pub fn member(&self) -> &ParameterKey {
        &self.member
    }
    fn from_input(input: &SourceInput) -> Result<Option<Self>, ScriptBindingError> {
        match input {
            SourceInput::Module {
                module,
                instance,
                member,
            } => Self::new(
                ParameterKey::try_from(module.clone())?,
                ScriptModuleInstance::new(*instance),
                ParameterKey::try_from(member.clone())?,
            )
            .map(Some),
            SourceInput::Macro(_)
            | SourceInput::Context(_)
            | SourceInput::AudioIn(_)
            | SourceInput::NoteField(_)
            | SourceInput::NoteInput(_)
            | SourceInput::ControlIn(_)
            | SourceInput::LocalParam(_) => Ok(None),
        }
    }
}

/// Finite unitless source constant, preserving signed zero exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ScriptBindingConstant(ScriptKnobValue);
impl ScriptBindingConstant {
    pub const ZERO: Self = Self(ScriptKnobValue::ZERO);
    pub const fn as_f32(self) -> f32 {
        self.0.as_f32()
    }
}
impl TryFrom<f32> for ScriptBindingConstant {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        ScriptKnobValue::try_from(value).map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptParameterRepresentation {
    Physical,
    NormalizedDescriptor,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptAudioLayout {
    Mono,
    Stereo,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptAudioChannel {
    Mono,
    Left,
    Right,
}

/// Native descriptors and dynamic Script knobs have different address spaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ScriptParameterAddress {
    Native {
        node: NodeId,
        parameter: ParameterKey,
    },
    Script {
        node: NodeId,
        parameter: ScriptParameterId,
    },
}
impl ScriptParameterAddress {
    pub fn selector(&self) -> crate::parameter_reference::ParameterSelector {
        match self {
            Self::Native { node: _, parameter } => parameter.clone().into(),
            Self::Script { node: _, parameter } => (*parameter).into(),
        }
    }
    pub const fn node(&self) -> NodeId {
        match self {
            Self::Native { node, parameter: _ } | Self::Script { node, parameter: _ } => *node,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ScriptBindingTarget {
    Signal {
        node: NodeId,
        port: PortKey,
    },
    AudioSignal {
        node: NodeId,
        port: PortKey,
        layout: ScriptAudioLayout,
        channel: ScriptAudioChannel,
    },
    Parameter {
        address: ScriptParameterAddress,
        layer: ModulationParameterLayer,
        representation: ScriptParameterRepresentation,
    },
    Constant(ScriptBindingConstant),
}
impl ScriptBindingTarget {
    pub const fn node(&self) -> Option<NodeId> {
        match self {
            Self::Signal { node, port: _ }
            | Self::AudioSignal {
                node,
                port: _,
                layout: _,
                channel: _,
            } => Some(*node),
            Self::Parameter {
                address,
                layer: _,
                representation: _,
            } => Some(address.node()),
            Self::Constant(_) => None,
        }
    }
    fn validate_shape(&self) -> Result<(), ScriptBindingError> {
        if let Self::AudioSignal {
            layout, channel, ..
        } = self
        {
            match (layout, channel) {
                (ScriptAudioLayout::Mono, ScriptAudioChannel::Mono)
                | (
                    ScriptAudioLayout::Stereo,
                    ScriptAudioChannel::Left | ScriptAudioChannel::Right,
                ) => {}
                _ => return Err(ScriptBindingError::AudioChannel),
            }
        }
        Ok(())
    }
    fn validate_in_nodes(
        &self,
        nodes: &[(NodeId, &NodeDefinition)],
    ) -> Result<(), ScriptBindingError> {
        match self {
            Self::Signal { node, .. } | Self::AudioSignal { node, .. } => {
                root_node(nodes, *node)?;
            }
            Self::Parameter { address, .. } => {
                use crate::parameter_reference::ParameterReferenceError;
                let node = address.node();
                let script = find_script(nodes, node);
                address
                    .selector()
                    .validate_concrete(script)
                    .map_err(|error| match error {
                        ParameterReferenceError::NativeOnScript => {
                            ScriptBindingError::NativeParameterOnScript { node }
                        }
                        ParameterReferenceError::ScriptOnNative => {
                            ScriptBindingError::ScriptParameterTarget { node }
                        }
                        ParameterReferenceError::Unreserved(parameter) => {
                            ScriptBindingError::UnreservedParameter { node, parameter }
                        }
                    })?;
                if matches!(address, ScriptParameterAddress::Native { .. }) {
                    root_node(nodes, node)?;
                }
            }
            Self::Constant(_) => {}
        }
        Ok(())
    }
    fn remap<E>(&self, map: &mut impl FnMut(NodeId) -> Result<NodeId, E>) -> Result<Self, E> {
        Ok(match self {
            Self::Signal { node, port } => Self::Signal {
                node: map(*node)?,
                port: port.clone(),
            },
            Self::AudioSignal {
                node,
                port,
                layout,
                channel,
            } => Self::AudioSignal {
                node: map(*node)?,
                port: port.clone(),
                layout: *layout,
                channel: *channel,
            },
            Self::Parameter {
                address,
                layer,
                representation,
            } => Self::Parameter {
                address: match address {
                    ScriptParameterAddress::Native { node, parameter } => {
                        ScriptParameterAddress::Native {
                            node: map(*node)?,
                            parameter: parameter.clone(),
                        }
                    }
                    ScriptParameterAddress::Script { node, parameter } => {
                        ScriptParameterAddress::Script {
                            node: map(*node)?,
                            parameter: *parameter,
                        }
                    }
                },
                layer: *layer,
                representation: *representation,
            },
            Self::Constant(value) => Self::Constant(*value),
        })
    }
}

fn root_node<'a>(
    nodes: &[(NodeId, &'a NodeDefinition)],
    node: NodeId,
) -> Result<&'a NodeDefinition, ScriptBindingError> {
    nodes
        .iter()
        .find(|row| row.0 == node)
        .map(|row| row.1)
        .ok_or(ScriptBindingError::RootTarget { node })
}
fn find_script<'a>(
    nodes: &[(NodeId, &'a NodeDefinition)],
    id: NodeId,
) -> Option<&'a ScriptDefinition> {
    for (node, definition) in nodes {
        match definition {
            NodeDefinition::Script(script) if *node == id => return Some(script),
            NodeDefinition::ModMatrix(matrix) => {
                if let Some(child) = matrix
                    .slots()
                    .iter()
                    .filter_map(|slot| slot.script.as_ref())
                    .find(|child| child.id() == id)
                {
                    return Some(child.definition());
                }
            }
            _ => {}
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptBinding {
    pub selector: ScriptModuleSelector,
    pub target: ScriptBindingTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BindingTableFields")]
#[must_use]
pub struct ScriptBindingTable {
    rows: Vec<ScriptBinding>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingTableFields {
    rows: Vec<ScriptBinding>,
}
impl TryFrom<BindingTableFields> for ScriptBindingTable {
    type Error = ScriptBindingError;
    fn try_from(value: BindingTableFields) -> Result<Self, Self::Error> {
        Self::new(value.rows)
    }
}
impl ScriptBindingTable {
    pub const fn empty() -> Self {
        Self { rows: Vec::new() }
    }
    pub fn new(mut rows: Vec<ScriptBinding>) -> Result<Self, ScriptBindingError> {
        rows.sort_by(|a, b| a.selector.cmp(&b.selector));
        for (index, row) in rows.iter().enumerate() {
            row.target.validate_shape()?;
            if index > 0
                && rows
                    .get(index - 1)
                    .is_some_and(|prior| prior.selector == row.selector)
            {
                return Err(ScriptBindingError::DuplicateSelector {
                    selector: row.selector.clone(),
                });
            }
        }
        Ok(Self { rows })
    }
    pub fn rows(&self) -> &[ScriptBinding] {
        &self.rows
    }
    pub fn referenced_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.rows.iter().filter_map(|row| row.target.node())
    }
    /// Validate all retained references, including unused bindings, against one
    /// validated document's containing graph. Children are reached through their
    /// real ModMatrix parent, never by treating the child as a root DSP node.
    pub fn validate_targets(
        &self,
        document: &ProjectDocument,
        graph: GraphId,
    ) -> Result<(), ScriptBindingError> {
        if let Some(definition) = document.dsp_graph(graph) {
            self.validate_in_graph(definition)
        } else if let Some(chain) = document.effect_chain(graph) {
            let nodes: Vec<_> = chain
                .nodes()
                .map(|node| (node.id, &node.definition))
                .collect();
            self.validate_in_nodes(&nodes)
        } else {
            let definition = document
                .data()
                .mod_grids
                .iter()
                .find(|grid| grid.data().id == graph)
                .ok_or(ScriptBindingError::Graph { graph })?;
            self.validate_in_nodes(&definition.module_definitions().collect::<Vec<_>>())
        }
    }
    pub(crate) fn validate_in_graph(
        &self,
        graph: &GraphDefinition,
    ) -> Result<(), ScriptBindingError> {
        self.validate_in_nodes(
            &graph
                .nodes
                .iter()
                .map(|node| (node.id, &node.definition))
                .collect::<Vec<_>>(),
        )
    }
    pub fn validate_in_nodes(
        &self,
        nodes: &[(NodeId, &NodeDefinition)],
    ) -> Result<(), ScriptBindingError> {
        for row in &self.rows {
            row.target.validate_in_nodes(nodes)?;
        }
        Ok(())
    }
    /// Resolve only actual compiled Module inputs. Intrinsic/local inputs stay
    /// with their separate providers; this method supplies no fallback values.
    pub fn resolve_compiled_modules<'a>(
        &'a self,
        inputs: &'a [SourceInput],
    ) -> Result<Vec<ResolvedScriptModule<'a>>, ScriptBindingError> {
        let mut result = Vec::new();
        for input in inputs {
            if let Some(selector) = ScriptModuleSelector::from_input(input)? {
                let index = self
                    .rows
                    .binary_search_by(|row| row.selector.cmp(&selector))
                    .map_err(|_| ScriptBindingError::MissingSelector {
                        selector: selector.clone(),
                    })?;
                let row = self
                    .rows
                    .get(index)
                    .ok_or(ScriptBindingError::MissingSelector { selector })?;
                result.push(ResolvedScriptModule {
                    input,
                    target: &row.target,
                });
            }
        }
        Ok(result)
    }
    /// Pure exhaustive target rewriting. Whole-graph copy must supply its owned
    /// ID remapper; no target is inferred from names or declaration positions.
    pub fn remap_targets<E>(
        &self,
        mut map: impl FnMut(NodeId) -> Result<NodeId, E>,
    ) -> Result<Self, E> {
        let Self { rows } = self;
        let rows = rows
            .iter()
            .map(|row| {
                let ScriptBinding { selector, target } = row;
                Ok(ScriptBinding {
                    selector: selector.clone(),
                    target: target.remap(&mut map)?,
                })
            })
            .collect::<Result<Vec<_>, E>>()?;
        Ok(Self { rows })
    }
}

#[derive(Debug)]
#[must_use]
pub struct ResolvedScriptModule<'a> {
    pub input: &'a SourceInput,
    pub target: &'a ScriptBindingTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ScriptBindingError {
    #[error("invalid lexical selector: {0}")]
    Key(#[from] ValueError),
    #[error("module selector must be a parser identifier, not a keyword: {module:?}")]
    ModuleName { module: ParameterKey },
    #[error("duplicate Script binding selector {selector:?}")]
    DuplicateSelector { selector: ScriptModuleSelector },
    #[error("compiled Script input has no binding for {selector:?}")]
    MissingSelector { selector: ScriptModuleSelector },
    #[error("audio channel does not belong to the declared mono/stereo layout")]
    AudioChannel,
    #[error("containing DSP graph is absent: {graph}")]
    Graph { graph: GraphId },
    #[error("binding target must be a root node of the containing DSP graph: {node}")]
    RootTarget { node: NodeId },
    #[error("native parameter keys cannot address Script node {node}")]
    NativeParameterOnScript { node: NodeId },
    #[error("Script parameter target is not a Script in the containing graph: {node}")]
    ScriptParameterTarget { node: NodeId },
    #[error("Script {node} has not reserved local parameter {parameter:?}")]
    UnreservedParameter {
        node: NodeId,
        parameter: ScriptParameterId,
    },
}

//! Full authoring node identity at the Sound boundary (PID-INV-005).
//!
//! These plain inputs are not minted by the renderer and are never execution
//! slots, seed hashes or runtime note identities. The caller must validate the
//! complete document census and bindings before admitting a canonical consumer.

mod derived;
pub use derived::*;

use std::num::NonZeroU64;
use thiserror::Error;

/// The entire immutable project namespace, including zero-valued bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct ProjectNamespace([u8; 16]);

impl ProjectNamespace {
    /// Boundary bytes in the same order as the canonical hexadecimal encoding.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(self) -> [u8; 16] {
        self.0
    }

    pub(crate) const fn words(self) -> [u64; 2] {
        let b = self.0;
        [
            u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            u64::from_be_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]),
        ]
    }
}

/// A node-only logical identity: declared kind is fixed by this type.
///
/// The ordinal is the full positive u64, not the IR's u32 `NodeId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct LogicalNodeIdentity {
    namespace: ProjectNamespace,
    ordinal: NonZeroU64,
}

impl LogicalNodeIdentity {
    pub const fn new(
        namespace: ProjectNamespace,
        ordinal: u64,
    ) -> Result<Self, LogicalIdentityError> {
        match NonZeroU64::new(ordinal) {
            Some(ordinal) => Ok(Self { namespace, ordinal }),
            None => Err(LogicalIdentityError::ZeroNodeOrdinal),
        }
    }

    pub const fn namespace(self) -> ProjectNamespace {
        self.namespace
    }

    pub const fn ordinal(self) -> u64 {
        self.ordinal.get()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LogicalIdentityError {
    #[error("a canonical logical node ordinal must be positive")]
    ZeroNodeOrdinal,
}

/// An immutable association of authored identities with one particular IR graph.
///
/// Only explicitly mapped authored nodes are addressable. Unmapped renderer and
/// compiler-derived nodes are not assigned invented persistent identities. This
/// is an off-thread lookup boundary, not graph validation or plan admission.
///
/// The graph cannot be replaced while its associations are still in use:
///
/// ```compile_fail
/// use perty_engine::{ir::GraphIr, logical::LogicalNodeMap, quantities::ChannelLayout};
/// let mut graph = GraphIr::empty();
/// let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, []).unwrap();
/// graph = GraphIr::empty();
/// let _still_in_use = map;
/// ```
#[derive(Debug)]
#[must_use]
pub struct LogicalNodeMap<'graph> {
    graph: &'graph crate::ir::GraphIr,
    stream_layout: crate::quantities::ChannelLayout,
    nodes: std::collections::BTreeMap<LogicalNodeIdentity, crate::ir::NodeId>,
}

impl<'graph> LogicalNodeMap<'graph> {
    /// Check explicit associations without truncating or allocating logical IDs.
    pub fn new(
        graph: &'graph crate::ir::GraphIr,
        stream_layout: crate::quantities::ChannelLayout,
        mappings: impl IntoIterator<Item = (LogicalNodeIdentity, crate::ir::NodeId)>,
    ) -> Result<Self, LogicalNodeMapError> {
        use crate::ir::IrNodeKind;
        let canonical_nodes: std::collections::BTreeMap<_, _> = graph
            .nodes()
            .iter()
            .filter_map(|node| Some((node.logical_identity()?, node.id())))
            .collect();
        let mut nodes = std::collections::BTreeMap::new();
        let mut slots = std::collections::BTreeSet::new();
        for (logical, slot) in mappings {
            let installed = graph
                .node(slot)
                .ok_or(LogicalNodeMapError::MissingIrNode { slot })?;
            if installed.derived_identity().is_some() {
                return Err(LogicalNodeMapError::DerivedAsAuthored { logical, slot });
            }
            if let Some(actual) = installed.logical_identity()
                && actual != logical
                && !matches!(
                    installed.kind(),
                    crate::ir::IrNodeKind::Script { .. }
                        | crate::ir::IrNodeKind::AudioScript { .. }
                        | crate::ir::IrNodeKind::NoteScript { .. }
                )
            {
                return Err(LogicalNodeMapError::InstalledIdentity {
                    logical,
                    slot,
                    actual: Some(actual),
                });
            }
            if nodes.insert(logical, slot).is_some() {
                return Err(LogicalNodeMapError::DuplicateLogicalNode { logical });
            }
            if !slots.insert(slot) {
                return Err(LogicalNodeMapError::DuplicateIrNode { slot });
            }
            if let Some(actual) = canonical_nodes.get(&logical)
                && *actual != slot
            {
                let script = graph.node(*actual).is_some_and(|node| {
                    matches!(
                        node.kind(),
                        IrNodeKind::Script { .. }
                            | IrNodeKind::AudioScript { .. }
                            | IrNodeKind::NoteScript { .. }
                    )
                });
                return Err(if script {
                    LogicalNodeMapError::ScriptSlotMismatch {
                        logical,
                        slot,
                        actual: *actual,
                    }
                } else {
                    LogicalNodeMapError::InstalledSlotMismatch {
                        logical,
                        slot,
                        actual: *actual,
                    }
                });
            }
            if let IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program } = installed.kind()
            {
                let actual = graph
                    .script_program(program)
                    .and_then(crate::script::ScriptProgram::canonical_identity)
                    .map(crate::script::CanonicalScriptIdentity::node);
                if actual != Some(logical) {
                    return Err(LogicalNodeMapError::ScriptIdentityMismatch {
                        logical,
                        slot,
                        actual,
                    });
                }
            }
        }
        Ok(Self {
            graph,
            stream_layout,
            nodes,
        })
    }

    /// Resolve against the same immutable graph used during construction.
    pub fn node(
        &self,
        logical: LogicalNodeIdentity,
    ) -> Result<&'graph crate::ir::IrNode, LogicalNodeMapError> {
        let slot = self
            .nodes
            .get(&logical)
            .copied()
            .ok_or(LogicalNodeMapError::UnmappedNode { logical })?;
        self.graph
            .node(slot)
            .ok_or(LogicalNodeMapError::MissingIrNode { slot })
    }

    /// Resolve an addressable installed parameter by its stable local ID.
    pub fn parameter(
        &self,
        logical: LogicalNodeIdentity,
        parameter: crate::ir::ParameterId,
    ) -> Result<
        (
            crate::ir::NodeId,
            crate::node::InstalledParameterDescription<'graph>,
        ),
        LogicalNodeMapError,
    > {
        let node = self.node(logical)?;
        let description = self
            .graph
            .parameter_description(node.id(), parameter)
            .filter(|description| description.declaration().law.admits_writes())
            .ok_or(LogicalNodeMapError::MissingParameter { logical, parameter })?;
        Ok((node.id(), description))
    }

    /// A current-quantum mono control source; final admission still checks scope.
    pub fn control_source(
        &self,
        logical: LogicalNodeIdentity,
        port: crate::ir::PortId,
    ) -> Result<LogicalScriptSource, LogicalNodeMapError> {
        let (node, _) = self.output(
            logical,
            port,
            crate::ir::SignalDomain::Control,
            crate::quantities::ChannelLayout::Mono,
        )?;
        self.source(logical, crate::script::ScriptSource::Signal { node, port })
    }

    /// An exact per-sample audio channel; no layout conversion is implied.
    pub fn audio_source(
        &self,
        logical: LogicalNodeIdentity,
        port: crate::ir::PortId,
        layout: crate::quantities::ChannelLayout,
        channel: crate::script::ScriptChannel,
    ) -> Result<LogicalScriptSource, LogicalNodeMapError> {
        let (node, _) = self.output(logical, port, crate::ir::SignalDomain::Audio, layout)?;
        if channel.index() >= layout.channels() {
            return Err(LogicalNodeMapError::AudioChannel {
                logical,
                layout,
                channel,
            });
        }
        self.source(
            logical,
            crate::script::ScriptSource::AudioSignal {
                node,
                port,
                layout,
                channel,
            },
        )
    }

    /// An explicit physical layer, with no descriptor normalization or fallback.
    pub fn parameter_source(
        &self,
        logical: LogicalNodeIdentity,
        parameter: crate::ir::ParameterId,
        read: crate::script::ParameterRead,
    ) -> Result<LogicalScriptSource, LogicalNodeMapError> {
        let (node, _) = self.parameter(logical, parameter)?;
        self.source(
            logical,
            crate::script::ScriptSource::Parameter {
                node,
                parameter,
                read,
            },
        )
    }

    fn source(
        &self,
        logical: LogicalNodeIdentity,
        source: crate::script::ScriptSource,
    ) -> Result<LogicalScriptSource, LogicalNodeMapError> {
        let node = self.node(logical)?;
        if node.logical_identity() != Some(logical) {
            return Err(LogicalNodeMapError::InstalledIdentity {
                logical,
                slot: node.id(),
                actual: node.logical_identity(),
            });
        }
        let kind =
            crate::node::kind_id(node.kind()).ok_or(LogicalNodeMapError::UndeclaredKind {
                logical,
                slot: node.id(),
            })?;
        Ok(LogicalScriptSource {
            source,
            claim: LogicalSourceClaim {
                identity: logical,
                kind,
            },
        })
    }

    /// Check an exact installed output interface; no channel conversion is implied.
    pub fn output(
        &self,
        logical: LogicalNodeIdentity,
        port: crate::ir::PortId,
        domain: crate::ir::SignalDomain,
        layout: crate::quantities::ChannelLayout,
    ) -> Result<(crate::ir::NodeId, crate::validate::PortSpec), LogicalNodeMapError> {
        let node = self.node(logical)?;
        let actual = self
            .graph
            .port_specs(node.kind(), self.stream_layout)
            .into_iter()
            .find(|candidate| {
                candidate.id() == port
                    && candidate.direction() == crate::validate::PortDirection::Output
            })
            .ok_or(LogicalNodeMapError::MissingPort { logical, port })?;
        if actual.domain() != domain || actual.layout() != layout {
            return Err(LogicalNodeMapError::OutputMismatch {
                logical,
                port,
                domain,
                layout,
                actual,
            });
        }
        Ok((node.id(), actual))
    }
}

/// An installed logical source whose claim survives binding into final admission.
///
/// Private fields prevent accidentally dropping provenance into a numeric binding.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LogicalScriptSource {
    pub(crate) source: crate::script::ScriptSource,
    pub(crate) claim: LogicalSourceClaim,
}

/// The identity and semantic kind, independently of Script table positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LogicalSourceClaim {
    pub(crate) identity: LogicalNodeIdentity,
    pub(crate) kind: crate::node::NodeKindId,
}

/// One actual compiled input and its checked full-identity source.
#[derive(Debug, Clone, PartialEq)]
pub struct LogicalScriptBinding {
    pub input: perty_script::compile::SourceInput,
    pub source: LogicalScriptSource,
}

/// Authored-to-IR association and installed-interface refusals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LogicalNodeMapError {
    #[error("logical node {logical:?} has more than one IR association")]
    DuplicateLogicalNode { logical: LogicalNodeIdentity },
    #[error("IR node {slot} has more than one logical association")]
    DuplicateIrNode { slot: crate::ir::NodeId },
    #[error("derived IR stage {slot} cannot be associated with authored node {logical:?}")]
    DerivedAsAuthored {
        logical: LogicalNodeIdentity,
        slot: crate::ir::NodeId,
    },
    #[error("IR node {slot} is not installed")]
    MissingIrNode { slot: crate::ir::NodeId },
    #[error("logical node {logical:?} is not mapped in this graph")]
    UnmappedNode { logical: LogicalNodeIdentity },
    #[error("Script IR node {slot} has canonical identity {actual:?}, not {logical:?}")]
    ScriptIdentityMismatch {
        logical: LogicalNodeIdentity,
        slot: crate::ir::NodeId,
        actual: Option<LogicalNodeIdentity>,
    },
    #[error("logical node {logical:?} belongs to Script IR node {actual}, not {slot}")]
    ScriptSlotMismatch {
        logical: LogicalNodeIdentity,
        slot: crate::ir::NodeId,
        actual: crate::ir::NodeId,
    },
    #[error(
        "logical node {logical:?} does not match IR node {slot}'s installed identity {actual:?}"
    )]
    InstalledIdentity {
        logical: LogicalNodeIdentity,
        slot: crate::ir::NodeId,
        actual: Option<LogicalNodeIdentity>,
    },
    #[error("logical node {logical:?} is installed at IR node {actual}, not {slot}")]
    InstalledSlotMismatch {
        logical: LogicalNodeIdentity,
        slot: crate::ir::NodeId,
        actual: crate::ir::NodeId,
    },
    #[error("logical node {logical:?} at IR node {slot} has no declared semantic kind")]
    UndeclaredKind {
        logical: LogicalNodeIdentity,
        slot: crate::ir::NodeId,
    },
    #[error("logical node {logical:?} has no addressable installed parameter {parameter}")]
    MissingParameter {
        logical: LogicalNodeIdentity,
        parameter: crate::ir::ParameterId,
    },
    #[error("logical node {logical:?} cannot read channel {channel:?} from {layout:?} audio")]
    AudioChannel {
        logical: LogicalNodeIdentity,
        layout: crate::quantities::ChannelLayout,
        channel: crate::script::ScriptChannel,
    },
    #[error("logical node {logical:?} has no output port {port}")]
    MissingPort {
        logical: LogicalNodeIdentity,
        port: crate::ir::PortId,
    },
    #[error(
        "logical node {logical:?} port {port} must output {domain:?}/{layout:?}; installed interface is {actual:?}"
    )]
    OutputMismatch {
        logical: LogicalNodeIdentity,
        port: crate::ir::PortId,
        domain: crate::ir::SignalDomain,
        layout: crate::quantities::ChannelLayout,
        actual: crate::validate::PortSpec,
    },
}

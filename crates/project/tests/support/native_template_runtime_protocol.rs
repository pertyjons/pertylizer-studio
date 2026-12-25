//! Closed nonshipping transport for actual native unhosted-template probes.
use super::runtime_protocol::RuntimeDisposition;
use perty_project::{
    graph::GraphEndpoint,
    identity::{EdgeId, NodeId},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TemplateProbeFormat {
    #[serde(rename = "pertylizer.native_template_runtime_probe.v2")]
    NativeTemplatesV2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TemplateBaseHost {
    #[serde(rename = "native_12tet_120bpm_seed42_unity_master_stereo_44100_a4")]
    Native12TetStereo44100A4,
}

/// Every source endpoint/order is package-local and resolved through its real
/// insertion mapping. Case labels and interface labels grant no identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TemplateRuntimeHost {
    PatchOutput {
        output: GraphEndpoint,
    },
    ChannelEnd {
        order: Vec<NodeId>,
    },
    FilterInput {
        input: GraphEndpoint,
        output: GraphEndpoint,
    },
    ModulatedFilter {
        source: GraphEndpoint,
    },
    DualEnvelope {
        first: GraphEndpoint,
        second: GraphEndpoint,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateProbeInput {
    pub(crate) format: TemplateProbeFormat,
    pub(crate) host: TemplateBaseHost,
    pub(crate) cases: Vec<TemplateProbeCase>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateProbeCase {
    pub(crate) name: String,
    pub(crate) host: TemplateRuntimeHost,
    pub(crate) native_json: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateProbeOutput {
    pub(crate) format: TemplateProbeFormat,
    pub(crate) host: TemplateBaseHost,
    pub(crate) controls: Vec<TemplateControlResult>,
    pub(crate) cases: Vec<TemplateProbeResult>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateControlResult {
    pub(crate) host: TemplateRuntimeHost,
    pub(crate) compiled: TemplateCompiled,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateProbeResult {
    pub(crate) name: String,
    /// Serialization-only bytes of the actual typed SemanticPackageDigest.
    pub(crate) package_digest: [u8; 32],
    pub(crate) host: TemplateRuntimeHost,
    pub(crate) outcome: TemplateRuntimeOutcome,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
// External tagging preserves raw JSON tokens for nested validated native scalars.
pub(crate) enum TemplateRuntimeOutcome {
    Compiled(TemplateCompiled),
    Excluded {
        owner: TemplateUnsupportedOwner,
        field: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TemplateUnsupportedOwner {
    Node {
        source: NodeId,
        definition: String,
    },
    Edge {
        source: EdgeId,
        from: GraphEndpoint,
        to: GraphEndpoint,
    },
    /// Only the independently checked two-source-Envelope condition qualifies
    /// this destination-owned graph. It does not make the graph source-owned.
    SourceEnvelopeMultiplicityInDestinationPatch {
        source_envelopes: Vec<NodeId>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TemplateCompiled {
    pub(crate) authored_template_nodes: usize,
    pub(crate) authored_host_nodes: usize,
    pub(crate) rendered_frames: usize,
    pub(crate) maximum_absolute_sample: f32,
    #[serde(deserialize_with = "template_dispositions")]
    pub(crate) dispositions: Vec<TemplateRuntimeDisposition>,
    pub(crate) influence: TemplateInfluence,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TemplateRuntimeDisposition {
    Compiler { scope: RuntimeDisposition },
    HostModulationContainer,
}

// The shared compiler vocabulary includes instrument dispositions. Unhosted
// template packages own no instrument, so a complete receipt cannot claim one.
fn template_dispositions<'de, D: serde::Deserializer<'de>>(
    reader: D,
) -> Result<Vec<TemplateRuntimeDisposition>, D::Error> {
    let entries = Vec::<TemplateRuntimeDisposition>::deserialize(reader)?;
    if entries.iter().any(|entry| {
        matches!(
            entry,
            TemplateRuntimeDisposition::Compiler {
                scope: RuntimeDisposition::OldestEligibleStealing { .. }
            }
        )
    }) {
        return Err(serde::de::Error::custom(
            "unhosted template owns no source instrument",
        ));
    }
    Ok(entries)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
// This branch contains a native BipolarAmount with exact raw-token admission.
pub(crate) enum TemplateInfluence {
    NotCompared,
    FilterModulation {
        source: NodeId,
        slot_amount: perty_project::values::BipolarAmount,
        depth_semitones: f32,
        compared_frames: usize,
        maximum_absolute_difference: f32,
    },
}

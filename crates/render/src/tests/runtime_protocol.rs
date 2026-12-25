//! Closed, nonshipping test transport; package text is always decoded separately.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ProbeFormat {
    #[serde(rename = "pertylizer.native_instrument_runtime_probe.v2")]
    NativeInstrumentsV2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ProbeHost {
    #[serde(rename = "native_12tet_120bpm_seed42_unity_master_stereo_44100_a4")]
    Native12TetStereo44100A4,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeInput {
    pub(crate) format: ProbeFormat,
    pub(crate) host: ProbeHost,
    pub(crate) cases: Vec<ProbeCase>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeCase {
    /// A curated corpus label, never a project or entity identity.
    pub(crate) name: String,
    pub(crate) native_json: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeOutput {
    pub(crate) format: ProbeFormat,
    pub(crate) host: ProbeHost,
    pub(crate) positive_control: Compiled,
    pub(crate) cases: Vec<ProbeResult>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeResult {
    pub(crate) name: String,
    /// Serialization-only bytes of the actual typed SemanticPackageDigest.
    pub(crate) package_digest: [u8; 32],
    pub(crate) outcome: ProbeOutcome,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ProbeOutcome {
    Compiled(Compiled),
    Excluded {
        owner: UnsupportedOwner,
        field: String,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Compiled {
    pub(crate) authored_nodes: usize,
    pub(crate) rendered_frames: usize,
    pub(crate) maximum_absolute_sample: f32,
    #[serde(deserialize_with = "preset_dispositions")]
    pub(crate) dispositions: Vec<RuntimeDisposition>,
}
fn preset_dispositions<'de, D: serde::Deserializer<'de>>(
    reader: D,
) -> Result<Vec<RuntimeDisposition>, D::Error> {
    let entries = Vec::<RuntimeDisposition>::deserialize(reader)?;
    if entries
        .iter()
        .filter(|entry| matches!(entry, RuntimeDisposition::OldestEligibleStealing { .. }))
        .nth(1)
        .is_some()
    {
        return Err(serde::de::Error::custom(
            "preset has only one instrument stealing choice",
        ));
    }
    Ok(entries)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum UnsupportedOwner {
    Node { definition: String },
    Edge,
    Instrument,
    Graph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OldestEligibleChoice {
    Quietest,
    LowestPriority,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RuntimeDisposition {
    UnqualifiedWholePerformance,
    NativeConfiguredNoteResources,
    OldestEligibleStealing {
        source: perty_project::identity::InstrumentId,
        authored: OldestEligibleChoice,
    },
    /// The one explicit host placement has unity gain. The development compiler
    /// reports that it does not apply placement gain; no source field is lost.
    HarnessUnityPlacementGainNotApplied,
    InertNode {
        source: perty_project::identity::NodeId,
    },
    ModulationContainer {
        source: perty_project::identity::NodeId,
    },
    DormantEffectField {
        source: perty_project::identity::NodeId,
        field: String,
    },
}

//! Closed nonshipping transport for actual bundled native sampler resources.
use perty_project::{
    assets::SourceSampleRate,
    assets::{AssetEncoding, AssetId},
    identity::{NodeId, SampleMapId, SampleZoneId},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ProbeFormat {
    #[serde(rename = "pertylizer.native_sampler_map_resource_probe.v2")]
    NativeSamplerMapsV2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProbeHost {
    Mono44100,
    Mono48000,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeInput {
    pub(crate) format: ProbeFormat,
    pub(crate) cases: Vec<ProbeCase>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeCase {
    /// Corpus label only; map/zone identity comes from the native document.
    pub(crate) name: String,
    pub(crate) native_json: String,
    pub(crate) assets: Vec<AssetBytes>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AssetBytes {
    pub(crate) id: AssetId,
    pub(crate) encoding: AssetEncoding,
    pub(crate) bytes: Vec<u8>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeOutput {
    pub(crate) format: ProbeFormat,
    pub(crate) cases: Vec<ProbeResult>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProbeResult {
    pub(crate) name: String,
    /// Serialization-only bytes of the actual SemanticProjectDigest.
    pub(crate) digest: [u8; 32],
    pub(crate) maps: Vec<MapResult>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MapResult {
    pub(crate) map: SampleMapId,
    pub(crate) zones: Vec<SampleZoneId>,
    pub(crate) sampler_nodes: Vec<NodeId>,
    pub(crate) hosts: Vec<HostResult>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HostResult {
    pub(crate) host: ProbeHost,
    pub(crate) outcome: MapOutcome,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MapOutcome {
    Compiled {
        /// Counts only; source identities remain the typed map/zone fields.
        prepared_zones: usize,
        prepared_samples: usize,
        source_pcm: SourcePcmCheck,
    },
    ExcludedUnboundEmptyMap {},
    ExcludedBoundEmptyMap {},
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SourcePcmCheck {
    Exact {
        asset: AssetId,
        #[serde(with = "source_rate")]
        rate: SourceSampleRate,
    },
    Resampled {
        asset: AssetId,
        #[serde(with = "source_rate")]
        rate: SourceSampleRate,
    },
}
impl ProbeHost {
    pub(crate) fn rate(self) -> perty_core::units::DeviceSampleRate {
        match self {
            Self::Mono44100 => perty_core::units::DeviceSampleRate::CD_QUALITY,
            Self::Mono48000 => perty_core::units::DeviceSampleRate::DVD_QUALITY,
        }
    }
}

/// Enumerate the canonical DSP graph roles and Mod Grid module definitions.
/// ModMatrix sources have no nested SamplerDefinition in the closed native schema.
pub(crate) fn sampler_bindings(
    document: &perty_project::document::ProjectDocument,
) -> std::collections::BTreeMap<SampleMapId, Vec<NodeId>> {
    use perty_project::{graph::NodeDefinition, mod_grid::ModGridConfig};
    let data = document.data();
    let mut result = std::collections::BTreeMap::<SampleMapId, Vec<NodeId>>::new();
    let mut record = |node, definition: &NodeDefinition| {
        if let NodeDefinition::Sampler(sampler) = definition {
            result.entry(sampler.map).or_default().push(node);
        }
    };
    for graph in data
        .instruments
        .iter()
        .flat_map(|instrument| [&instrument.patch.graph, &instrument.channel.inserts])
        .chain(std::iter::once(&data.master.effects))
        .chain(data.returns.iter().map(|bus| &bus.effects))
    {
        for node in &graph.nodes {
            record(node.id, &node.definition);
        }
    }
    for graph in &data.mod_grids {
        for node in &graph.data().nodes {
            if let ModGridConfig::Module { definition, .. } = &node.config {
                record(node.id, definition);
            }
        }
    }
    for nodes in result.values_mut() {
        nodes.sort_unstable();
        assert!(nodes.windows(2).all(|pair| pair[0] != pair[1]));
    }
    result
}

mod source_rate {
    use super::SourceSampleRate;
    use serde::{Deserialize, Serialize, de::Error};
    pub(super) fn serialize<S: serde::Serializer>(
        rate: &SourceSampleRate,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        rate.as_device_rate().as_u32().serialize(serializer)
    }
    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<SourceSampleRate, D::Error> {
        let raw = u32::deserialize(deserializer)?;
        let rate = perty_core::units::DeviceSampleRate::new(raw).map_err(D::Error::custom)?;
        SourceSampleRate::try_from(rate).map_err(D::Error::custom)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampler_resource_transport_rejects_old_unknown_and_missing_fields() {
        let value = serde_json::json!({"format":"pertylizer.native_sampler_map_resource_probe.v2","cases":[]});
        let decoded: ProbeInput = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(decoded.format, ProbeFormat::NativeSamplerMapsV2);
        let mut old = value.clone();
        old["format"] = serde_json::json!("pertylizer.native_sampler_map_resource_probe.v1");
        assert!(serde_json::from_value::<ProbeInput>(old).is_err());
        let mut unknown = value.clone();
        unknown["extra"] = serde_json::json!(1);
        assert!(serde_json::from_value::<ProbeInput>(unknown).is_err());
        let mut missing = value;
        missing.as_object_mut().unwrap().remove("cases");
        assert!(serde_json::from_value::<ProbeInput>(missing).is_err());
    }
    #[test]
    fn sampler_resource_empty_refusals_reject_unknown_fields() {
        for status in ["excluded_unbound_empty_map", "excluded_bound_empty_map"] {
            let value = serde_json::json!({"status":status});
            assert!(serde_json::from_value::<MapOutcome>(value.clone()).is_ok());
            let mut extra = value.clone();
            extra["extra"] = serde_json::json!(1);
            assert!(serde_json::from_value::<MapOutcome>(extra).is_err());
            let mut missing = value;
            missing.as_object_mut().unwrap().remove("status");
            assert!(serde_json::from_value::<MapOutcome>(missing).is_err());
        }
    }
    #[test]
    fn sampler_resource_proof_requires_a_positive_typed_rate_and_source_asset() {
        use perty_project::assets::{
            CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount,
        };
        let rate =
            SourceSampleRate::try_from(perty_core::units::DeviceSampleRate::DVD_QUALITY).unwrap();
        let shape = PcmShape::new(
            rate,
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(1).unwrap(),
        );
        let asset = CanonicalAsset::from_pcm(shape, &[0.5]).unwrap().id();
        let value = serde_json::to_value(SourcePcmCheck::Exact { asset, rate }).unwrap();
        let decoded: SourcePcmCheck = serde_json::from_value(value.clone()).unwrap();
        assert!(
            matches!(decoded, SourcePcmCheck::Exact { asset: actual, rate: actual_rate } if actual == asset && actual_rate == rate)
        );
        for field in ["asset", "rate"] {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<SourcePcmCheck>(missing).is_err());
        }
        let mut invalid = value.clone();
        invalid["rate"] = serde_json::json!(0);
        assert!(serde_json::from_value::<SourcePcmCheck>(invalid).is_err());
        let mut unknown = value;
        unknown["extra"] = serde_json::json!(1);
        assert!(serde_json::from_value::<SourcePcmCheck>(unknown).is_err());
    }
}

//! Cold observation of live sampler voices. The DSP owns zone and phase.
use super::*;
use crate::{owned_patch::GraphProduct, sampler_core_bridge};
use perty_engine::plan::NodeSlot;
use perty_project::{
    assets::AssetEncoding, document::InstrumentInstance, graph::NodeDefinition, identity::SampleId,
    sampling::SampleFrame,
};

pub(super) struct Sampler {
    nodes: Vec<NodeSlot>,
    zones: Vec<Source>,
}

struct Source {
    sample: SampleId,
    start: SampleFrame,
    rate: DeviceSampleRate,
}

pub(super) fn resolve(
    snapshot: &ProjectSnapshot,
    instrument: &InstrumentInstance,
    graph: &GraphProduct,
    host: HostProfile,
) -> Result<Vec<Sampler>, JobError> {
    let mut samplers = Vec::new();
    let data = &snapshot.document().data().sampling;
    let targets = graph.plan.parameter_targets();
    for node in &instrument.patch.graph.nodes {
        let NodeDefinition::Sampler(definition) = &node.definition else {
            continue;
        };
        let Some(&id) = graph.authored.get(&node.id) else {
            continue;
        };
        let Some(map_slot) = graph
            .plan
            .parameter_addresses()
            .iter()
            .filter(|a| a.node == id)
            .find_map(|a| targets.get(a.slot.index())?.sampler_map)
        else {
            continue;
        };
        let nodes = targets
            .iter()
            .filter(|t| t.sampler_map == Some(map_slot))
            .map(|t| t.node)
            .collect();
        let profile = sampler_core_bridge::preparation_profile(host).map_err(preparation)?;
        let map = data
            .maps()
            .iter()
            .find(|map| map.id() == definition.map)
            .ok_or(JobError::State)?;
        let mut zones = Vec::with_capacity(map.zones().len());
        for zone in map.zones() {
            let sample = data
                .samples()
                .iter()
                .find(|s| s.id() == zone.sample())
                .ok_or(JobError::State)?;
            let shape = snapshot
                .assets()
                .get(sample.pcm(), AssetEncoding::PcmF32LeV1)
                .map_err(preparation)?
                .pcm_shape()
                .ok_or(JobError::State)?;
            let geometry =
                sampler_core_bridge::source_geometry(shape, zone.settings().region(), profile)
                    .map_err(preparation)?;
            zones.push(Source {
                sample: sample.id(),
                start: geometry.source_region().start(),
                rate: shape.rate().as_device_rate(),
            });
        }
        samplers.push(Sampler { nodes, zones });
    }
    Ok(samplers)
}

impl Audition {
    /// Current source frames of sounding sampler voices, including release fades.
    pub fn sample_positions(&self) -> impl Iterator<Item = (SampleId, SampleFrame)> + '_ {
        self.samplers.iter().flat_map(move |sampler| {
            sampler.nodes.iter().filter_map(move |node| {
                let (cursor, frame) = self.stream.sampler_position(*node)?;
                let zone = sampler.zones.get(cursor.zone_index())?;
                let offset = u64::from(frame.as_u32()) * u64::from(zone.rate.as_u32())
                    / u64::from(self.rate.as_u32());
                Some((zone.sample, SampleFrame::new(zone.start.as_u64() + offset)))
            })
        })
    }
}

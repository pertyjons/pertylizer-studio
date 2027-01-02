//! Bounds the prepared sample data.
use super::*;
use perty_project::assets::{
    AssetEncoding, AssetId, PcmPreparationGeometry, PcmPreparationProfile,
};
use perty_project::sampling::{SampleFrame, SampleRegion};

/// Borrowed upper bound over every unique prepared PCM image across samplers,
/// sample-backed oscillators, and sample-backed convolvers, checked before any
/// decoding or staging allocation. Counts interleaved f32 payload bytes.
pub(super) fn check_pcm_upper_bound(
    input: ProjectBindings<'_>,
    limit: PreparedBytes,
    profile: PcmPreparationProfile,
) -> Result<()> {
    let data = input.snapshot.document().data();
    let mut seen: Vec<(AssetId, PcmPreparationGeometry)> = Vec::new();
    let mut total = 0u64;

    let mut charge = |sample_id: perty_project::identity::SampleId,
                      region: Option<SampleRegion>,
                      widen_same_rate: bool,
                      resample: bool|
     -> Result<()> {
        let Some(sample) = data.sampling.samples().iter().find(|s| s.id() == sample_id) else {
            return Ok(());
        };
        let asset = input
            .snapshot
            .assets()
            .get(sample.pcm(), AssetEncoding::PcmF32LeV1)
            .map_err(|_| sampler_core_bridge::BridgeError::Unsupported("project PCM asset"))?;
        let shape = asset
            .pcm_shape()
            .ok_or(sampler_core_bridge::BridgeError::Unsupported(
                "project PCM shape",
            ))?;
        let effective = match region {
            Some(crop) => {
                crop.validate_source(shape.frames())
                    .map_err(|_| sampler_core_bridge::BridgeError::Unsupported("sample region"))?;
                crop
            }
            None => SampleRegion::new(
                SampleFrame::new(0),
                SampleFrame::new(shape.frames().as_u64()),
            )
            .map_err(|_| sampler_core_bridge::BridgeError::Unsupported("full source region"))?,
        };
        let geometry = if !resample {
            let native_profile =
                PcmPreparationProfile::linear_clamped_v1(shape.rate().as_device_rate())
                    .map_err(sampler_core_bridge::BridgeError::from)?;
            PcmPreparationGeometry::for_source(shape, effective, native_profile)
                .map_err(sampler_core_bridge::BridgeError::from)?
        } else if widen_same_rate {
            sampler_core_bridge::source_geometry(shape, effective, profile)?
        } else {
            PcmPreparationGeometry::for_source(shape, effective, profile)
                .map_err(sampler_core_bridge::BridgeError::from)?
        };
        let key = (sample.pcm(), geometry);
        if seen.contains(&key) {
            return Ok(());
        }
        seen.push(key);
        let bytes = u64::try_from(geometry.frames().as_usize())
            .ok()
            .and_then(|frames| frames.checked_mul(u64::from(shape.channels().as_u32())))
            .and_then(|values| values.checked_mul(size_of::<f32>() as u64))
            .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
        total = total
            .checked_add(bytes)
            .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
        Ok(())
    };

    for binding in input.iter() {
        let instance = binding?.instance;
        for node in &instance.patch.graph.nodes {
            match &node.definition {
                NodeDefinition::Sampler(sampler) => {
                    if let Some(map) = data.sampling.maps().iter().find(|m| m.id() == sampler.map) {
                        for zone in map.zones() {
                            charge(zone.sample(), Some(zone.settings().region()), true, true)?;
                        }
                    }
                }
                NodeDefinition::GranularOsc(g) => {
                    if let perty_project::native::GranularSource::Sample {
                        sample, region, ..
                    } = g.source
                    {
                        charge(sample, region, false, true)?;
                    }
                }
                NodeDefinition::WavetableOscillator(w) => {
                    if let perty_project::native::WavetableSource::Sample { sample, .. } = w.source
                    {
                        charge(sample, None, false, false)?;
                    }
                }
                _ => {}
            }
        }
        for node in instance.channel.inserts.active_nodes() {
            if let NodeDefinition::Convolver(c) = &node.definition
                && let perty_project::native::IrSource::Sample { sample, region, .. } = c.source
            {
                charge(sample, region, false, true)?;
            }
        }
    }
    for node in data
        .returns
        .iter()
        .flat_map(|bus| bus.effects.active_nodes())
        .chain(data.master.effects.active_nodes())
    {
        if let NodeDefinition::Convolver(c) = &node.definition
            && let perty_project::native::IrSource::Sample { sample, region, .. } = c.source
        {
            charge(sample, region, false, true)?;
        }
    }

    if total > limit.get() {
        return Err(Fault::ProjectPcmUpperBound {
            required: PreparedBytes::measured(total),
            limit,
        });
    }
    Ok(())
}

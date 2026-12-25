//! Bounds the prepared sample data.
use super::*;

fn references_sample(
    input: ProjectBindings<'_>,
    sample: perty_project::identity::SampleId,
) -> Result<bool> {
    let data = input.snapshot.document().data();
    for binding in input.iter() {
        for node in &binding?.instance.patch.graph.nodes {
            if let NodeDefinition::Sampler(sampler) = &node.definition
                && let Some(map) = data
                    .sampling
                    .maps()
                    .iter()
                    .find(|map| map.id() == sampler.map)
                && map.zones().iter().any(|zone| zone.sample() == sample)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Borrowed upper bound over identical-rate unique full-source images and
/// differing-rate authored zone images in sampler maps.
/// Inactive samplers may overcharge; this is deliberately checked before any
/// decoding or staging allocation. PCM Arc bodies belong to the backing quote,
/// whereas this material limit counts only interleaved f32 payload bytes.
pub(super) fn check_pcm_upper_bound(
    input: ProjectBindings<'_>,
    limit: PreparedBytes,
    profile: perty_project::assets::PcmPreparationProfile,
) -> Result<()> {
    use perty_project::assets::AssetEncoding;
    let data = input.snapshot.document().data();
    let mut total = 0u64;
    for (index, sample) in data.sampling.samples().iter().enumerate() {
        if !references_sample(input, sample.id())? {
            continue;
        }
        let mut duplicate = false;
        for previous in &data.sampling.samples()[..index] {
            if previous.pcm() == sample.pcm() && references_sample(input, previous.id())? {
                duplicate = true;
                break;
            }
        }
        if duplicate {
            continue;
        }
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
        if shape.rate().as_device_rate() != profile.rate() {
            // Differing-rate crops need independent images. Counting every
            // authored zone is conservative even when equal crops later share
            // a cache image or equal prepared bytes merge globally.
            for binding in input.iter() {
                for node in &binding?.instance.patch.graph.nodes {
                    let NodeDefinition::Sampler(sampler) = &node.definition else {
                        continue;
                    };
                    let Some(map) = data
                        .sampling
                        .maps()
                        .iter()
                        .find(|map| map.id() == sampler.map)
                    else {
                        continue;
                    };
                    for zone in map.zones() {
                        let Some(zone_source) = data
                            .sampling
                            .samples()
                            .iter()
                            .find(|source| source.id() == zone.sample())
                        else {
                            continue;
                        };
                        if zone_source.pcm() != sample.pcm() {
                            continue;
                        }
                        let geometry = sampler_core_bridge::source_geometry(
                            shape,
                            zone.settings().region(),
                            profile,
                        )?;
                        let bytes = u64::try_from(geometry.frames().as_usize())
                            .ok()
                            .and_then(|frames| {
                                frames.checked_mul(u64::from(shape.channels().as_u32()))
                            })
                            .and_then(|values| values.checked_mul(4))
                            .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
                        total = total
                            .checked_add(bytes)
                            .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
                    }
                }
            }
            continue;
        }
        let bytes = shape
            .frames()
            .as_u64()
            .checked_mul(u64::from(shape.channels().as_u32()))
            .and_then(|n| n.checked_mul(size_of::<f32>() as u64))
            .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
        total = total
            .checked_add(bytes)
            .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
    }
    if total > limit.get() {
        return Err(Fault::ProjectPcmUpperBound {
            required: PreparedBytes::measured(total),
            limit,
        });
    }
    Ok(())
}

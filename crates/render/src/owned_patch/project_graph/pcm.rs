//! Bounds the prepared sample data.
use super::*;
use perty_project::assets::{
    AssetEncoding, PcmPreparationGeometry, PcmPreparationProfile, PcmShape,
};
use perty_project::identity::SampleId;
use perty_project::sampling::{SampleFrame, SampleRegion};

fn references_sample(input: ProjectBindings<'_>, sample: SampleId) -> Result<bool> {
    let data = input.snapshot.document().data();
    for binding in input.iter() {
        let instance = binding?.instance;
        for node in &instance.patch.graph.nodes {
            match &node.definition {
                NodeDefinition::Sampler(sampler) => {
                    if let Some(map) = data
                        .sampling
                        .maps()
                        .iter()
                        .find(|map| map.id() == sampler.map)
                        && map.zones().iter().any(|zone| zone.sample() == sample)
                    {
                        return Ok(true);
                    }
                }
                NodeDefinition::GranularOsc(g) => {
                    if matches!(
                        g.source,
                        perty_project::native::GranularSource::Sample { sample: s, .. } if s == sample
                    ) {
                        return Ok(true);
                    }
                }
                NodeDefinition::WavetableOscillator(w) => {
                    if matches!(
                        w.source,
                        perty_project::native::WavetableSource::Sample { sample: s, .. } if s == sample
                    ) {
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        for node in instance.channel.inserts.active_nodes() {
            if let NodeDefinition::Convolver(c) = &node.definition
                && matches!(
                    c.source,
                    perty_project::native::IrSource::Sample { sample: s, .. } if s == sample
                )
            {
                return Ok(true);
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
            && matches!(
                c.source,
                perty_project::native::IrSource::Sample { sample: s, .. } if s == sample
            )
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn effective_region(shape: PcmShape, region: Option<SampleRegion>) -> Result<SampleRegion> {
    match region {
        Some(crop) => {
            crop.validate_source(shape.frames())
                .map_err(|_| sampler_core_bridge::BridgeError::Unsupported("sample region"))?;
            Ok(crop)
        }
        None => SampleRegion::new(
            SampleFrame::new(0),
            SampleFrame::new(shape.frames().as_u64()),
        )
        .map_err(|_| sampler_core_bridge::BridgeError::Unsupported("full source region").into()),
    }
}

fn geometry_bytes(shape: PcmShape, geometry: PcmPreparationGeometry) -> Result<u64> {
    u64::try_from(geometry.frames().as_usize())
        .ok()
        .and_then(|frames| frames.checked_mul(u64::from(shape.channels().as_u32())))
        .and_then(|values| values.checked_mul(size_of::<f32>() as u64))
        .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))
}

fn raw_shape_bytes(shape: PcmShape) -> Result<u64> {
    shape
        .frames()
        .as_u64()
        .checked_mul(u64::from(shape.channels().as_u32()))
        .and_then(|n| n.checked_mul(size_of::<f32>() as u64))
        .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))
}

fn add_bytes(total: &mut u64, bytes: u64) -> Result<()> {
    *total = total
        .checked_add(bytes)
        .ok_or(Fault::Overflow("project prepared PCM payload upper bound"))?;
    Ok(())
}

/// Borrowed upper bound over identical-rate unique full-source images and
/// differing-rate authored zone/region images across samplers, sample-backed
/// oscillators, and sample-backed convolvers, checked before any decoding or
/// staging allocation (zero heap allocations). Counts interleaved f32 payload bytes.
pub(super) fn check_pcm_upper_bound(
    input: ProjectBindings<'_>,
    limit: PreparedBytes,
    profile: PcmPreparationProfile,
) -> Result<()> {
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
        let matches_pcm = |sample_id: SampleId| -> bool {
            data.sampling
                .samples()
                .iter()
                .find(|source| source.id() == sample_id)
                .is_some_and(|source| source.pcm() == sample.pcm())
        };
        if shape.rate().as_device_rate() != profile.rate() {
            // Differing-rate crops need independent resampled images. Counting every
            // authored reference is conservative even when equal crops later share
            // a cache image or equal prepared bytes merge globally.
            let mut wavetable_counted = false;
            for binding in input.iter() {
                let instance = binding?.instance;
                for node in &instance.patch.graph.nodes {
                    match &node.definition {
                        NodeDefinition::Sampler(sampler) => {
                            let Some(map) = data
                                .sampling
                                .maps()
                                .iter()
                                .find(|map| map.id() == sampler.map)
                            else {
                                continue;
                            };
                            for zone in map.zones() {
                                if !matches_pcm(zone.sample()) {
                                    continue;
                                }
                                let geometry = sampler_core_bridge::source_geometry(
                                    shape,
                                    zone.settings().region(),
                                    profile,
                                )?;
                                add_bytes(&mut total, geometry_bytes(shape, geometry)?)?;
                            }
                        }
                        NodeDefinition::GranularOsc(g) => {
                            if let perty_project::native::GranularSource::Sample {
                                sample: s,
                                region,
                                ..
                            } = g.source
                                && matches_pcm(s)
                            {
                                let effective = effective_region(shape, region)?;
                                let geometry =
                                    PcmPreparationGeometry::for_source(shape, effective, profile)
                                        .map_err(sampler_core_bridge::BridgeError::from)?;
                                add_bytes(&mut total, geometry_bytes(shape, geometry)?)?;
                            }
                        }
                        NodeDefinition::WavetableOscillator(w) => {
                            if let perty_project::native::WavetableSource::Sample {
                                sample: s, ..
                            } = w.source
                                && matches_pcm(s)
                                && !wavetable_counted
                            {
                                wavetable_counted = true;
                                add_bytes(&mut total, raw_shape_bytes(shape)?)?;
                            }
                        }
                        _ => {}
                    }
                }
                for node in instance.channel.inserts.active_nodes() {
                    if let NodeDefinition::Convolver(c) = &node.definition
                        && let perty_project::native::IrSource::Sample {
                            sample: s, region, ..
                        } = c.source
                        && matches_pcm(s)
                    {
                        let effective = effective_region(shape, region)?;
                        let geometry =
                            PcmPreparationGeometry::for_source(shape, effective, profile)
                                .map_err(sampler_core_bridge::BridgeError::from)?;
                        add_bytes(&mut total, geometry_bytes(shape, geometry)?)?;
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
                    && let perty_project::native::IrSource::Sample {
                        sample: s, region, ..
                    } = c.source
                    && matches_pcm(s)
                {
                    let effective = effective_region(shape, region)?;
                    let geometry = PcmPreparationGeometry::for_source(shape, effective, profile)
                        .map_err(sampler_core_bridge::BridgeError::from)?;
                    add_bytes(&mut total, geometry_bytes(shape, geometry)?)?;
                }
            }
            continue;
        }
        add_bytes(&mut total, raw_shape_bytes(shape)?)?;
    }
    if total > limit.get() {
        return Err(Fault::ProjectPcmUpperBound {
            required: PreparedBytes::measured(total),
            limit,
        });
    }
    Ok(())
}

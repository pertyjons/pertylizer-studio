//! Prepares sample data and maps shared by samplers.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BankPcmKey {
    pub(super) source: AssetId,
    pub(super) geometry: PcmPreparationGeometry,
}

pub(super) struct StagedPcm {
    pub(super) source: CanonicalAssetLease,
    pub(super) geometry: PcmPreparationGeometry,
}

/// Prepared sampler resources only; no synthetic voice or admission certificate.
#[derive(Debug)]
pub struct SamplerContent {
    pub map: SampleMap,
    pub kind: IrNodeKind,
    pub tuning: PreparedTuning,
    pub requirements: SelectionRequirements,
}

fn decode_pcm_sample(
    lease: &CanonicalAssetLease,
    geometry: PcmPreparationGeometry,
    region: perty_project::sampling::SampleRegion,
    channels: ChannelLayout,
    rate: perty_engine::quantities::SampleRate,
    resample: bool,
) -> Result<PreparedSample> {
    let asset = lease.asset();
    let shape = asset
        .pcm_shape()
        .ok_or(BridgeError::Unsupported("PCM shape"))?;
    let key = BankPcmKey {
        source: asset.id(),
        geometry,
    };
    if let Some(cached) = shared::find(key)
        && cached.rate() == rate
    {
        return Ok(cached);
    }
    let frames = if !resample || shape.rate().as_device_rate() == geometry.profile().rate() {
        let bytes = asset
            .bytes()
            .get(24..)
            .ok_or(BridgeError::Unsupported("PCM payload"))?;
        let (samples, remainder) = bytes.as_chunks::<4>();
        if !remainder.is_empty() {
            return Err(BridgeError::Unsupported("PCM scalar alignment"));
        }
        let ch = shape.channels().as_u32() as usize;
        let start = usize::try_from(region.start().as_u64())
            .ok()
            .and_then(|f| f.checked_mul(ch))
            .ok_or(BridgeError::Unsupported("sample region overflow"))?;
        let end = usize::try_from(region.end().as_u64())
            .ok()
            .and_then(|f| f.checked_mul(ch))
            .ok_or(BridgeError::Unsupported("sample region overflow"))?;
        let slice = samples
            .get(start..end)
            .ok_or(BridgeError::Unsupported("sample region bounds"))?;
        slice
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect()
    } else {
        let prepared = prepare_derived_pcm(lease, geometry.source_region(), geometry.profile())?;
        let (_source, actual_geometry, frames) = prepared.into_parts();
        if actual_geometry != geometry {
            return Err(BridgeError::Unsupported("changed PCM geometry"));
        }
        frames
    };
    let prepared = checked(
        PreparedSample::prepare(frames, channels, rate),
        "prepared PCM",
    )?;
    if resample {
        shared::keep(key, &prepared);
    }
    Ok(prepared)
}

/// One capture's unique decoded PCM under an explicit payload-byte limit.
/// Failed preparation never commits partial sample/cache entries.
pub struct SamplerResourceBank {
    pub(super) capture: ProjectSnapshot,
    pub(super) limit: PreparedBytes,
    pub(super) used: PreparedBytes,
    pub(super) samples: Vec<PreparedSample>,
    pub(super) assets: Vec<(BankPcmKey, SampleRef)>,
}

impl SamplerResourceBank {
    pub fn new(capture: &ProjectSnapshot, limit: PreparedBytes) -> Self {
        shared::forget_unused();
        Self {
            capture: capture.clone(),
            limit,
            used: PreparedBytes::NONE,
            samples: Vec::new(),
            assets: Vec::new(),
        }
    }
    pub fn samples(&self) -> &[PreparedSample] {
        &self.samples
    }
    pub const fn used(&self) -> PreparedBytes {
        self.used
    }

    /// Prepare a single project sample (optionally cropped to `region` and optionally resampled to
    /// `host`'s sample rate) for asset-backed oscillators and convolvers.
    ///
    /// Pass `resample = false` for cycle-indexed wavetable assets so single-cycle frame boundaries
    /// stay exact regardless of host sample rate.
    pub fn prepare_sample(
        &mut self,
        sample_id: perty_project::identity::SampleId,
        region: Option<perty_project::sampling::SampleRegion>,
        host: HostProfile,
        resample: bool,
    ) -> Result<(SampleRef, ChannelLayout, u32)> {
        let snapshot = &self.capture;
        let data = snapshot.document().data();
        let source = data
            .sampling
            .samples()
            .iter()
            .find(|sample| sample.id() == sample_id)
            .ok_or(BridgeError::Unsupported("sample identity"))?;
        let asset = checked(
            snapshot
                .assets()
                .get(source.pcm(), AssetEncoding::PcmF32LeV1),
            "PCM asset",
        )?;
        let shape = asset
            .pcm_shape()
            .ok_or(BridgeError::Unsupported("PCM shape"))?;
        let channels = match shape.channels().as_u32() {
            1 => ChannelLayout::Mono,
            2 => ChannelLayout::Stereo,
            _ => return Err(BridgeError::Unsupported("source channels")),
        };
        let effective_region = match region {
            Some(crop) => {
                crop.validate_source(shape.frames())
                    .map_err(|_| BridgeError::Unsupported("sample region"))?;
                crop
            }
            None => checked(
                perty_project::sampling::SampleRegion::new(
                    perty_project::sampling::SampleFrame::new(0),
                    perty_project::sampling::SampleFrame::new(shape.frames().as_u64()),
                ),
                "full source region",
            )?,
        };
        let profile = if resample {
            preparation_profile(host)?
        } else {
            PcmPreparationProfile::linear_clamped_v1(shape.rate().as_device_rate())?
        };
        let geometry = PcmPreparationGeometry::for_source(shape, effective_region, profile)?;
        let frame_count = checked(
            u32::try_from(geometry.frames().as_usize()),
            "Core PCM frame count",
        )?;
        let cache_key = BankPcmKey {
            source: source.pcm(),
            geometry,
        };
        if let Some(&(_, index)) = self.assets.iter().find(|(key, _)| *key == cache_key) {
            return Ok((index, channels, frame_count));
        }
        let payload = u64::try_from(geometry.frames().as_usize())
            .ok()
            .and_then(|frames| frames.checked_mul(u64::from(shape.channels().as_u32())))
            .and_then(|values| values.checked_mul(4))
            .ok_or(BridgeError::Unsupported("PCM size overflow"))?;
        let total_bytes = self
            .used
            .get()
            .checked_add(payload)
            .ok_or(BridgeError::Unsupported("PCM aggregate overflow"))?;
        if total_bytes > self.limit.get() {
            return Err(BridgeError::Unsupported("PCM decode budget"));
        }
        let index = SampleRef::new(checked(
            u32::try_from(self.samples.len()),
            "sample table size",
        )?);
        let lease = checked(
            snapshot
                .assets()
                .lease(source.pcm(), AssetEncoding::PcmF32LeV1),
            "PCM asset lease",
        )?;
        let sample = decode_pcm_sample(
            &lease,
            geometry,
            effective_region,
            channels,
            host.capabilities().sample_rate(),
            resample,
        )?;
        self.samples.push(sample);
        self.assets.push((cache_key, index));
        self.used = PreparedBytes::measured(total_bytes);
        Ok((index, channels, frame_count))
    }
    pub fn prepare(
        &mut self,
        node: &SamplerDefinition,
        tuning: &TuningDefinition,
        host: HostProfile,
    ) -> Result<SamplerContent> {
        let snapshot = &self.capture;
        let data = snapshot.document().data();
        let map = data
            .sampling
            .maps()
            .iter()
            .find(|map| map.id() == node.map)
            .ok_or(BridgeError::Unsupported("map identity"))?;
        if map.selection() != ZoneSelection::FirstMatch || map.zones().is_empty() {
            return Err(BridgeError::Unsupported("empty map or selection policy"));
        }
        let node_fine = checked(
            Cents::new(node.fine_tune.as_cents().as_f32()),
            "node fine tuning outside Core domain",
        )?;
        let profile = preparation_profile(host)?;
        let mut assets = Vec::new();
        let mut leases = Vec::new();
        let mut total_bytes = self.used.get();
        let mut zones = Vec::new();
        for authored in map.zones() {
            let source = data
                .sampling
                .samples()
                .iter()
                .find(|sample| sample.id() == authored.sample())
                .ok_or(BridgeError::Unsupported("sample identity"))?;
            let asset = checked(
                snapshot
                    .assets()
                    .get(source.pcm(), AssetEncoding::PcmF32LeV1),
                "PCM asset",
            )?;
            let shape = asset
                .pcm_shape()
                .ok_or(BridgeError::Unsupported("PCM shape"))?;
            let geometry = source_geometry(shape, authored.settings().region(), profile)?;
            let cache_key = BankPcmKey {
                source: source.pcm(),
                geometry,
            };
            let sample = if let Some(&(_, index)) = self
                .assets
                .iter()
                .chain(&assets)
                .find(|(key, _)| *key == cache_key)
            {
                index
            } else {
                let payload = u64::try_from(geometry.frames().as_usize())
                    .ok()
                    .and_then(|frames| frames.checked_mul(u64::from(shape.channels().as_u32())))
                    .and_then(|values| values.checked_mul(4))
                    .ok_or(BridgeError::Unsupported("PCM size overflow"))?;
                total_bytes = total_bytes
                    .checked_add(payload)
                    .ok_or(BridgeError::Unsupported("PCM aggregate overflow"))?;
                if total_bytes > self.limit.get() {
                    return Err(BridgeError::Unsupported("PCM decode budget"));
                }
                if !matches!(shape.channels().as_u32(), 1 | 2) {
                    return Err(BridgeError::Unsupported("source channels"));
                }
                let count = self
                    .samples
                    .len()
                    .checked_add(leases.len())
                    .ok_or(BridgeError::Unsupported("sample table overflow"))?;
                let index = SampleRef::new(checked(u32::try_from(count), "sample table size")?);
                assets.push((cache_key, index));
                let lease = checked(
                    snapshot
                        .assets()
                        .lease(source.pcm(), AssetEncoding::PcmF32LeV1),
                    "PCM asset lease",
                )?;
                leases.push(StagedPcm {
                    source: lease,
                    geometry,
                });
                index
            };
            let playback = derived_region(geometry.project_region(authored.settings().region())?)?;
            let settings = authored.settings();
            let fine = checked(
                Cents::new(settings.fine_tune().as_cents().as_f32()),
                "zone fine tuning outside Core domain",
            )?;
            let velocity = |value: perty_project::sampling::SampleVelocity| {
                checked(
                    Velocity::new(value.as_unit().as_normalized().as_f32()),
                    "velocity range",
                )
            };
            let mut zone = SampleZone::new(sample, settings.root_key(), playback)
                .selected_by_keys(settings.keys())
                .selected_by_velocities(checked(
                    VelocityRange::new(
                        velocity(settings.velocities().low())?,
                        velocity(settings.velocities().high())?,
                    ),
                    "velocity range",
                )?)
                .tuned_by(fine)
                .at_gain(settings.gain().as_gain());
            if let Some(looping) = settings.loop_region() {
                let projected = geometry.project_region(looping.region())?;
                let mut loop_region = checked(
                    LoopRegion::new(
                        derived_frame(projected.start())?,
                        derived_frame(projected.end())?,
                        playback,
                    ),
                    "loop region",
                )?;
                if looping.crossfade().as_u64() != 0 {
                    let mut crossfade =
                        derived_frame(geometry.project_length(looping.crossfade())?)?;
                    // Rounding to another rate can take half a loop one frame past half.
                    if looping.crossfade().as_u64() <= looping.region().length().as_u64() / 2 {
                        let frames = loop_region.end().as_u32() - loop_region.start().as_u32();
                        crossfade = crossfade.min(SampleFrame::new(frames / 2));
                    }
                    loop_region =
                        checked(loop_region.with_crossfade(crossfade), "loop crossfade law")?;
                }
                zone = zone.looping(loop_region);
            }
            zones.push(zone);
        }
        let map = SampleMap::first_match(zones);
        let req = checked(SelectionRequirements::for_map(&map), "selector preflight")?;
        let prepared_tuning = prepare_tuning(tuning)?;
        let mut decoded = Vec::new();
        for staged in leases {
            let shape = staged
                .source
                .asset()
                .pcm_shape()
                .ok_or(BridgeError::Unsupported("PCM shape"))?;
            let channels = if shape.channels().as_u32() == 1 {
                ChannelLayout::Mono
            } else {
                ChannelLayout::Stereo
            };
            let sample = decode_pcm_sample(
                &staged.source,
                staged.geometry,
                staged.geometry.source_region(),
                channels,
                host.capabilities().sample_rate(),
                true,
            )?;
            decoded.push(sample);
        }
        let kind = IrNodeKind::Sampler {
            map: SampleMapRef::new(0),
            pitch_tracking: if node.pitch_tracking {
                PitchTracking::Follow
            } else {
                PitchTracking::Fixed
            },
            fine_tune: node_fine,
            level: node.level.as_gain(),
            velocity_sensitivity: node.velocity_sensitivity.as_normalized(),
            start_offset: node.start_offset.as_normalized(),
            play_mode: node.play_mode,
            direction: node.direction,
        };
        // Nothing below can fail, so a refused sampler leaves the bank unchanged.
        self.samples.extend(decoded);
        self.assets.extend(assets);
        self.used = PreparedBytes::measured(total_bytes);
        Ok(SamplerContent {
            map,
            kind,
            tuning: prepared_tuning,
            requirements: req,
        })
    }
}

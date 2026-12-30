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
            let key =
                |note: perty_core::MidiNote| checked(MidiNote::new(note.as_u8()), "key range");
            let velocity = |value: perty_project::sampling::SampleVelocity| {
                checked(
                    Velocity::new(value.as_unit().as_normalized().as_f32()),
                    "velocity range",
                )
            };
            let mut zone = SampleZone::new(sample, key(settings.root_key())?, playback)
                .selected_by_keys(checked(
                    KeyRange::new(key(settings.keys().low())?, key(settings.keys().high())?),
                    "key range",
                )?)
                .selected_by_velocities(checked(
                    VelocityRange::new(
                        velocity(settings.velocities().low())?,
                        velocity(settings.velocities().high())?,
                    ),
                    "velocity range",
                )?)
                .tuned_by(fine)
                .at_gain(checked(
                    perty_engine::quantities::Gain::new(settings.gain().as_gain().as_f32()),
                    "zone gain",
                )?);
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
                    if matches!(
                        node.play_mode,
                        perty_project::choices::SamplerPlayMode::Loop
                    ) && matches!(
                        node.direction,
                        perty_project::choices::PlayDirection::PingPong
                    ) {
                        return Err(BridgeError::Unsupported("loop crossfade law"));
                    }
                    let projected_crossfade = geometry.project_length(looping.crossfade())?;
                    loop_region = checked(
                        loop_region.with_crossfade(derived_frame(projected_crossfade)?),
                        "loop crossfade law",
                    )?;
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
            let lease = staged.source;
            let geometry = staged.geometry;
            let asset = lease.asset();
            let shape = asset
                .pcm_shape()
                .ok_or(BridgeError::Unsupported("PCM shape"))?;
            let key = BankPcmKey {
                source: asset.id(),
                geometry,
            };
            let sample = if let Some(sample) = shared::find(key) {
                sample
            } else {
                let frames = if shape.rate().as_device_rate() == geometry.profile().rate() {
                    let bytes = asset
                        .bytes()
                        .get(24..)
                        .ok_or(BridgeError::Unsupported("PCM payload"))?;
                    let (samples, remainder) = bytes.as_chunks::<4>();
                    if !remainder.is_empty() {
                        return Err(BridgeError::Unsupported("PCM scalar alignment"));
                    }
                    samples
                        .iter()
                        .map(|bytes| f32::from_le_bytes(*bytes))
                        .collect()
                } else {
                    let prepared =
                        prepare_derived_pcm(&lease, geometry.source_region(), geometry.profile())?;
                    let (_source, actual_geometry, frames) = prepared.into_parts();
                    if actual_geometry != geometry {
                        return Err(BridgeError::Unsupported("changed PCM geometry"));
                    }
                    frames
                };
                let channels = if shape.channels().as_u32() == 1 {
                    ChannelLayout::Mono
                } else {
                    ChannelLayout::Stereo
                };
                let rate = host.capabilities().sample_rate();
                let sample = checked(
                    PreparedSample::prepare(frames, channels, rate),
                    "prepared PCM",
                )?;
                shared::keep(key, &sample);
                sample
            };
            decoded.push(sample);
        }
        let play_mode = match node.play_mode {
            perty_project::choices::SamplerPlayMode::OneShot => PlayMode::OneShot,
            perty_project::choices::SamplerPlayMode::Sustain => PlayMode::Sustain,
            perty_project::choices::SamplerPlayMode::Loop => PlayMode::Loop,
        };
        let direction = match node.direction {
            perty_project::choices::PlayDirection::Forward => PlayDirection::Forward,
            perty_project::choices::PlayDirection::Reverse => PlayDirection::Reverse,
            perty_project::choices::PlayDirection::PingPong => PlayDirection::PingPong,
        };
        let kind = IrNodeKind::Sampler {
            map: SampleMapRef::new(0),
            pitch_tracking: if node.pitch_tracking {
                PitchTracking::Follow
            } else {
                PitchTracking::Fixed
            },
            fine_tune: node_fine,
            level: checked(Amplitude::new(node.level.as_gain().as_f32()), "node level")?,
            velocity_sensitivity: checked(
                NormalizedValue::new(node.velocity_sensitivity.as_normalized().as_f32()),
                "velocity sensitivity",
            )?,
            start_offset: checked(
                NormalizedValue::new(node.start_offset.as_normalized().as_f32()),
                "start offset",
            )?,
            play_mode,
            direction,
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

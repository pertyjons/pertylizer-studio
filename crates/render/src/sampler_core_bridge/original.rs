//! Frozen ea7c476a bank/cache/preparation; imports/type/visibility adapters only.
use super::*;
use std::collections::BTreeMap;
pub(crate) struct OriginalSamplerResourceBank {
    capture: ProjectSnapshot,
    limit: PreparedBytes,
    used: PreparedBytes,
    samples: Vec<PreparedSample>,
    assets: BTreeMap<AssetId, SampleRef>,
}
impl OriginalSamplerResourceBank {
    pub fn new(capture: &ProjectSnapshot, limit: PreparedBytes) -> Self {
        Self {
            capture: capture.clone(),
            limit,
            used: PreparedBytes::NONE,
            samples: Vec::new(),
            assets: BTreeMap::new(),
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
        let mut assets = BTreeMap::<AssetId, SampleRef>::new();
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
            let sample = if let Some(index) = self
                .assets
                .get(&source.pcm())
                .or_else(|| assets.get(&source.pcm()))
            {
                *index
            } else {
                let lease = checked(
                    snapshot
                        .assets()
                        .lease(source.pcm(), AssetEncoding::PcmF32LeV1),
                    "PCM asset lease",
                )?;
                let shape = lease
                    .asset()
                    .pcm_shape()
                    .ok_or(BridgeError::Unsupported("PCM shape"))?;
                let payload = shape
                    .frames()
                    .as_u64()
                    .checked_mul(u64::from(shape.channels().as_u32()))
                    .and_then(|samples| samples.checked_mul(4))
                    .ok_or(BridgeError::Unsupported("PCM size overflow"))?;
                total_bytes = total_bytes
                    .checked_add(payload)
                    .ok_or(BridgeError::Unsupported("PCM aggregate overflow"))?;
                if total_bytes > self.limit.get() {
                    return Err(BridgeError::Unsupported("PCM decode budget"));
                }
                let rate = checked(
                    SampleRate::new(shape.rate().as_device_rate().as_f32()),
                    "source rate",
                )?;
                if rate != host.capabilities().sample_rate() {
                    return Err(BridgeError::Unsupported("source rate mismatch"));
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
                assets.insert(source.pcm(), index);
                leases.push(lease);
                index
            };
            if self
                .samples
                .get(sample.index())
                .is_some_and(|pcm| pcm.rate() != host.capabilities().sample_rate())
            {
                return Err(BridgeError::Unsupported("source rate mismatch"));
            }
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
            let mut zone = SampleZone::new(
                sample,
                key(settings.root_key())?,
                region(settings.region())?,
            )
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
                if looping.crossfade().as_u64() != 0 {
                    return Err(BridgeError::Unsupported("loop crossfade law"));
                }
                zone = zone.looping(checked(
                    LoopRegion::new(
                        frame(looping.region().start())?,
                        frame(looping.region().end())?,
                        region(settings.region())?,
                    ),
                    "loop region",
                )?);
            }
            zones.push(zone);
        }
        let map = SampleMap::first_match(zones);
        let req = checked(SelectionRequirements::for_map(&map), "selector preflight")?;
        let prepared_tuning = prepare_tuning(tuning)?;
        let mut decoded = Vec::new();
        decoded
            .try_reserve_exact(leases.len())
            .map_err(|source| BridgeError::Allocation {
                what: "PCM staging",
                source,
            })?;
        self.samples
            .try_reserve_exact(leases.len())
            .map_err(|source| BridgeError::Allocation {
                what: "PCM bank",
                source,
            })?;
        for lease in leases {
            let asset = lease.asset();
            let shape = asset
                .pcm_shape()
                .ok_or(BridgeError::Unsupported("PCM shape"))?;
            let bytes = asset
                .bytes()
                .get(24..)
                .ok_or(BridgeError::Unsupported("PCM payload"))?;
            let count = bytes.len() / 4;
            let mut frames = Vec::new();
            frames
                .try_reserve_exact(count)
                .map_err(|source| BridgeError::Allocation {
                    what: "PCM payload",
                    source,
                })?;
            let (samples, remainder) = bytes.as_chunks::<4>();
            if !remainder.is_empty() {
                return Err(BridgeError::Unsupported("PCM scalar alignment"));
            }
            for bytes in samples {
                frames.push(f32::from_le_bytes(*bytes));
            }
            let channels = if shape.channels().as_u32() == 1 {
                ChannelLayout::Mono
            } else {
                ChannelLayout::Stereo
            };
            let rate = checked(
                SampleRate::new(shape.rate().as_device_rate().as_f32()),
                "source rate",
            )?;
            decoded.push(checked(
                PreparedSample::prepare(frames, channels, rate),
                "prepared PCM",
            )?);
        }
        let play_mode = match node.play_mode {
            perty_project::choices::SamplerPlayMode::OneShot => PlayMode::OneShot,
            perty_project::choices::SamplerPlayMode::Sustain => PlayMode::Sustain,
            perty_project::choices::SamplerPlayMode::Loop => PlayMode::Loop,
        };
        let direction = match node.direction {
            perty_project::choices::PlayDirection::Forward => PlayDirection::Forward,
            _ => return Err(BridgeError::Unsupported("playback direction")),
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

impl OriginalSamplerResourceBank {
    pub(super) fn cache_records(&self) -> impl Iterator<Item = (AssetId, SampleRef)> + '_ {
        self.assets.iter().map(|(id, r)| (*id, *r))
    }
}

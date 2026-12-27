//! Local rings are drained on the arrangement worker, independently of Analyze's
//! telemetry producer. The renderer starts with one silent quantum of output.
use super::*;
use crate::owned_patch::jobs::ObservationTarget;
use perty_engine::{observe::SubscriptionId, quantities::Amplitude};
use perty_project::identity::TrackId;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StereoPeak([Option<Amplitude>; 2]);

impl Default for StereoPeak {
    fn default() -> Self {
        Self([Some(Amplitude::SILENT); 2])
    }
}

impl StereoPeak {
    pub const fn sides(self) -> [Option<Amplitude>; 2] {
        self.0
    }

    fn include(&mut self, pcm: &[f32]) {
        for frame in pcm.as_chunks::<2>().0 {
            for (peak, sample) in self.0.iter_mut().zip(frame) {
                *peak = peak.and_then(|old| {
                    let value = Amplitude::new(sample.abs()).ok()?;
                    Some(if value > old { value } else { old })
                });
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeterReading {
    pub peak: StereoPeak,
    pub tracks: std::sync::Arc<[TrackId]>,
}

/// Frame range is relative to the session output clock, including discarded
/// carry between ranges. Origin distinguishes successive passes of a loop.
#[derive(Clone, Debug, PartialEq)]
pub struct MeterInterval {
    pub origin: FrameCount,
    pub range: std::ops::Range<FrameCount>,
}
/// Peaks cover the union of the listed contiguous pass intervals.
#[derive(Clone, Debug, PartialEq)]
pub struct MixerLevels {
    pub intervals: Vec<MeterInterval>,
    pub master: StereoPeak,
    pub sources: BTreeMap<ObservationTarget, MeterReading>,
    pub unavailable: Option<String>,
}

struct Channel {
    handle: SubscriptionId,
    targets: Vec<ObservationTarget>,
    tracks: std::sync::Arc<[TrackId]>,
    peak: StereoPeak,
}

#[derive(Default)]
pub(super) struct Meters {
    channels: Vec<Channel>,
    unavailable: Option<String>,
    master: StereoPeak,
    // Bound a stalled display even for very short loop passes.
    intervals: [Option<MeterInterval>; 32],
    current: usize,
    fading: bool,
    gap: bool,
}

impl Meters {
    pub(super) fn prepare(
        host: &HostProfile,
        plan: &CompiledPlan,
        map: &ObservationMap,
    ) -> Result<(Self, ObservationSubscriptions), JobError> {
        let mut store = ObservationSubscriptions::prepare(host, plan).map_err(preparation)?;
        let mut channels = Vec::new();
        let limit = host
            .limits()
            .observation()
            .max_observation_taps()
            .get()
            .saturating_sub(2);
        for (target, slot) in map.targets() {
            if !matches!(
                target,
                ObservationTarget::InstrumentChannel { .. } | ObservationTarget::ReturnBus { .. }
            ) {
                continue;
            }
            if u32::try_from(channels.len()).map_or(true, |n| n >= limit)
                || !map
                    .metadata(target)
                    .is_some_and(|m| m.layout == ChannelLayout::Stereo && m.rate.factor() == 1)
            {
                return Err(preparation("Mixer tap capacity or layout unavailable"));
            }
            let handle = store.subscribe(plan, slot).map_err(preparation)?;
            let targets: Vec<_> = map
                .targets()
                .filter(|(_, s)| *s == slot)
                .map(|(t, _)| t.clone())
                .collect();
            let tracks = targets
                .iter()
                .filter_map(|t| match t {
                    ObservationTarget::TrackChannel { track } => Some(*track),
                    _ => None,
                })
                .collect();
            channels.push(Channel {
                tracks,
                handle,
                targets,
                peak: StereoPeak::default(),
            });
        }
        Ok((
            Self {
                channels,
                ..Self::default()
            },
            store,
        ))
    }

    fn clear(&mut self) {
        self.master = StereoPeak::default();
        for channel in &mut self.channels {
            channel.peak = StereoPeak::default();
        }
        self.intervals.fill(None);
        self.current = 0;
        self.fading = false;
        self.gap = false;
    }

    fn pull(&mut self, store: &mut ObservationSubscriptions, frames: usize, discard: bool) {
        let mut buf = [0.; QUANTUM_FRAMES as usize * 2];
        for channel in &mut self.channels {
            let Some(slice) = buf.get_mut(..frames.saturating_mul(2)) else {
                self.gap = true;
                continue;
            };
            if store.read(channel.handle, slice).is_none_or(|read| {
                read.ended
                    || read.dropped != FrameCount::ZERO
                    || read.frames.as_usize() != Some(frames)
            }) {
                self.gap = true;
            } else if !discard {
                channel.peak.include(slice);
            }
        }
    }

    fn snapshot(&self) -> Option<MixerLevels> {
        self.intervals.first()?.as_ref()?;
        let mut sources = BTreeMap::new();
        for channel in &self.channels {
            for target in &channel.targets {
                sources.insert(
                    target.clone(),
                    MeterReading {
                        peak: channel.peak,
                        tracks: channel.tracks.clone(),
                    },
                );
            }
        }
        Some(MixerLevels {
            intervals: self.intervals.iter().flatten().cloned().collect(),
            sources,
            master: self.master,
            unavailable: self
                .unavailable
                .clone()
                .or_else(|| self.gap.then(|| "Meter gap".to_owned())),
        })
    }
}

impl ArrangementPlayback {
    /// Enable before the first block, after optionally arming Analyze.
    pub fn enable_meters(&mut self) -> Result<(), JobError> {
        if self.audio_frames_pulled != 0 || self.pending_replacement.is_some() {
            return Err(JobError::State);
        }
        self.install_meters(Meters::prepare(&self.host, &self.plan, &self.observation));
        Ok(())
    }

    pub(super) fn install_meters(
        &mut self,
        prepared: Result<(Meters, ObservationSubscriptions), JobError>,
    ) {
        match prepared {
            Ok((meters, mut store)) => {
                if let Some(producer) = self
                    .observers
                    .as_mut()
                    .and_then(ObservationSubscriptions::detach_telemetry)
                {
                    store.attach_telemetry(producer);
                }
                self.observers = Some(store);
                self.meters = Some(meters);
            }
            Err(error) => {
                self.meters = Some(Meters {
                    unavailable: Some(error.to_string()),
                    ..Meters::default()
                });
            }
        }
    }

    /// Copy on the cold worker at display cadence. Retain peaks until delivery.
    pub fn mixer_levels(&self) -> Option<MixerLevels> {
        self.meters.as_ref()?.snapshot()
    }

    pub fn clear_mixer_levels(&mut self) {
        if let Some(meters) = &mut self.meters {
            meters.clear();
        }
    }

    pub(super) fn discard_meters(&mut self, frames: usize) {
        if let (Some(meters), Some(store)) = (&mut self.meters, &mut self.observers) {
            meters.pull(store, frames, true);
        }
    }

    pub(super) fn meter_chunk(&mut self, pcm: &[f32], fading: bool) {
        let Some(meters) = &mut self.meters else {
            return;
        };
        let start = FrameCount::new(self.audio_frames_pulled);
        let origin = FrameCount::new(self.active_origin_output);
        let frames = pcm.len() / 2;
        let end = FrameCount::new(
            self.audio_frames_pulled
                .saturating_add(u64::try_from(frames).unwrap_or(u64::MAX)),
        );
        if meters.fading != fading {
            meters.clear();
            meters.fading = fading;
        }
        let previous = meters
            .intervals
            .get(meters.current)
            .and_then(Option::as_ref);
        if previous.is_some_and(|last| last.origin != origin || last.range.end != start) {
            if meters.current + 1 == meters.intervals.len() {
                meters.clear();
                meters.gap = true;
            } else {
                meters.current += 1;
            }
        }
        if let Some(slot) = meters.intervals.get_mut(meters.current) {
            slot.get_or_insert(MeterInterval {
                origin,
                range: start..end,
            })
            .range
            .end = end;
        }
        meters.master.include(pcm);
        if fading {
            meters.gap = true;
        } else if self.audio_frames_pulled >= u64::from(QUANTUM_FRAMES)
            && let Some(store) = &mut self.observers
        {
            meters.pull(store, frames, false);
        }
    }
}

#[cfg(test)]
mod tests;

//! Local rings are drained on the arrangement worker, independently of Analyze's
//! telemetry producer. The renderer starts with one silent quantum of output.
use super::*;
use crate::owned_patch::jobs::ObservationTarget;
use perty_engine::{node::TapData, observe::SubscriptionId, quantities::Amplitude};
use perty_project::identity::{NodeId, TrackId};

#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct StereoPeak([Option<Amplitude>; 2]);

impl Default for StereoPeak {
    fn default() -> Self {
        Self([Some(Amplitude::SILENT); 2])
    }
}

impl StereoPeak {
    /// One peak for each side, or none where a sample was invalid.
    pub const fn new(sides: [Option<Amplitude>; 2]) -> Self {
        Self(sides)
    }

    pub const fn sides(self) -> [Option<Amplitude>; 2] {
        self.0
    }

    /// Keeps the louder side of each. An invalid side stays invalid.
    fn merge(&mut self, other: Self) {
        for (peak, next) in self.0.iter_mut().zip(other.0) {
            *peak = peak
                .zip(next)
                .map(|(old, new)| if new > old { new } else { old });
        }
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
#[must_use]
pub struct MeterReading {
    pub peak: StereoPeak,
    pub tracks: std::sync::Arc<[TrackId]>,
}

/// Frame range is relative to the session output clock, including discarded
/// carry between ranges. Origin distinguishes successive passes of a loop.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct MeterInterval {
    pub origin: FrameCount,
    pub range: std::ops::Range<FrameCount>,
}
/// Peaks cover the union of the listed contiguous pass intervals.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct MixerLevels {
    pub intervals: Vec<MeterInterval>,
    pub master: StereoPeak,
    pub sources: BTreeMap<ObservationTarget, MeterReading>,
    /// Peak gain reduction in decibels (non-negative) per active dynamics effect node.
    pub gain_reduction: BTreeMap<NodeId, f32>,
    /// Why channels and returns have no reading. Master is measured apart.
    pub unavailable: Option<String>,
    /// Frames are missing from the master reading as well.
    pub master_gap: bool,
}

impl MixerLevels {
    /// Joins the window that follows, so that a slow reader keeps every peak.
    /// The later window decides which sources exist.
    pub fn append(&mut self, next: &Self) {
        self.intervals.extend(next.intervals.iter().cloned());
        self.master.merge(next.master);
        self.master_gap |= next.master_gap;
        // A swap is the weakest reason. Missing capacity or frames outlast it.
        if next.unavailable.is_some() && self.unavailable.as_deref().is_none_or(|r| r == TRANSITION)
        {
            self.unavailable.clone_from(&next.unavailable);
        }
        let earlier = std::mem::replace(&mut self.sources, next.sources.clone());
        for (target, reading) in &mut self.sources {
            if let Some(old) = earlier.get(target) {
                reading.peak.merge(old.peak);
            }
        }
        let earlier_gr = std::mem::replace(&mut self.gain_reduction, next.gain_reduction.clone());
        for (node, gr) in &mut self.gain_reduction {
            if let Some(&old) = earlier_gr.get(node) {
                *gr = gr.max(old);
            }
        }
    }

    /// Keeps the master of a window whose channels belong to a replaced plan.
    pub fn retire_sources(&mut self) {
        self.sources.clear();
        self.gain_reduction.clear();
        self.unavailable
            .get_or_insert_with(|| TRANSITION.to_owned());
    }

    /// Says that earlier readings were dropped before anyone saw them.
    pub fn mark_gap(&mut self) {
        self.master_gap = true;
        if self.unavailable.as_deref().is_none_or(|r| r == TRANSITION) {
            self.unavailable = Some(GAP.to_owned());
        }
    }
}

const TRANSITION: &str = "Arrangement changing";
const GAP: &str = "Meter gap";

/// Meters for one plan, made before rendering so that installation cannot fail.
pub(super) struct Prepared {
    meters: Meters,
    store: Option<ObservationSubscriptions>,
}

struct Channel {
    handle: SubscriptionId,
    targets: Vec<ObservationTarget>,
    tracks: std::sync::Arc<[TrackId]>,
    peak: StereoPeak,
}

struct DynamicsMeter {
    handle: SubscriptionId,
    node: NodeId,
    peak_gr_db: f32,
    valid: bool,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Meters {
    channels: Vec<Channel>,
    dynamics: Vec<DynamicsMeter>,
    unavailable: Option<String>,
    /// Why the part of this window before a plan swap has no channels.
    carried: Option<String>,
    master: StereoPeak,
    // Bound a stalled display even for very short loop passes.
    intervals: [Option<MeterInterval>; 32],
    current: usize,
    /// The window holds a plan crossfade, which only the master can describe.
    transition: bool,
    /// Channel frames are missing.
    gap: bool,
    /// The window lost its beginning, master included.
    overflow: bool,
}

impl Meters {
    pub(super) fn prepare(
        host: &HostProfile,
        plan: &CompiledPlan,
        map: &ObservationMap,
        telemetry: Option<TapCount>,
    ) -> Prepared {
        match Self::subscribe(host, plan, map, telemetry) {
            Ok((meters, store)) => Prepared {
                meters,
                store: Some(store),
            },
            Err(error) => Prepared {
                meters: Self {
                    unavailable: Some(error.to_string()),
                    ..Self::default()
                },
                store: None,
            },
        }
    }

    fn subscribe(
        host: &HostProfile,
        plan: &CompiledPlan,
        map: &ObservationMap,
        telemetry: Option<TapCount>,
    ) -> Result<(Self, ObservationSubscriptions), JobError> {
        let mut store = ObservationSubscriptions::prepare(host, plan).map_err(preparation)?;
        let mut channels = Vec::new();
        let limit = host
            .limits()
            .observation()
            .max_observation_taps()
            .get()
            .saturating_sub(telemetry.map_or(0, TapCount::get));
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
        let mut dynamics = Vec::new();
        for (target, slot) in map.targets() {
            let ObservationTarget::GainReduction { node } = *target else {
                continue;
            };
            let used = channels.len().saturating_add(dynamics.len());
            if u32::try_from(used).map_or(true, |n| n >= limit) {
                break;
            }
            if !map.metadata(target).is_some_and(|m| {
                m.data == TapData::GainReduction
                    && m.layout == ChannelLayout::Mono
                    && m.rate.factor() == 1
            }) {
                continue;
            }
            if let Ok(handle) = store.subscribe(plan, slot) {
                dynamics.push(DynamicsMeter {
                    handle,
                    node,
                    peak_gr_db: 0.0,
                    valid: false,
                    failed: false,
                });
            }
        }
        Ok((
            Self {
                channels,
                dynamics,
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
        for meter in &mut self.dynamics {
            meter.peak_gr_db = 0.0;
            meter.valid = false;
            meter.failed = false;
        }
        self.intervals.fill(None);
        self.current = 0;
        self.carried = None;
        self.transition = false;
        self.gap = false;
        self.overflow = false;
    }

    /// Continues the unread window of the meters that these replace. Its channel
    /// peaks belong to the old plan, so only the master carries over.
    fn carry(&mut self, old: Self) {
        self.master = old.master;
        self.intervals = old.intervals;
        self.current = old.current;
        self.overflow = old.overflow;
        self.gap |= old.gap;
        if self.intervals.iter().any(Option::is_some) {
            self.carried = old.unavailable.or(old.carried);
        }
        self.transition = true;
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
        let mut mono_buf = [0.; QUANTUM_FRAMES as usize];
        for meter in &mut self.dynamics {
            let Some(slice) = mono_buf.get_mut(..frames) else {
                meter.failed = true;
                continue;
            };
            if store.read(meter.handle, slice).is_none_or(|read| {
                read.ended
                    || read.dropped != FrameCount::ZERO
                    || read.frames.as_usize() != Some(frames)
            }) {
                meter.failed = true;
            } else if !discard {
                meter.valid = true;
                for &sample in slice.iter() {
                    if sample.is_finite() && sample > meter.peak_gr_db {
                        meter.peak_gr_db = sample;
                    }
                }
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
        let gain_reduction = self
            .dynamics
            .iter()
            .filter(|meter| meter.valid && !meter.failed)
            .map(|meter| (meter.node, meter.peak_gr_db))
            .collect();
        Some(MixerLevels {
            intervals: self.intervals.iter().flatten().cloned().collect(),
            sources,
            gain_reduction,
            master: self.master,
            unavailable: self
                .unavailable
                .clone()
                .or_else(|| self.carried.clone())
                .or_else(|| (self.gap || self.overflow).then(|| GAP.to_owned()))
                .or_else(|| self.transition.then(|| TRANSITION.to_owned())),
            master_gap: self.overflow,
        })
    }
}

impl ArrangementPlayback {
    /// Enable before the first block, after optionally arming Analyze.
    pub fn enable_meters(&mut self) -> Result<(), JobError> {
        if self.audio_frames_pulled != 0
            || self.pending_replacement.is_some()
            || self.meters.is_some()
        {
            return Err(JobError::State);
        }
        self.install_meters(Meters::prepare(
            &self.host,
            &self.settings.plan,
            &self.observation,
            self.telemetry_taps,
        ));
        Ok(())
    }

    pub(super) fn install_meters(&mut self, prepared: Prepared) {
        let Prepared { mut meters, store } = prepared;
        if let Some(mut store) = store {
            if let Some(producer) = self
                .observers
                .as_mut()
                .and_then(ObservationSubscriptions::detach_telemetry)
            {
                store.attach_telemetry(producer);
            }
            self.observers = Some(store);
        }
        if let Some(old) = self.meters.take() {
            meters.carry(old);
        }
        self.meters = Some(meters);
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
        meters.transition |= fading;
        let previous = meters
            .intervals
            .get(meters.current)
            .and_then(Option::as_ref);
        if previous.is_some_and(|last| last.origin != origin || last.range.end != start) {
            if meters.current + 1 == meters.intervals.len() {
                let transition = meters.transition;
                let carried = meters.carried.take();
                meters.clear();
                meters.overflow = true;
                meters.carried = carried;
                meters.transition = transition;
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
        if !fading
            && self.audio_frames_pulled >= u64::from(QUANTUM_FRAMES)
            && let Some(store) = &mut self.observers
        {
            meters.pull(store, frames, false);
        }
    }
}

#[cfg(test)]
mod tests;

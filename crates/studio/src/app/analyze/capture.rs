mod taps;
use perty_engine::quantities::ChannelLayout;
use taps::Format;
mod transport;
use super::*;
use perty_project::identity::ChannelId;
pub(in crate::app) use transport::Replacement;

#[derive(Default)]
struct Timing {
    consumed: AtomicU64,
    submitted: AtomicU64,
    reset: AtomicBool,
    successor: Mutex<Option<Box<transport::Replacement>>>,
    finished: AtomicBool,
    limited: AtomicBool,
    released: AtomicBool,
    ended: AtomicBool,
}

pub(in crate::app) struct Clock(Arc<Timing>, FrameCount, FrameCount);

impl Clock {
    pub(in crate::app) fn advance(
        &mut self,
        rendered: FrameCount,
        queued: FrameCount,
        released: bool,
    ) {
        self.1 = FrameCount::new(self.1.as_u64().saturating_add(rendered.as_u64()));
        self.0.submitted.store(self.1.as_u64(), Ordering::Release);
        self.0.consumed.store(
            self.1
                .as_u64()
                .saturating_sub(queued.as_u64())
                .saturating_sub(self.2.as_u64()),
            Ordering::Release,
        );
        self.0.released.store(released, Ordering::Release);
    }
    pub(in crate::app) fn limit(&self) {
        self.0.limited.store(true, Ordering::Release);
        self.finish();
    }
    pub(in crate::app) fn finish(&self) {
        self.0.finished.store(true, Ordering::Release);
    }
}
impl Drop for Clock {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Release);
    }
}

pub(super) struct Feed {
    pub(super) label: String,
    base: DeviceSampleRate,
    format: Format,
    hub: LiveObservationHub,
    pub(super) lost: Option<String>,
    route: transport::Route,
    pub(super) target: ObservationTarget,
    pub(super) status_target: Option<ObservationTarget>,
    selection: Option<Arc<ObservationTarget>>,
    timing: Arc<Timing>,
    key: Option<(perty_core::MidiNote, ChannelId)>,
    received: FrameCount,
    pub(super) capacity: FrameCount,
    pub(super) history: VecDeque<[f32; 2]>,
    missed: FrameCount,
    silence: FrameCount,
    truncated: bool,
    scratch: Vec<f32>,
}

impl Input {
    pub(in crate::app) fn key(
        &self,
        plan: &mut Audition,
        rate: DeviceSampleRate,
        channel: ChannelId,
        key: perty_core::MidiNote,
        fresh: bool,
        label: String,
    ) -> Option<Clock> {
        if !self.enabled.load(Ordering::Acquire) {
            return None;
        }
        let timing = Arc::new(Timing::default());
        let next = (|| -> Result<Feed, Error> {
            let consumer = plan.enable_telemetry(TapCount::limit(2)?)?;
            let target = ObservationTarget::InstrumentChannel { channel };
            let mut hub = LiveObservationHub::new(
                consumer,
                plan.plan(),
                plan.observation().clone(),
                LevelMeterConfig::default_for(rate),
            )?;
            hub.subscribe(plan.plan(), target.clone(), Decimation::Raw)?;
            Ok(Feed {
                label,
                base: rate,
                format: Format::resolve(plan.observation(), &target, rate)?,
                hub,
                lost: None,
                status_target: None,
                selection: None,
                route: transport::Route {
                    plan: plan.plan().clone(),
                    kind: format!("Key {}", key.as_u8()),
                },
                target,
                timing: timing.clone(),
                key: Some((key, channel)),
                received: FrameCount::ZERO,
                capacity: FrameCount::new(u64::from(rate.as_u32()) * 4),
                history: VecDeque::new(),
                missed: FrameCount::ZERO,
                silence: FrameCount::ZERO,
                truncated: false,
                scratch: vec![0.; 8192],
            })
        })()
        .map_err(|e| format!("Channel unavailable · {e}"));
        self.install(timing, next, fresh)
    }
    fn install(
        &self,
        timing: Arc<Timing>,
        mut next: Result<Feed, String>,
        fresh: bool,
    ) -> Option<Clock> {
        // This runs during preparation, before the first rendered block.
        if let Ok(feed) = &mut next {
            match self.arming.current() {
                Choice::Selected(target) if feed.accepts(&target) => {
                    feed.arm(&self.arming, target);
                }
                Choice::Rewired(target) => {
                    feed.status_target = Some((*target).clone());
                    feed.stop_reading("Patch changed · select the source again".into())
                }
                _ => {}
            }
        }
        let armed = next.is_ok();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(next);
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
        // A fresh stream renders a silent priming quantum outside the observed plan.
        let prime = if fresh {
            FrameCount::new(u64::from(perty_engine::time::QUANTUM_FRAMES))
        } else {
            FrameCount::ZERO
        };
        armed.then_some(Clock(timing, FrameCount::ZERO, prime))
    }
}
impl Feed {
    pub(super) fn arm(&mut self, arming: &Arming, target: Arc<ObservationTarget>) {
        self.status_target = Some((*target).clone());
        self.request((*target).clone());
        self.selection = Some(target);
        self.clear_lost(arming, |_| Choice::Automatic);
    }

    pub(super) fn clear_lost(
        &mut self,
        arming: &Arming,
        probe_fallback: impl FnOnce(Arc<ObservationTarget>) -> Choice,
    ) {
        // PlanMismatch keeps the subscription until the matching plan arrives.
        if self.lost.is_some()
            && !self.hub.subscribed_targets().any(|t| t == &self.target)
            && let Some(target) = self.selection.take()
        {
            arming.clear_if_current(
                &target,
                if is_probe(&target) {
                    probe_fallback(target.clone())
                } else {
                    Choice::Automatic
                },
            );
        }
    }

    pub(super) fn available(&self, target: &ObservationTarget) -> bool {
        self.hub.observation_map().resolve(target).is_some()
    }

    // A mixer preference is for transport. A key always starts on its own
    // instrument channel unless the user has chosen an explicit probe.
    pub(super) fn accepts(&self, target: &ObservationTarget) -> bool {
        let Some((_, channel)) = self.key else {
            return true;
        };
        is_probe(target) || *target == ObservationTarget::InstrumentChannel { channel }
    }

    pub(super) fn poll(&mut self) -> bool {
        let ended = self.timing.ended.load(Ordering::Acquire);
        if self.lost.is_some() {
            return ended;
        }
        if let Some(read) = self
            .hub
            .poll_target_samples(&self.target, &mut self.scratch)
        {
            if read.plan != self.hub.active_plan()
                || self.hub.observation_map().metadata(&self.target) != Some(read.metadata)
            {
                self.history.clear();
                return ended;
            }
            self.received = FrameCount::new(
                self.received
                    .as_u64()
                    .saturating_add(read.frames.as_u64())
                    .saturating_add(read.dropped.as_u64()),
            );
            // The arrangement may discard part of a quantum at each wrap.
            // Anchor to the current submitted frame count instead of accumulating
            // discarded samples as ever-growing device latency.
            if self.key.is_none() {
                let submitted = self.timing.submitted.load(Ordering::Acquire);
                self.received = FrameCount::new(
                    self.format
                        .frames(FrameCount::new(
                            submitted.saturating_sub(u64::from(perty_engine::time::QUANTUM_FRAMES)),
                        ))
                        .as_u64()
                        .saturating_sub(read.behind.as_u64()),
                );
            }
            if read.dropped.as_u64() != 0 {
                self.history.clear();
                self.silence = FrameCount::ZERO;
                self.missed =
                    FrameCount::new(self.missed.as_u64().saturating_add(read.dropped.as_u64()));
            }
            let released = self.timing.released.load(Ordering::Acquire);
            let frames = read.frames.as_usize().unwrap_or(0);
            let lanes = match self.format.layout {
                ChannelLayout::Mono => 1,
                ChannelLayout::Stereo => 2,
            };
            for frame in self.scratch.chunks_exact(lanes).take(frames) {
                let sample = match *frame {
                    [v] => [v, v],
                    [l, r] => [l, r],
                    _ => unreachable!("one or two lanes"),
                };
                if released && sample.iter().all(|v| v.abs() <= 1e-6) && !self.history.is_empty() {
                    self.silence = FrameCount::new(self.silence.as_u64().saturating_add(1));
                    continue;
                }
                // Restore an internal pause if the release becomes audible again.
                if self.silence != FrameCount::ZERO {
                    let bound = self.capacity.as_usize().unwrap_or(0) + 8192;
                    self.history.extend(std::iter::repeat_n(
                        [0.; 2],
                        self.silence.as_usize().unwrap_or(bound).min(bound),
                    ));
                    self.silence = FrameCount::ZERO;
                }
                self.history.push_back(sample);
            }
            let limit = self.capacity.as_usize().unwrap_or(0) + 8192;
            if self.history.len() > limit {
                self.truncated = true;
                self.history.drain(..self.history.len() - limit);
            }
        }
        ended
    }
    pub(super) fn clip(&self, ended: bool) -> Option<Arc<Clip>> {
        let complete = ended && self.timing.finished.load(Ordering::Acquire);
        let lag = if complete {
            0
        } else {
            usize::try_from(
                self.received.as_u64().saturating_sub(
                    self.format
                        .frames(FrameCount::new(
                            self.timing.consumed.load(Ordering::Acquire),
                        ))
                        .as_u64(),
                ),
            )
            .ok()?
        };
        let lag = lag.saturating_sub(self.silence.as_usize().unwrap_or(usize::MAX));
        let end = self.history.len().saturating_sub(lag);
        if end == 0 {
            return None;
        }
        let start = end.saturating_sub(self.capacity.as_usize()?);
        let mut samples: Vec<_> = self.history.range(start..end).copied().collect();
        // The silence after a sound is no part of it. A control signal has the value 0.
        let control = is_control(&self.target);
        if complete
            && !control
            && let Some(last) = samples
                .iter()
                .rposition(|s| s.iter().any(|x| x.abs() > 1e-6))
        {
            samples.truncate(last + 1);
        }
        let state = if self.timing.limited.load(Ordering::Acquire) {
            Phase::Limited
        } else if complete && !control && samples.iter().flatten().all(|v| v.abs() <= 1e-6) {
            Phase::Silent
        } else if complete {
            Phase::Held
        } else if ended {
            Phase::Interrupted
        } else if self.timing.released.load(Ordering::Acquire) {
            Phase::Release
        } else {
            Phase::Live
        };
        Some(Arc::new(Clip {
            sample: None,
            song: None,
            loop_range: None,
            sample_revision: None,
            mono: self.format.layout == ChannelLayout::Mono,
            receipt: None,
            label: self.label.clone(),
            rate: self.format.rate,
            samples,
            state,
            source: Some(SourceId {
                target: self.target.clone(),
                capture: self
                    .hub
                    .meter(&self.target)
                    .map(|m| (m.status.plan, m.status.generation)),
                key: self.key.map(|(note, _)| note),
            }),
            missed: self.missed,
            truncated: self.truncated || start != 0,
        }))
    }
}

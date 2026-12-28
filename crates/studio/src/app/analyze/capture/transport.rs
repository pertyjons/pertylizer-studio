//! Observe only one physical output at a time. Mixer track aliases identify
//! the instrument channel they actually share.
use super::*;
use perty_engine::{
    observe::TelemetryConsumer,
    plan::{CompiledPlan, VoiceInstanceIndex},
};
use perty_render::owned_patch::jobs::{ArrangementPlayback, ObservationMap, PatternLoopPlayback};

pub(in crate::app) trait Transport {
    fn plan(&self) -> &CompiledPlan;
    fn observation(&self) -> &ObservationMap;
    fn arm(&mut self, slots: TapCount) -> Result<TelemetryConsumer, Error>;
}
macro_rules! transport {
    ($player:ty) => {
        impl Transport for $player {
            fn plan(&self) -> &CompiledPlan {
                self.plan()
            }
            fn observation(&self) -> &ObservationMap {
                self.observation()
            }
            fn arm(&mut self, slots: TapCount) -> Result<TelemetryConsumer, Error> {
                Ok(self.enable_telemetry(slots)?)
            }
        }
    };
}
transport!(ArrangementPlayback);
transport!(PatternLoopPlayback);

pub(in crate::app) struct Replacement {
    plan: CompiledPlan,
    map: ObservationMap,
}

pub(super) struct Route {
    pub(super) plan: CompiledPlan,
    pub(super) kind: String,
}

fn name(map: &ObservationMap, target: &ObservationTarget) -> Option<String> {
    match target {
        ObservationTarget::MasterBus { .. } => Some("Master".to_owned()),
        ObservationTarget::ReturnBus { .. } => Some(format!("Return · {}", map.title(target)?)),
        ObservationTarget::InstrumentChannel { .. } => {
            Some(format!("Channel · {}", channel_label(map, target)?))
        }
        ObservationTarget::ModGridSignal { .. } => map.title(target).map(str::to_owned),
        _ => taps::probe_name(map, target),
    }
}

/// The instrument, with the tracks that share its channel.
fn channel_label(map: &ObservationMap, target: &ObservationTarget) -> Option<String> {
    let slot = map.resolve(target)?;
    let tracks = map
        .targets()
        .filter_map(|(t, s)| match t {
            ObservationTarget::TrackChannel { .. } if s == slot => map.title(t),
            _ => None,
        })
        .collect::<Vec<_>>();
    let name = map.title(target)?;
    // One track plays through its own channel. Several share it.
    Some(if tracks.len() > 1 {
        format!("{name} · tracks {}", tracks.join(", "))
    } else {
        name.to_owned()
    })
}

fn source(map: &ObservationMap, target: &ObservationTarget) -> Option<Source> {
    let name = name(map, target)?;
    let voice = |instance: VoiceInstanceIndex| format!("Voice {}", instance.as_usize() + 1);
    let (label, owner) = match *target {
        ObservationTarget::ReturnBus { .. } => (map.title(target)?.to_owned(), None),
        ObservationTarget::InstrumentChannel { .. } => (channel_label(map, target)?, None),
        ObservationTarget::InstrumentVoiceOutput {
            instrument,
            instance,
        } => (
            voice(instance),
            Some(taps::instrument_name(map, instrument)),
        ),
        ObservationTarget::VoiceObserverNode { node, instance } => {
            (voice(instance), Some(format!("Monitor {}", node.as_u64())))
        }
        _ => (name.clone(), None),
    };
    Some(Source {
        target: target.clone(),
        name,
        label,
        owner,
    })
}

impl Input {
    pub(in crate::app) fn transport(
        &self,
        player: &mut impl Transport,
        rate: DeviceSampleRate,
        kind: &'static str,
    ) -> Option<Clock> {
        if !self.enabled.load(Ordering::Acquire) {
            return None;
        }
        let timing = Arc::new(Timing::default());
        let next = (|| -> Result<Feed, Error> {
            let consumer = player.arm(TapCount::limit(2)?)?;
            let plan = player.plan();
            let map = player.observation();
            let target = map
                .targets()
                .find(|(t, _)| matches!(t, ObservationTarget::MasterBus { .. }))
                .ok_or("Missing master")?
                .0
                .clone();
            let mut hub = LiveObservationHub::new(
                consumer,
                plan,
                map.clone(),
                LevelMeterConfig::default_for(rate),
            )?;
            hub.subscribe(plan, target.clone(), Decimation::Raw)?;
            Ok(Feed {
                label: format!("{kind} · {}", name(map, &target).ok_or("Unknown bus")?),
                base: rate,
                format: Format::resolve(map, &target, rate)?,
                hub,
                target,
                timing: timing.clone(),
                key: None,
                lost: None,
                status_target: None,
                selection: None,
                route: Route {
                    plan: plan.clone(),
                    kind: kind.into(),
                },
                received: FrameCount::ZERO,
                capacity: FrameCount::new(u64::from(rate.as_u32()) * 4),
                history: VecDeque::new(),
                missed: FrameCount::ZERO,
                silence: FrameCount::ZERO,
                truncated: false,
                scratch: vec![0.; 8192],
            })
        })()
        .map_err(|e| format!("{kind} observation unavailable · {e}"));
        self.install(timing, next, true)
    }
}

impl Replacement {
    pub(in crate::app) fn prepare(
        program: &perty_render::owned_patch::jobs::PreparedArrangementProgram,
    ) -> Box<Self> {
        Box::new(Self {
            plan: program.plan().clone(),
            map: program.observation().clone(),
        })
    }
}
impl Clock {
    pub(in crate::app) fn replacement(&self, pending: &mut Option<Box<Replacement>>) {
        if pending.is_some()
            && let Ok(mut slot) = self.0.successor.try_lock()
        {
            // The latest installed successor supersedes an unread intermediate plan.
            *slot = pending.take();
        }
    }
    pub(in crate::app) fn discontinuity(&self) {
        self.0.reset.store(true, Ordering::Release);
    }
}

impl Feed {
    pub(in crate::app::analyze) fn sources(&self) -> Vec<Source> {
        let map = self.hub.observation_map();
        map.targets()
            .filter_map(|(target, _)| source(map, target))
            .collect()
    }
    pub(in crate::app::analyze) fn request(&mut self, target: ObservationTarget) {
        if let Err(reason) = self.select(target) {
            self.stop_reading(format!(
                "Source unavailable · {reason} · choose another source"
            ));
        }
    }

    pub(super) fn stop_reading(&mut self, reason: String) {
        self.clear_interval();
        self.lost = Some(match self.release_reader() {
            Ok(()) => reason,
            Err(error) => format!("{reason} · {error}"),
        });
    }

    fn release_reader(&mut self) -> Result<(), Error> {
        if self.hub.subscribed_targets().any(|t| t == &self.target)
            && !self.hub.unsubscribe(&self.target)
        {
            return Err("Lost prior subscription".into());
        }
        Ok(())
    }

    pub(in crate::app::analyze) fn select(
        &mut self,
        target: ObservationTarget,
    ) -> Result<(), Error> {
        if self.lost.is_some() {
            self.release_reader()?;
        }
        let map = self.hub.observation_map();
        let label = name(map, &target).ok_or("Unavailable source")?;
        let format = Format::resolve(map, &target, self.base)?;
        let switched = self.target != target || self.lost.is_some();
        if switched {
            self.hub
                .subscribe(&self.route.plan, target.clone(), Decimation::Raw)?;
            if self.lost.is_none() && !self.hub.unsubscribe(&self.target) {
                return Err("Lost prior subscription".into());
            }
            self.target = target;
            self.lost = None;
        }
        self.format = format;
        self.capacity = format.capacity();
        if switched {
            self.clear_interval();
        }
        self.label = format!("{} · {label}", self.route.kind);
        Ok(())
    }
    fn clear_interval(&mut self) {
        self.history.clear();
        self.silence = FrameCount::ZERO;
        self.received = self.format.frames(FrameCount::new(
            self.timing.submitted.load(Ordering::Acquire),
        ));
        self.missed = FrameCount::ZERO;
        self.truncated = false;
    }
    pub(in crate::app::analyze) fn reconcile(&mut self) -> Result<bool, Error> {
        let replacement = self
            .timing
            .successor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let reset = self.timing.reset.swap(false, Ordering::AcqRel);
        if reset || replacement.is_some() {
            self.clear_interval();
            // The producer has already crossed the boundary. Drop the unread
            // prefix as a unit so the next FFT cannot include the old timeline.
            if let Some(read) = self
                .hub
                .poll_target_samples(&self.target, &mut self.scratch)
            {
                self.missed = read.dropped;
            }
        }
        if let Some(next) = replacement {
            // A node can survive with different wiring. Do not silently
            // inherit a probe through a structural change or skipped plan.
            if is_probe(&self.target) {
                self.release_reader()?;
            }
            let report = match self.hub.sync_plan(&next.plan, next.map, None) {
                Ok(report) => report,
                Err(perty_render::owned_patch::jobs::ObservationHubError::PlanMismatch {
                    ..
                }) => {
                    self.lost = Some("Waiting for the next mixer plan".into());
                    return Ok(true);
                }
                Err(e) => return Err(e.into()),
            };
            self.route.plan = next.plan;
            if !report.retained.contains(&self.target) {
                self.release_reader()?;
                self.lost = Some(format!(
                    "Source unavailable · {} · choose another source",
                    self.label
                ));
                return Ok(true);
            }
            self.lost = None;
            self.select(self.target.clone())?;
            return Ok(true);
        }
        Ok(reset)
    }
}

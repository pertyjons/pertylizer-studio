//! One physical audio reader, plus a spare slot for transactional switching.
//! Voice numbers denote fixed slots, including when a voice is stolen.
use super::*;
use perty_engine::{node::TapData, quantities::ChannelLayout};
use perty_render::owned_patch::jobs::{ObservationMap, ObserverNodeIntent};

pub(super) fn probe_name(map: &ObservationMap, target: &ObservationTarget) -> Option<String> {
    let name = match *target {
        ObservationTarget::InstrumentVoiceOutput {
            instrument,
            instance,
        } => {
            let source = instrument_name(map, instrument);
            format!("{source} · voice {}", instance.as_usize() + 1)
        }
        ObservationTarget::VoiceObserverNode { node, instance }
            if matches!(
                map.observer_intent(node),
                Some(ObserverNodeIntent::SignalMonitor(_))
            ) =>
        {
            format!(
                "Monitor {} · voice {}",
                node.as_u64(),
                instance.as_usize() + 1
            )
        }
        ObservationTarget::ObserverNode { node } => {
            let kind = match map.observer_intent(node)? {
                ObserverNodeIntent::SignalMonitor(_) => return None, // alias of voice 1
                ObserverNodeIntent::Oscilloscope(_) => "Scope",
                ObserverNodeIntent::SpectrumAnalyzer(_) => "Spectrum",
                ObserverNodeIntent::LevelMeter(_) => "Level meter",
            };
            format!("{kind} {}", node.as_u64())
        }
        _ => return None, // includes StereoOutput and track aliases
    };
    let metadata = map.metadata(target)?;
    if metadata.data != TapData::Audio {
        return None;
    }
    let layout = match metadata.layout {
        ChannelLayout::Mono => "mono",
        ChannelLayout::Stereo => "stereo",
    };
    Some(format!("{name} · {layout}"))
}

pub(super) fn instrument_name(
    map: &ObservationMap,
    id: perty_project::identity::InstrumentId,
) -> String {
    map.instrument_name(id)
        .map_or_else(|| format!("Instrument {}", id.as_u64()), str::to_owned)
}

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub(super) rate: DeviceSampleRate,
    pub(super) layout: ChannelLayout,
    pub(super) factor: perty_engine::oversampling::InstrumentRate,
}

impl Format {
    pub(super) fn resolve(
        map: &ObservationMap,
        target: &ObservationTarget,
        base: DeviceSampleRate,
    ) -> Result<Self, Error> {
        let metadata = map.metadata(target).ok_or("Missing tap format")?;
        if metadata.data != TapData::Audio {
            return Err("Not an audio tap".into());
        }
        let mut format = Self {
            rate: base,
            layout: metadata.layout,
            factor: metadata.rate,
        };
        let hz = base
            .as_u32()
            .checked_mul(u32::try_from(metadata.rate.factor())?)
            .ok_or("Tap rate overflow")?;
        format.rate = DeviceSampleRate::new(hz)?;
        if metadata.effective_sample_rate(base.to_sample_rate())
            != Some(format.rate.to_sample_rate())
        {
            return Err("Unsupported tap rate".into());
        }
        Ok(format)
    }
    pub(super) fn frames(self, device: FrameCount) -> FrameCount {
        FrameCount::new(device.as_u64().saturating_mul(self.factor.factor() as u64))
    }
    pub(super) fn capacity(self) -> FrameCount {
        FrameCount::new(u64::from(self.rate.as_u32()) * 4)
    }
}

#[cfg(test)]
mod tests;

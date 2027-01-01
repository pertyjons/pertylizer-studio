//! Status messages for live edits.
use super::*;

pub(in crate::app::playback) fn format_applied(edit: &Edit) -> String {
    let phase = match edit.phase {
        Phase::Committed => "applied",
        Phase::Preview => "preview",
        Phase::Restored => "restored",
    };
    let val = edit.value.as_f32();
    match &edit.target {
        LiveParameterTarget::NodeField { node, path } => format!(
            "{} {val} {phase} · Node {}",
            path.trim_start_matches('/'),
            node.as_u64()
        ),
        target => format!("{} {val} {phase}", name(target)),
    }
}

pub(in crate::app::playback) fn format_rejection(
    target: &LiveParameterTarget,
    reason: &str,
) -> String {
    format!("{} · Live preview skipped · {reason}", name(target))
}

fn name(target: &LiveParameterTarget) -> String {
    match target {
        LiveParameterTarget::NodeField { node, path } => {
            format!("Node {} {}", node.as_u64(), path.trim_start_matches('/'))
        }
        LiveParameterTarget::TrackMix { track, parameter } => {
            format!("Track {} {}", track.as_u64(), mix_name(*parameter))
        }
        LiveParameterTarget::ChannelMix { channel, parameter } => {
            format!("Channel {} {}", channel.as_u64(), mix_name(*parameter))
        }
        LiveParameterTarget::TrackSend { track, target, .. } => {
            format!("Track {} send {}", track.as_u64(), target.as_u64())
        }
        LiveParameterTarget::ReturnMix { bus, parameter } => {
            format!("Return {} {}", bus.as_u64(), mix_name(*parameter))
        }
        LiveParameterTarget::MasterVolume { .. } => "Master volume".into(),
        LiveParameterTarget::InstanceTrim { instrument } => {
            format!("Instrument {} trim", instrument.as_u64())
        }
        LiveParameterTarget::PatchTrim { patch } => format!("Patch {} trim", patch.as_u64()),
    }
}

fn mix_name(param: MixParameter) -> &'static str {
    match param {
        MixParameter::Volume => "volume",
        MixParameter::Pan => "pan",
        MixParameter::Mute => "mute",
    }
}

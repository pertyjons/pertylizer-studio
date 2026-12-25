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
        LiveParameterTarget::FilterCutoff(node) => {
            format!("Cutoff {val} Hz {phase} · Filter {}", node.as_u64())
        }
        LiveParameterTarget::NodeField { node, path } => {
            format!(
                "{} {val} {phase} · Node {}",
                path.trim_start_matches('/'),
                node.as_u64()
            )
        }
        LiveParameterTarget::TrackMix { track, parameter } => {
            format!(
                "Track {} {} {val} {phase}",
                track.as_u64(),
                mix_name(*parameter)
            )
        }
        LiveParameterTarget::ChannelMix { channel, parameter } => {
            format!(
                "Channel {} {} {val} {phase}",
                channel.as_u64(),
                mix_name(*parameter)
            )
        }
        LiveParameterTarget::TrackSend { track, target, .. } => {
            format!(
                "Track {} send {} {val} {phase}",
                track.as_u64(),
                target.as_u64()
            )
        }
        LiveParameterTarget::ReturnMix { bus, parameter } => {
            format!(
                "Return {} {} {val} {phase}",
                bus.as_u64(),
                mix_name(*parameter)
            )
        }
        LiveParameterTarget::MasterVolume { .. } => {
            format!("Master volume {val} {phase}")
        }
        LiveParameterTarget::InstanceTrim { instrument } => {
            format!("Instrument {} trim {val} {phase}", instrument.as_u64())
        }
        LiveParameterTarget::PatchTrim { patch } => {
            format!("Patch {} trim {val} {phase}", patch.as_u64())
        }
    }
}

pub(in crate::app::playback) fn format_rejection(
    target: &LiveParameterTarget,
    reason: &str,
) -> String {
    match target {
        LiveParameterTarget::FilterCutoff(node) => format!(
            "Filter {} · Cutoff preview skipped · {reason}",
            node.as_u64()
        ),
        LiveParameterTarget::NodeField { node, path } => {
            format!(
                "Node {} {} · Live preview skipped · {reason}",
                node.as_u64(),
                path.trim_start_matches('/')
            )
        }
        LiveParameterTarget::TrackMix { track, parameter } => {
            format!(
                "Track {} {} · Live preview skipped · {reason}",
                track.as_u64(),
                mix_name(*parameter)
            )
        }
        LiveParameterTarget::ChannelMix { channel, parameter } => {
            format!(
                "Channel {} {} · Live preview skipped · {reason}",
                channel.as_u64(),
                mix_name(*parameter)
            )
        }
        LiveParameterTarget::TrackSend { track, target, .. } => {
            format!(
                "Track {} send {} · Live preview skipped · {reason}",
                track.as_u64(),
                target.as_u64()
            )
        }
        LiveParameterTarget::ReturnMix { bus, parameter } => {
            format!(
                "Return {} {} · Live preview skipped · {reason}",
                bus.as_u64(),
                mix_name(*parameter)
            )
        }
        LiveParameterTarget::MasterVolume { .. } => {
            format!("Master volume · Live preview skipped · {reason}")
        }
        LiveParameterTarget::InstanceTrim { instrument } => {
            format!(
                "Instrument {} trim · Live preview skipped · {reason}",
                instrument.as_u64()
            )
        }
        LiveParameterTarget::PatchTrim { patch } => {
            format!(
                "Patch {} trim · Live preview skipped · {reason}",
                patch.as_u64()
            )
        }
    }
}

fn mix_name(param: MixParameter) -> &'static str {
    match param {
        MixParameter::Volume => "volume",
        MixParameter::Pan => "pan",
        MixParameter::Mute => "mute",
    }
}

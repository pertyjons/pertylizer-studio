//! Reads parameter values from a snapshot.
use super::*;

fn read_node_field(node: &GraphNode, path: &str) -> Option<f32> {
    match (&node.definition, path) {
        (NodeDefinition::Script(s), p) => {
            let id: u16 = p.strip_prefix("/parameters/")?.parse().ok()?;
            s.parameter_state()
                .values()
                .iter()
                .find(|entry| entry.id.as_u16() == id)
                .map(|entry| entry.value.as_f32())
        }
        _ => live_parameters::static_live_value(&node.definition, path).map(|v| v.as_f32()),
    }
}

/// The value of a field, which for a Script parameter can be the default of its declaration,
/// and whether the declaration admits it.
pub(super) fn field_value(
    snapshot: &ProjectSnapshot,
    node: perty_project::identity::NodeId,
    path: &str,
) -> Option<(f32, bool)> {
    let (_, _, owner) = perty_project::authoring::parameter_fields::nodes(snapshot.document())
        .find(|(_, id, _)| *id == node)?;
    let descriptor = owner
        .descriptors()
        .ok()?
        .into_iter()
        .find(|d| d["path"].as_str() == Some(path))?;
    let value = match &descriptor["native_value"] {
        serde_json::Value::Bool(on) => f32::from(*on),
        value => serde_json::from_value(value.clone()).ok()?,
    };
    let in_range = descriptor["playback_diagnostic"].is_null();
    Some((value, in_range))
}

/// Read the currently committed document value for any live target (used for Escape/cancel restore).
pub(in crate::app::playback) fn read_target_value(
    snapshot: &ProjectSnapshot,
    target: &LiveParameterTarget,
) -> Option<ParameterValue> {
    let data = snapshot.document().data();
    let raw = match target {
        LiveParameterTarget::FilterCutoff(node) => {
            let n = data.dsp_nodes().find(|n| n.id == *node)?;
            if !matches!(n.definition, NodeDefinition::Filter(_)) {
                return None;
            }
            return live_parameters::static_live_value(&n.definition, "/cutoff");
        }
        LiveParameterTarget::NodeField { node, path } => {
            data.dsp_nodes().find(|n| n.id == *node).and_then(|n| {
                read_node_field(n, path).or_else(|| {
                    live_parameters::is_live_candidate(&n.definition, path)
                        .then(|| field_value(snapshot, *node, path).map(|(v, _)| v))
                        .flatten()
                })
            })?
        }
        LiveParameterTarget::TrackMix { track, parameter } => {
            data.tracks.iter().find_map(|t| match t {
                Track::Instrument(inst) if inst.id == *track => Some(match parameter {
                    MixParameter::Volume => inst.mix.volume.as_normalized().as_f32(),
                    MixParameter::Pan => inst.mix.pan.as_f32(),
                    MixParameter::Mute => return None,
                }),
                _ => None,
            })?
        }
        LiveParameterTarget::ChannelMix { channel, parameter } => data
            .instruments
            .iter()
            .find(|i| i.channel.id == *channel)
            .and_then(|i| match parameter {
                MixParameter::Volume => Some(i.channel.mix.volume.as_normalized().as_f32()),
                MixParameter::Pan => Some(i.channel.mix.pan.as_f32()),
                MixParameter::Mute => None,
            })?,
        LiveParameterTarget::TrackSend { track, target, .. } => {
            data.tracks.iter().find_map(|t| match t {
                Track::Instrument(inst) if inst.id == *track => inst
                    .sends
                    .iter()
                    .find(|s| s.target == *target)
                    .map(|s| s.level.as_normalized().as_f32()),
                _ => None,
            })?
        }
        LiveParameterTarget::ReturnMix { bus, parameter } => data
            .returns
            .iter()
            .find(|b| b.id == *bus)
            .and_then(|b| match parameter {
                MixParameter::Volume => Some(b.mix.volume.as_normalized().as_f32()),
                MixParameter::Pan => Some(b.mix.pan.as_f32()),
                MixParameter::Mute => None,
            })?,
        LiveParameterTarget::MasterVolume { bus } if data.master.id == *bus => {
            data.master.volume.as_gain().as_f32()
        }
        LiveParameterTarget::MasterVolume { .. } => return None,
        LiveParameterTarget::InstanceTrim { instrument } => data
            .instruments
            .iter()
            .find(|i| i.id == *instrument)
            .map(|i| i.trim.as_gain().as_f32())?,
        LiveParameterTarget::PatchTrim { patch } => data
            .instruments
            .iter()
            .find(|i| i.patch.id == *patch)
            .map(|i| i.patch.output_trim.as_gain().as_f32())?,
    };
    pv(raw)
}

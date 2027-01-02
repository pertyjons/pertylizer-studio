//! Decides which document changes can be applied live.
use super::*;
use perty_project::document::{InstrumentInstance, MasterBus, ReturnBus};

/// Classify a consecutive revision step whose ONLY differences are live-eligible quantum-rate
/// parameters within `scope`. Comparing the complete mutated candidate against `after` guarantees
/// any structural, routing, non-live, or newly added field change returns `None`.
pub(in crate::app::playback) fn classify(
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    scope: Scope,
) -> Option<Vec<Edit>> {
    let previous = before.revision();
    let revision = after.revision();
    if previous.instance() != revision.instance()
        || previous.ordinal().as_u64().checked_add(1)? != revision.ordinal().as_u64()
        || !before
            .assets()
            .iter()
            .map(|asset| (asset.id(), asset.encoding()))
            .eq(after
                .assets()
                .iter()
                .map(|asset| (asset.id(), asset.encoding())))
    {
        return None;
    }

    let mut candidate = before.document().candidate();
    let target_data = after.document().data();
    let mut edits = Vec::new();

    if candidate.instruments.len() != target_data.instruments.len() {
        return None;
    }
    for (old_inst, new_inst) in candidate
        .instruments
        .iter_mut()
        .zip(&target_data.instruments)
    {
        if old_inst.id != new_inst.id {
            return None;
        }
        if matches!(scope, Scope::Instrument(id) if id != old_inst.id) {
            continue;
        }
        instrument_edits(&mut edits, after, old_inst, new_inst);
    }

    if scope == Scope::Arrangement {
        if candidate.tracks.len() != target_data.tracks.len()
            || candidate.returns.len() != target_data.returns.len()
        {
            return None;
        }
        for (old_track, new_track) in candidate.tracks.iter_mut().zip(&target_data.tracks) {
            track_edits(&mut edits, revision, old_track, new_track);
        }
        for (old_bus, new_bus) in candidate.returns.iter_mut().zip(&target_data.returns) {
            if old_bus.id != new_bus.id {
                return None;
            }
            return_edits(&mut edits, after, old_bus, new_bus);
        }
    }

    master_edits(
        &mut edits,
        after,
        &mut candidate.master,
        &target_data.master,
    );
    if edits.is_empty() || &candidate != target_data {
        return None;
    }
    Some(edits)
}

/// The voice, the inserts, the trims and the channel, in that order.
fn instrument_edits(
    edits: &mut Vec<Edit>,
    after: &ProjectSnapshot,
    old: &mut InstrumentInstance,
    new: &InstrumentInstance,
) {
    let revision = after.revision();
    collect_node_edits(
        edits,
        after,
        &mut old.patch.graph.nodes,
        &new.patch.graph.nodes,
    );
    collect_effect_edits(
        edits,
        after,
        &mut old.channel.inserts.effects,
        &new.channel.inserts.effects,
    );
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::InstanceTrim { instrument: old.id },
        &mut old.trim,
        new.trim,
        |v| v.as_gain().as_f32(),
    );
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::PatchTrim {
            patch: old.patch.id,
        },
        &mut old.patch.output_trim,
        new.patch.output_trim,
        |v| v.as_gain().as_f32(),
    );
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::ChannelMix {
            channel: old.channel.id,
            parameter: MixParameter::Volume,
        },
        &mut old.channel.mix.volume,
        new.channel.mix.volume,
        |v| v.as_normalized().as_f32(),
    );
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::ChannelMix {
            channel: old.channel.id,
            parameter: MixParameter::Pan,
        },
        &mut old.channel.mix.pan,
        new.channel.mix.pan,
        |v| v.as_f32(),
    );
}

/// The mix and then the sends. A send counts only while its routing is unchanged.
fn track_edits(edits: &mut Vec<Edit>, revision: ProjectRevision, old: &mut Track, new: &Track) {
    if let (Track::Instrument(l), Track::Instrument(r)) = (old, new)
        && l.id == r.id
    {
        push_if_changed(
            edits,
            revision,
            LiveParameterTarget::TrackMix {
                track: l.id,
                parameter: MixParameter::Volume,
            },
            &mut l.mix.volume,
            r.mix.volume,
            |v| v.as_normalized().as_f32(),
        );
        push_if_changed(
            edits,
            revision,
            LiveParameterTarget::TrackMix {
                track: l.id,
                parameter: MixParameter::Pan,
            },
            &mut l.mix.pan,
            r.mix.pan,
            |v| v.as_f32(),
        );
        for (ls, rs) in l.sends.iter_mut().zip(&r.sends) {
            if ls.target == rs.target && ls.pre_fader == rs.pre_fader {
                push_if_changed(
                    edits,
                    revision,
                    LiveParameterTarget::TrackSend {
                        track: l.id,
                        target: ls.target,
                        parameter: SendParameter::Level,
                    },
                    &mut ls.level,
                    rs.level,
                    |v| v.as_normalized().as_f32(),
                );
            }
        }
    }
}

fn return_edits(
    edits: &mut Vec<Edit>,
    after: &ProjectSnapshot,
    old: &mut ReturnBus,
    new: &ReturnBus,
) {
    let revision = after.revision();
    collect_effect_edits(edits, after, &mut old.effects.effects, &new.effects.effects);
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::ReturnMix {
            bus: old.id,
            parameter: MixParameter::Volume,
        },
        &mut old.mix.volume,
        new.mix.volume,
        |v| v.as_normalized().as_f32(),
    );
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::ReturnMix {
            bus: old.id,
            parameter: MixParameter::Pan,
        },
        &mut old.mix.pan,
        new.mix.pan,
        |v| v.as_f32(),
    );
}

fn master_edits(
    edits: &mut Vec<Edit>,
    after: &ProjectSnapshot,
    old: &mut MasterBus,
    new: &MasterBus,
) {
    let revision = after.revision();
    collect_effect_edits(edits, after, &mut old.effects.effects, &new.effects.effects);
    push_if_changed(
        edits,
        revision,
        LiveParameterTarget::MasterVolume { bus: old.id },
        &mut old.volume,
        new.volume,
        |v| v.as_gain().as_f32(),
    );
}

//! Resolves automation targets to parameter slots.
use super::*;

fn resolve_derived_slot(
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    role: DerivedNodeRole,
    param: perty_engine::ir::ParameterId,
    owner: impl PersistentId,
    field: &'static str,
) -> Result<ParameterSlot> {
    let identity = checked(DerivedNodeIdentity::new(role))?;
    let core_node = *derived
        .get(&identity)
        .ok_or_else(|| unsupported(owner, field))?;
    plan.resolve_parameter(core_node, param)
        .ok_or_else(|| unsupported(owner, field))
}

fn push_slot(
    out: &mut Vec<(ParameterSlot, ValueMap)>,
    entry: (ParameterSlot, ValueMap),
) -> Result<usize> {
    source_storage::push(out, entry, "automation target slots")?;
    Ok(1)
}

fn resolve_track_mix(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    track_id: TrackId,
    key: &str,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let ns = namespace(snapshot);
    let data = snapshot.document().data();
    let track = data
        .tracks
        .iter()
        .find_map(|t| match t {
            Track::Instrument(t) if t.id == track_id => Some(t),
            _ => None,
        })
        .ok_or_else(|| unsupported(track_id, "automation track target"))?;
    let (param, map) = match key {
        "volume" => (parameters::BALANCE_LEVEL, ValueMap::Unit),
        "pan" => (parameters::BALANCE_PAN, ValueMap::Bipolar),
        "mute" => (parameters::BALANCE_MUTE, ValueMap::Bool),
        _ => return Err(unsupported(track_id, "automation track parameter")),
    };
    let track_role = DerivedNodeRole::TrackPerformanceMix {
        owner: checked(LogicalTrackIdentity::new(ns, track_id.as_u64()))?,
    };
    let identity = checked(DerivedNodeIdentity::new(track_role))?;
    // Shared-instrument tracks collapse into one SharedInstanceTrackMix node and cannot be
    // independently automated without affecting sibling tracks; refuse rather than alias them.
    let shared_tracks = track.instrument.is_some_and(|inst_id| {
        data.tracks
            .iter()
            .filter(|t| matches!(t, Track::Instrument(it) if it.instrument == Some(inst_id)))
            .count()
            > 1
    });
    if shared_tracks {
        return Err(unsupported(
            track_id,
            "shared-instrument track mix automation",
        ));
    }
    let core_node = *derived
        .get(&identity)
        .ok_or_else(|| unsupported(track_id, "automation track mix outside compiled graph"))?;
    let slot = plan
        .resolve_parameter(core_node, param)
        .ok_or_else(|| unsupported(track_id, "automation track mix parameter"))?;
    push_slot(out, (slot, map))
}

fn resolve_channel_mix(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    channel_id: ChannelId,
    key: &str,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let ns = namespace(snapshot);
    let data = snapshot.document().data();
    let (param, send_param, map, is_mute) = match key {
        "volume" => (
            parameters::CHANNEL_FADER,
            parameters::POST_FADER_SEND_FADER,
            ValueMap::Unit,
            false,
        ),
        "pan" => (
            parameters::CHANNEL_PAN,
            parameters::POST_FADER_SEND_PAN,
            ValueMap::Bipolar,
            false,
        ),
        "mute" => (
            parameters::CHANNEL_MUTE,
            parameters::POST_FADER_SEND_MUTE,
            ValueMap::Bool,
            true,
        ),
        _ => return Err(unsupported(channel_id, "automation channel parameter")),
    };
    let primary = resolve_derived_slot(
        plan,
        derived,
        DerivedNodeRole::ChannelMix {
            owner: checked(LogicalChannelIdentity::new(ns, channel_id.as_u64()))?,
        },
        param,
        channel_id,
        "automation channel mix",
    )?;
    let mut count = push_slot(out, (primary, map))?;
    // Fan channel fader/pan/mute out to PostFaderSend nodes owned by this channel's track.
    if let Some(inst) = data.instruments.iter().find(|i| i.channel.id == channel_id) {
        for track in &data.tracks {
            if let Track::Instrument(t) = track
                && t.instrument == Some(inst.id)
            {
                let track_owner = checked(LogicalTrackIdentity::new(ns, t.id.as_u64()))?;
                for send in &t.sends {
                    if send.pre_fader {
                        continue;
                    }
                    // Do not unmute a disabled send when automating channel mute.
                    if is_mute && !send.enabled {
                        continue;
                    }
                    let target_owner = checked(LogicalBusIdentity::new(ns, send.target.as_u64()))?;
                    let send_id = checked(DerivedNodeIdentity::new(DerivedNodeRole::TrackSend {
                        owner: track_owner,
                        target: target_owner,
                    }))?;
                    if let Some(&send_node) = derived.get(&send_id)
                        && let Some(slot) = plan.resolve_parameter(send_node, send_param)
                    {
                        count += push_slot(out, (slot, map))?;
                    }
                }
            }
        }
    }
    Ok(count)
}

fn resolve_bus(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    bus_id: BusId,
    key: &str,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let ns = namespace(snapshot);
    let data = snapshot.document().data();
    let owner = checked(LogicalBusIdentity::new(ns, bus_id.as_u64()))?;
    if bus_id == data.master.id {
        if key != "volume" {
            return Err(unsupported(bus_id, "automation master parameter"));
        }
        let slot = resolve_derived_slot(
            plan,
            derived,
            DerivedNodeRole::MasterFader { owner },
            parameters::TRIM_LEVEL,
            bus_id,
            "automation master fader",
        )?;
        return push_slot(out, (slot, ValueMap::TrimGain));
    }
    let (param, map) = match key {
        "volume" => (parameters::CHANNEL_FADER, ValueMap::Unit),
        "pan" => (parameters::CHANNEL_PAN, ValueMap::Bipolar),
        "mute" => (parameters::CHANNEL_MUTE, ValueMap::Bool),
        _ => return Err(unsupported(bus_id, "automation return bus parameter")),
    };
    let slot = resolve_derived_slot(
        plan,
        derived,
        DerivedNodeRole::ReturnMix { owner },
        param,
        bus_id,
        "automation return mix",
    )?;
    push_slot(out, (slot, map))
}

fn resolve_instance_trim(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    inst_id: InstrumentId,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let ns = namespace(snapshot);
    let slot = resolve_derived_slot(
        plan,
        derived,
        DerivedNodeRole::InstanceTrim {
            owner: checked(LogicalInstrumentIdentity::new(ns, inst_id.as_u64()))?,
        },
        parameters::TRIM_LEVEL,
        inst_id,
        "automation instance trim",
    )?;
    push_slot(out, (slot, ValueMap::TrimGain))
}

fn resolve_patch_trim(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    patch_id: PatchId,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let ns = namespace(snapshot);
    let slot = resolve_derived_slot(
        plan,
        derived,
        DerivedNodeRole::PatchOutputTrim {
            owner: checked(LogicalPatchIdentity::new(ns, patch_id.as_u64()))?,
        },
        parameters::TRIM_LEVEL,
        patch_id,
        "automation patch trim",
    )?;
    push_slot(out, (slot, ValueMap::TrimGain))
}

fn resolve_node_target(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    authored: &NativeBindings<NodeId, CoreNode>,
    node_id: NodeId,
    selector: &ParameterSelector,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let node = find_authored_node(snapshot, node_id)
        .ok_or_else(|| unsupported(node_id, "automation node target"))?;
    let core_node = *authored
        .get(&node_id)
        .ok_or_else(|| unsupported(node_id, "automation node outside compiled graph"))?;
    let (param, mut map) = node_parameter(node, selector)?;
    let slot = plan
        .resolve_parameter(core_node, param)
        .ok_or_else(|| unsupported(node_id, "automation node parameter slot"))?;
    if matches!(node.definition, NodeDefinition::Script(_)) {
        // Scale normalized script automation through the compiled ScriptScalar knob range.
        match plan.parameter_targets().get(slot.index()).map(|t| t.unit) {
            Some(perty_engine::node::ParameterUnit::ScriptScalar(range)) => {
                map = ValueMap::LinearRange {
                    min: range.minimum(),
                    max: range.maximum(),
                };
            }
            _ => return Err(unsupported(node_id, "automation script parameter range")),
        }
    }
    push_slot(out, (slot, map))
}

pub(super) fn resolve_absolute_target(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    authored: &NativeBindings<NodeId, CoreNode>,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    target: &AbsoluteTarget,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    match &target.owner {
        TargetOwner::Node(node_id) => {
            resolve_node_target(snapshot, plan, authored, *node_id, &target.parameter, out)
        }
        TargetOwner::Track(track_id) => {
            let ParameterSelector::Native(key) = &target.parameter else {
                return Err(unsupported(*track_id, "automation parameter selector"));
            };
            resolve_track_mix(snapshot, plan, derived, *track_id, key.as_str(), out)
        }
        TargetOwner::Channel(channel_id) => {
            let ParameterSelector::Native(key) = &target.parameter else {
                return Err(unsupported(*channel_id, "automation parameter selector"));
            };
            resolve_channel_mix(snapshot, plan, derived, *channel_id, key.as_str(), out)
        }
        TargetOwner::Bus(bus_id) => {
            let ParameterSelector::Native(key) = &target.parameter else {
                return Err(unsupported(*bus_id, "automation parameter selector"));
            };
            resolve_bus(snapshot, plan, derived, *bus_id, key.as_str(), out)
        }
        TargetOwner::Instance(inst_id) => {
            let ParameterSelector::Native(key) = &target.parameter else {
                return Err(unsupported(*inst_id, "automation parameter selector"));
            };
            if !matches!(key.as_str(), "trim" | "volume") {
                return Err(unsupported(*inst_id, "automation instance parameter"));
            }
            resolve_instance_trim(snapshot, plan, derived, *inst_id, out)
        }
        TargetOwner::Patch(patch_id) => {
            let ParameterSelector::Native(key) = &target.parameter else {
                return Err(unsupported(*patch_id, "automation parameter selector"));
            };
            if !matches!(key.as_str(), "trim" | "volume") {
                return Err(unsupported(*patch_id, "automation patch parameter"));
            }
            resolve_patch_trim(snapshot, plan, derived, *patch_id, out)
        }
    }
}

fn mix_param_key(param: MixParameter) -> &'static str {
    match param {
        MixParameter::Volume => "volume",
        MixParameter::Pan => "pan",
        MixParameter::Mute => "mute",
    }
}

pub(super) fn resolve_clip_lane(
    snapshot: &ProjectSnapshot,
    plan: &CompiledPlan,
    authored: &NativeBindings<NodeId, CoreNode>,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    placement_id: perty_project::identity::PlacementId,
    lane: &ClipLane,
    out: &mut Vec<(ParameterSlot, ValueMap)>,
) -> Result<usize> {
    let resolution = snapshot
        .document()
        .resolve_clip_target(placement_id, lane.id)
        .map_err(|_| unsupported(placement_id, "clip automation target resolution"))?;
    let resolved = match resolution {
        ClipTargetResolution::Resolved(target) => target,
        ClipTargetResolution::Unavailable(_) => {
            return Err(unsupported(
                placement_id,
                "unavailable clip automation target",
            ));
        }
    };
    match resolved {
        ResolvedClipTarget::TrackMix { track, parameter } => resolve_track_mix(
            snapshot,
            plan,
            derived,
            track,
            mix_param_key(parameter),
            out,
        ),
        ResolvedClipTarget::ChannelMix { channel, parameter } => resolve_channel_mix(
            snapshot,
            plan,
            derived,
            channel,
            mix_param_key(parameter),
            out,
        ),
        ResolvedClipTarget::InstanceTrim(inst) => {
            resolve_instance_trim(snapshot, plan, derived, inst, out)
        }
        ResolvedClipTarget::PatchTrim(patch) => {
            resolve_patch_trim(snapshot, plan, derived, patch, out)
        }
        ResolvedClipTarget::Node { node, parameter } => {
            resolve_node_target(snapshot, plan, authored, node, &parameter, out)
        }
        ResolvedClipTarget::BoundTarget { owner, parameter } => resolve_absolute_target(
            snapshot,
            plan,
            authored,
            derived,
            &AbsoluteTarget { owner, parameter },
            out,
        ),
        ResolvedClipTarget::TrackPitch(track) => Err(unsupported(track, "track pitch automation")),
    }
}

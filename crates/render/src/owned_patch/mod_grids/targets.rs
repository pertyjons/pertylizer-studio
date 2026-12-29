//! Resolves the parameters and audio taps a Mod Grid uses.
use super::*;

pub(super) fn find_authored_node(snapshot: &ProjectSnapshot, id: NodeId) -> Option<&GraphNode> {
    let data = snapshot.document().data();
    for inst in &data.instruments {
        if let Some(n) = inst.patch.graph.nodes.iter().find(|n| n.id == id) {
            return Some(n);
        }
        if let Some(n) = inst.channel.inserts.nodes.iter().find(|n| n.id == id) {
            return Some(n);
        }
    }
    for bus in &data.returns {
        if let Some(n) = bus.effects.nodes.iter().find(|n| n.id == id) {
            return Some(n);
        }
    }
    data.master.effects.nodes.iter().find(|n| n.id == id)
}

/// Names the parameter that a destination does not offer to a Mod Grid.
pub(super) fn unknown_parameter(selector: &ParameterSelector) -> LowerError {
    ModGridRefusal::Parameter(match selector {
        ParameterSelector::Native(key) => key.as_str().into(),
        ParameterSelector::Script(id) => format!("script parameter {}", id.as_u16()).into(),
    })
    .into()
}

pub(super) fn node_mod_spec(
    node: &GraphNode,
    selector: &ParameterSelector,
) -> Lowered<(perty_engine::ir::ParameterId, ModulationUnit, f32)> {
    if let NodeDefinition::Script(script) = &node.definition {
        let ParameterSelector::Script(id) = selector else {
            return Err(unknown_parameter(selector));
        };
        if !script.parameters().entries().iter().any(|e| e.id == *id) {
            return Err(unknown_parameter(selector));
        }
        return Ok((
            perty_engine::ir::ParameterId::new(id.as_u16()),
            ModulationUnit::Physical,
            1.0,
        ));
    }
    let ParameterSelector::Native(key) = selector else {
        return Err(unknown_parameter(selector));
    };
    Ok(match (&node.definition, key.as_str()) {
        (NodeDefinition::Filter(_), "cutoff") => {
            (parameters::FILTER_CUTOFF, ModulationUnit::Semitones, 48.0)
        }
        (NodeDefinition::Filter(_), "resonance") => (
            parameters::FILTER_RESONANCE,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Oscillator(_), "level") => {
            (parameters::OSCILLATOR_LEVEL, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Oscillator(_), "unison_detune" | "uni_detune") => (
            parameters::OSCILLATOR_UNISON_DETUNE,
            ModulationUnit::Physical,
            100.0,
        ),
        (NodeDefinition::SidOscillator(_), "pw_reg") => (
            parameters::SID_OSCILLATOR_PULSE_WIDTH,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Reverb(_), "mix") => {
            (parameters::REVERB_MIX, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Amplifier(_), "level") => (
            parameters::VOICE_AMPLIFIER_LEVEL,
            ModulationUnit::Decibels,
            24.0,
        ),
        (NodeDefinition::Amplifier(_), "pan") => (
            parameters::VOICE_AMPLIFIER_PAN,
            ModulationUnit::Bipolar,
            1.0,
        ),
        (NodeDefinition::Lfo(_), "rate") => (
            parameters::LFO_RATE,
            ModulationUnit::Semitones,
            modulation::LFO_RATE_MOD_SEMITONES,
        ),
        (NodeDefinition::Lfo(_), "depth") => {
            (parameters::LFO_DEPTH, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Envelope(_), "attack") => {
            (parameters::ENVELOPE_ATTACK, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Envelope(_), "decay") => {
            (parameters::ENVELOPE_DECAY, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Envelope(_), "sustain") => (
            parameters::ENVELOPE_SUSTAIN,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Envelope(_), "release") => {
            (parameters::ENVELOPE_RELEASE, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Envelope(_), "velocity_sensitivity") => (
            parameters::ENVELOPE_VELOCITY_SENSITIVITY,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Sampler(_), "level") => {
            (parameters::SAMPLER_LEVEL, ModulationUnit::Decibels, 24.0)
        }
        (NodeDefinition::Sampler(_), "velocity_sensitivity") => (
            parameters::SAMPLER_VELOCITY_SENSITIVITY,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Distortion(_), "drive") => (
            parameters::DISTORTION_DRIVE,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Distortion(_), "tone") => {
            (parameters::DISTORTION_TONE, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Distortion(_), "mix") => {
            (parameters::DISTORTION_MIX, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Delay(_), "time_left") => {
            (parameters::DELAY_TIME_LEFT, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Delay(_), "time_right") => {
            (parameters::DELAY_TIME_RIGHT, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Delay(_), "feedback") => {
            (parameters::DELAY_FEEDBACK, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Delay(_), "mix") => {
            (parameters::DELAY_MIX, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Delay(_), "high_cut_position" | "tone") => {
            (parameters::DELAY_TONE, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::SpectralBlur(_), "freeze") => (
            parameters::SPECTRAL_BLUR_FREEZE,
            ModulationUnit::Boolean,
            1.0,
        ),
        (NodeDefinition::GranularFx(_), "freeze") => {
            (parameters::GRANULAR_FX_FREEZE, ModulationUnit::Boolean, 1.0)
        }
        _ => return Err(unknown_parameter(selector)),
    })
}

pub(super) fn resolve_audio_tap(
    snapshot: &ProjectSnapshot,
    source: &ModGridAudioTap,
    authored: &NativeBindings<NodeId, CoreNode>,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
) -> Lowered<CoreNode> {
    let data = snapshot.document().data();
    let ns = namespace(snapshot);
    let tap = match source {
        ModGridAudioTap::TrackSourceChannel { track, position } => {
            let inst_id = data
                .tracks
                .iter()
                .find_map(|t| match t {
                    Track::Instrument(it) if it.id == *track => it.instrument,
                    _ => None,
                })
                .ok_or(ModGridRefusal::TapSource)?;
            let inst = data
                .instruments
                .iter()
                .find(|i| i.id == inst_id)
                .ok_or(ModGridRefusal::TapSource)?;
            AudioTap {
                owner: AudioTapOwner::Channel(inst.channel.id),
                position: *position,
            }
        }
        ModGridAudioTap::Point(tap) => *tap,
    };
    match tap.owner {
        AudioTapOwner::Channel(channel_id) => {
            let inst = data
                .instruments
                .iter()
                .find(|i| i.channel.id == channel_id)
                .ok_or(ModGridRefusal::TapSource)?;
            let at_role = |role| -> Lowered<CoreNode> {
                derived
                    .get(&checked(DerivedNodeIdentity::new(role))?)
                    .copied()
                    .ok_or(ModGridRefusal::TapSource.into())
            };
            let pre_effects = || -> Lowered<CoreNode> {
                at_role(DerivedNodeRole::InstanceTrim {
                    owner: checked(LogicalInstrumentIdentity::new(ns, inst.id.as_u64()))?,
                })
            };
            match tap.position {
                TapPosition::PreEffects => pre_effects(),
                TapPosition::PostEffects | TapPosition::PreFader => {
                    if let Some(last) = inst.channel.insert_order.last() {
                        authored
                            .get(last)
                            .copied()
                            .ok_or(ModGridRefusal::TapSource.into())
                    } else {
                        pre_effects()
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::ChannelMix {
                    owner: checked(LogicalChannelIdentity::new(ns, channel_id.as_u64()))?,
                }),
            }
        }
        AudioTapOwner::Bus(bus_id) if bus_id == data.master.id => {
            let owner = checked(LogicalBusIdentity::new(ns, bus_id.as_u64()))?;
            let at_role = |role| -> Lowered<CoreNode> {
                derived
                    .get(&checked(DerivedNodeIdentity::new(role))?)
                    .copied()
                    .ok_or(ModGridRefusal::TapSource.into())
            };
            match tap.position {
                TapPosition::PreEffects => at_role(DerivedNodeRole::MasterInputSum { owner }),
                TapPosition::PostEffects | TapPosition::PreFader => {
                    if let Some(last) = data.master.effect_order.last() {
                        authored
                            .get(last)
                            .copied()
                            .ok_or(ModGridRefusal::TapSource.into())
                    } else {
                        at_role(DerivedNodeRole::MasterInputSum { owner })
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::MasterFader { owner }),
            }
        }
        AudioTapOwner::Bus(bus_id) => {
            let bus = data
                .returns
                .iter()
                .find(|b| b.id == bus_id)
                .ok_or(ModGridRefusal::TapSource)?;
            let owner = checked(LogicalBusIdentity::new(ns, bus_id.as_u64()))?;
            let at_role = |role| -> Lowered<CoreNode> {
                derived
                    .get(&checked(DerivedNodeIdentity::new(role))?)
                    .copied()
                    .ok_or(ModGridRefusal::TapSource.into())
            };
            match tap.position {
                TapPosition::PreEffects => at_role(DerivedNodeRole::ReturnInputSum { owner }),
                TapPosition::PostEffects | TapPosition::PreFader => {
                    if let Some(last) = bus.effect_order.last() {
                        authored
                            .get(last)
                            .copied()
                            .ok_or(ModGridRefusal::TapSource.into())
                    } else {
                        at_role(DerivedNodeRole::ReturnInputSum { owner })
                    }
                }
                TapPosition::PostFader => at_role(DerivedNodeRole::ReturnMix { owner }),
            }
        }
    }
}

pub(super) type ResolvedTargetEntry = (
    CoreNode,
    perty_engine::ir::ParameterId,
    ModulationUnit,
    f32,
    ModGridTargetIdentity,
);

pub(super) type ResolvedTargetList = Vec<ResolvedTargetEntry>;

pub(super) fn resolve_mod_target(
    snapshot: &ProjectSnapshot,
    target: &ModGridTarget,
    assigned_track: Option<TrackId>,
    authored: &NativeBindings<NodeId, CoreNode>,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    out: &mut ResolvedTargetList,
) -> Lowered<()> {
    out.clear();
    let data = snapshot.document().data();
    let ns = namespace(snapshot);
    let resolve_track =
        |track_id: TrackId, key: &str, out: &mut ResolvedTargetList| -> Lowered<()> {
            let _track = data
                .tracks
                .iter()
                .find_map(|t| match t {
                    Track::Instrument(it) if it.id == track_id => Some(it),
                    _ => None,
                })
                .ok_or(ModGridRefusal::NotInstrumentTrack)?;
            let (param, unit, scale) = match key {
                "volume" => (parameters::BALANCE_LEVEL, ModulationUnit::Decibels, 24.0),
                "pan" => (parameters::BALANCE_PAN, ModulationUnit::Bipolar, 1.0),
                "mute" => (parameters::BALANCE_MUTE, ModulationUnit::Boolean, 1.0),
                _ => return Err(ModGridRefusal::Parameter(key.into()).into()),
            };
            let role = DerivedNodeRole::TrackPerformanceMix {
                owner: checked(LogicalTrackIdentity::new(ns, track_id.as_u64()))?,
            };
            let id = checked(DerivedNodeIdentity::new(role))?;
            let core = *derived.get(&id).ok_or(ModGridRefusal::Destination)?;
            source_storage::push(
                out,
                (
                    core,
                    param,
                    unit,
                    scale,
                    ModGridTargetIdentity::TrackMix(track_id),
                ),
                "mod grid resolved targets",
            )?;
            Ok(())
        };
    let resolve_channel =
        |ch_id: ChannelId, key: &str, out: &mut ResolvedTargetList| -> Lowered<()> {
            let is_mute = key == "mute";
            let (param, send_param, unit, scale) = match key {
                "volume" => (
                    parameters::CHANNEL_FADER,
                    parameters::POST_FADER_SEND_FADER,
                    ModulationUnit::Decibels,
                    24.0,
                ),
                "pan" => (
                    parameters::CHANNEL_PAN,
                    parameters::POST_FADER_SEND_PAN,
                    ModulationUnit::Bipolar,
                    1.0,
                ),
                "mute" => (
                    parameters::CHANNEL_MUTE,
                    parameters::POST_FADER_SEND_MUTE,
                    ModulationUnit::Boolean,
                    1.0,
                ),
                _ => return Err(ModGridRefusal::Parameter(key.into()).into()),
            };
            let role = DerivedNodeRole::ChannelMix {
                owner: checked(LogicalChannelIdentity::new(ns, ch_id.as_u64()))?,
            };
            let core = *derived
                .get(&checked(DerivedNodeIdentity::new(role))?)
                .ok_or(ModGridRefusal::Destination)?;
            source_storage::push(
                out,
                (
                    core,
                    param,
                    unit,
                    scale,
                    ModGridTargetIdentity::ChannelMix(ch_id),
                ),
                "mod grid resolved targets",
            )?;
            if let Some(inst) = data.instruments.iter().find(|i| i.channel.id == ch_id) {
                for t in &data.tracks {
                    if let Track::Instrument(it) = t
                        && it.instrument == Some(inst.id)
                    {
                        let track_owner = checked(LogicalTrackIdentity::new(ns, it.id.as_u64()))?;
                        for send in &it.sends {
                            // Do not fan channel mute modulation onto disabled post-fader sends:
                            // negative modulation could bring their mute base below 0.5 and make
                            // a disabled send audible.
                            if send.pre_fader || (is_mute && !send.enabled) {
                                continue;
                            }
                            let target_owner =
                                checked(LogicalBusIdentity::new(ns, send.target.as_u64()))?;
                            let send_id =
                                checked(DerivedNodeIdentity::new(DerivedNodeRole::TrackSend {
                                    owner: track_owner,
                                    target: target_owner,
                                }))?;
                            if let Some(&send_node) = derived.get(&send_id) {
                                source_storage::push(
                                    out,
                                    (
                                        send_node,
                                        send_param,
                                        unit,
                                        scale,
                                        ModGridTargetIdentity::TrackSend {
                                            track: it.id,
                                            target: send.target,
                                        },
                                    ),
                                    "mod grid resolved targets",
                                )?;
                            }
                        }
                    }
                }
            }
            Ok(())
        };
    let resolve_bus = |bus_id: BusId, key: &str, out: &mut ResolvedTargetList| -> Lowered<()> {
        let owner = checked(LogicalBusIdentity::new(ns, bus_id.as_u64()))?;
        if bus_id == data.master.id {
            if key != "volume" {
                return Err(ModGridRefusal::Parameter(key.into()).into());
            }
            let base = data.master.volume.as_gain().as_f32();
            if !(0.0..=2.0).contains(&base) {
                return Err(ModGridRefusal::MasterVolume.into());
            }
            let core = *derived
                .get(&checked(DerivedNodeIdentity::new(
                    DerivedNodeRole::MasterFader { owner },
                ))?)
                .ok_or(ModGridRefusal::Destination)?;
            // Linear-additive law on MasterGain matching static master_gain() folding.
            source_storage::push(
                out,
                (
                    core,
                    parameters::TRIM_LEVEL,
                    ModulationUnit::Physical,
                    1.0,
                    ModGridTargetIdentity::BusMix(bus_id),
                ),
                "mod grid resolved targets",
            )?;
            return Ok(());
        }
        let (param, unit, scale) = match key {
            "volume" => (parameters::CHANNEL_FADER, ModulationUnit::Decibels, 24.0),
            "pan" => (parameters::CHANNEL_PAN, ModulationUnit::Bipolar, 1.0),
            "mute" => (parameters::CHANNEL_MUTE, ModulationUnit::Boolean, 1.0),
            _ => return Err(ModGridRefusal::Parameter(key.into()).into()),
        };
        let core = *derived
            .get(&checked(DerivedNodeIdentity::new(
                DerivedNodeRole::ReturnMix { owner },
            ))?)
            .ok_or(ModGridRefusal::Destination)?;
        source_storage::push(
            out,
            (
                core,
                param,
                unit,
                scale,
                ModGridTargetIdentity::BusMix(bus_id),
            ),
            "mod grid resolved targets",
        )?;
        Ok(())
    };
    match target {
        ModGridTarget::Absolute(abs) => match &abs.owner {
            TargetOwner::Track(id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                resolve_track(*id, key.as_str(), out)
            }
            TargetOwner::Channel(id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                resolve_channel(*id, key.as_str(), out)
            }
            TargetOwner::Bus(id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                resolve_bus(*id, key.as_str(), out)
            }
            TargetOwner::Instance(id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if !matches!(key.as_str(), "trim" | "volume") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                let core = *derived
                    .get(&checked(DerivedNodeIdentity::new(
                        DerivedNodeRole::InstanceTrim {
                            owner: checked(LogicalInstrumentIdentity::new(ns, id.as_u64()))?,
                        },
                    ))?)
                    .ok_or(ModGridRefusal::Destination)?;
                for core in [core]
                    .into_iter()
                    .chain(send_chains::trims(snapshot, derived, *id)?)
                {
                    source_storage::push(
                        out,
                        (
                            core,
                            parameters::TRIM_LEVEL,
                            ModulationUnit::Decibels,
                            24.0,
                            ModGridTargetIdentity::InstanceTrim(*id),
                        ),
                        "mod grid resolved targets",
                    )?;
                }
                Ok(())
            }
            TargetOwner::Patch(id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if !matches!(key.as_str(), "trim" | "volume") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                let core = *derived
                    .get(&checked(DerivedNodeIdentity::new(
                        DerivedNodeRole::PatchOutputTrim {
                            owner: checked(LogicalPatchIdentity::new(ns, id.as_u64()))?,
                        },
                    ))?)
                    .ok_or(ModGridRefusal::Destination)?;
                source_storage::push(
                    out,
                    (
                        core,
                        parameters::TRIM_LEVEL,
                        ModulationUnit::Decibels,
                        24.0,
                        ModGridTargetIdentity::PatchTrim(*id),
                    ),
                    "mod grid resolved targets",
                )?;
                Ok(())
            }
            TargetOwner::Node(id) => {
                let node = find_authored_node(snapshot, *id).ok_or(ModGridRefusal::Destination)?;
                let core = *authored.get(id).ok_or(ModGridRefusal::Destination)?;
                let (param, unit, scale) = node_mod_spec(node, &abs.parameter)?;
                for core in [core]
                    .into_iter()
                    .chain(send_chains::inserts(snapshot, derived, *id)?)
                {
                    source_storage::push(
                        out,
                        (core, param, unit, scale, ModGridTargetIdentity::Node(*id)),
                        "mod grid resolved targets",
                    )?;
                }
                Ok(())
            }
        },
        ModGridTarget::Relative(rel) => match rel {
            RelativeTarget::ThisTrackPerformanceMix(param) => {
                let track_id = assigned_track.ok_or(ModGridRefusal::NoAssignedTrack)?;
                let key = match param {
                    MixParameter::Volume => "volume",
                    MixParameter::Pan => "pan",
                    MixParameter::Mute => "mute",
                };
                resolve_track(track_id, key, out)
            }
            _ => Err(ModGridRefusal::TrackPitch.into()),
        },
    }
}

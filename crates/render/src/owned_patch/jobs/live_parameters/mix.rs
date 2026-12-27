//! Live fields of tracks, channels, sends and buses.
use super::*;

fn derived_slot(
    plan: &CompiledPlan,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    role: DerivedNodeRole,
    param: ParameterId,
) -> Option<(ParameterSlot, ParameterUnit)> {
    let identity = DerivedNodeIdentity::new(role).ok()?;
    let core_node = *derived.get(&identity)?;
    let slot = plan.resolve_parameter(core_node, param)?;
    let unit = is_live_eligible(plan, slot)?;
    Some((slot, unit))
}

impl LiveParameterTable {
    pub(super) fn collect_derived_mix(
        &mut self,
        snapshot: &ProjectSnapshot,
        plan: &CompiledPlan,
        derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
        only_instrument: Option<InstrumentId>,
    ) {
        let ns = namespace(snapshot);
        let data = snapshot.document().data();

        // Instrument trims, patch trims, and channel mix (+ post-fader sends).
        for inst in &data.instruments {
            if only_instrument.is_some_and(|id| id != inst.id) {
                continue;
            }
            if let Ok(owner) = LogicalInstrumentIdentity::new(ns, inst.id.as_u64())
                && let Some((slot, unit)) = derived_slot(
                    plan,
                    derived,
                    DerivedNodeRole::InstanceTrim { owner },
                    parameters::TRIM_LEVEL,
                )
            {
                self.insert_single(
                    LiveParameterTarget::InstanceTrim {
                        instrument: inst.id,
                    },
                    slot,
                    unit,
                    false,
                );
            }
            if let Ok(owner) = LogicalPatchIdentity::new(ns, inst.patch.id.as_u64())
                && let Some((slot, unit)) = derived_slot(
                    plan,
                    derived,
                    DerivedNodeRole::PatchOutputTrim { owner },
                    parameters::TRIM_LEVEL,
                )
            {
                self.insert_single(
                    LiveParameterTarget::PatchTrim {
                        patch: inst.patch.id,
                    },
                    slot,
                    unit,
                    false,
                );
            }
            if let Ok(channel_owner) = LogicalChannelIdentity::new(ns, inst.channel.id.as_u64()) {
                for (param, core_param, send_param) in [
                    (
                        MixParameter::Volume,
                        parameters::CHANNEL_FADER,
                        parameters::POST_FADER_SEND_FADER,
                    ),
                    (
                        MixParameter::Pan,
                        parameters::CHANNEL_PAN,
                        parameters::POST_FADER_SEND_PAN,
                    ),
                ] {
                    if let Some((primary, unit)) = derived_slot(
                        plan,
                        derived,
                        DerivedNodeRole::ChannelMix {
                            owner: channel_owner,
                        },
                        core_param,
                    ) {
                        let mut slots = vec![primary];
                        for track in &data.tracks {
                            if let Track::Instrument(t) = track
                                && t.instrument == Some(inst.id)
                                && let Ok(track_owner) =
                                    LogicalTrackIdentity::new(ns, t.id.as_u64())
                            {
                                for send in &t.sends {
                                    if send.pre_fader {
                                        continue;
                                    }
                                    if let Ok(bus_owner) =
                                        LogicalBusIdentity::new(ns, send.target.as_u64())
                                        && let Some((send_slot, _)) = derived_slot(
                                            plan,
                                            derived,
                                            DerivedNodeRole::TrackSend {
                                                owner: track_owner,
                                                target: bus_owner,
                                            },
                                            send_param,
                                        )
                                        && !slots.contains(&send_slot)
                                    {
                                        slots.push(send_slot);
                                    }
                                }
                            }
                        }
                        let native_range = match param {
                            MixParameter::Volume => Some((0.0, 1.0)),
                            MixParameter::Pan | MixParameter::Mute => None,
                        };
                        self.entries.insert(
                            LiveParameterTarget::ChannelMix {
                                channel: inst.channel.id,
                                parameter: param,
                            },
                            LiveEntry {
                                slots,
                                unit,
                                nyquist_guarded: false,
                                native_range,
                            },
                        );
                    }
                }
            }
        }

        // Track performance mix and track sends (only for full arrangement).
        if only_instrument.is_none() {
            for track in &data.tracks {
                let Track::Instrument(t) = track else {
                    continue;
                };
                let shared_tracks = t.instrument.is_some_and(|inst_id| {
                    data.tracks
                        .iter()
                        .filter(|other| {
                            matches!(other, Track::Instrument(it) if it.instrument == Some(inst_id))
                        })
                        .count()
                        > 1
                });
                let Ok(track_owner) = LogicalTrackIdentity::new(ns, t.id.as_u64()) else {
                    continue;
                };
                if !shared_tracks {
                    for (param, core_param, native_range) in [
                        (
                            MixParameter::Volume,
                            parameters::BALANCE_LEVEL,
                            Some((0.0, 1.0)),
                        ),
                        (MixParameter::Pan, parameters::BALANCE_PAN, None),
                    ] {
                        if let Some((slot, unit)) = derived_slot(
                            plan,
                            derived,
                            DerivedNodeRole::TrackPerformanceMix { owner: track_owner },
                            core_param,
                        ) {
                            self.insert_single_bounded(
                                LiveParameterTarget::TrackMix {
                                    track: t.id,
                                    parameter: param,
                                },
                                slot,
                                unit,
                                false,
                                native_range,
                            );
                        }
                    }
                }
                // The compiled witness represents every member of the shared
                // channel. A per-track send edit would bypass route validation.
                if shared_tracks {
                    continue;
                }
                for send in &t.sends {
                    let Ok(bus_owner) = LogicalBusIdentity::new(ns, send.target.as_u64()) else {
                        continue;
                    };
                    let core_param = if send.pre_fader {
                        parameters::SEND_LEVEL
                    } else {
                        parameters::POST_FADER_SEND_LEVEL
                    };
                    if let Some((slot, unit)) = derived_slot(
                        plan,
                        derived,
                        DerivedNodeRole::TrackSend {
                            owner: track_owner,
                            target: bus_owner,
                        },
                        core_param,
                    ) {
                        self.insert_single_bounded(
                            LiveParameterTarget::TrackSend {
                                track: t.id,
                                target: send.target,
                                parameter: SendParameter::Level,
                            },
                            slot,
                            unit,
                            false,
                            Some((0.0, 1.0)),
                        );
                    }
                }
            }

            // Return buses.
            for bus in &data.returns {
                let Ok(bus_owner) = LogicalBusIdentity::new(ns, bus.id.as_u64()) else {
                    continue;
                };
                for (param, core_param, native_range) in [
                    (
                        MixParameter::Volume,
                        parameters::CHANNEL_FADER,
                        Some((0.0, 1.0)),
                    ),
                    (MixParameter::Pan, parameters::CHANNEL_PAN, None),
                ] {
                    if let Some((slot, unit)) = derived_slot(
                        plan,
                        derived,
                        DerivedNodeRole::ReturnMix { owner: bus_owner },
                        core_param,
                    ) {
                        self.insert_single_bounded(
                            LiveParameterTarget::ReturnMix {
                                bus: bus.id,
                                parameter: param,
                            },
                            slot,
                            unit,
                            false,
                            native_range,
                        );
                    }
                }
            }
        }

        // Master volume fader: omit when any Mod Grid targets master volume (either statically
        // folded into `MasterFader` by `master_gain_for_route` or modulated at runtime) so live
        // base-volume edits never strip modulation; edits fall back to running replacement.
        let master_modulated = data.mod_grids.iter().any(|grid| {
            grid.data().nodes.iter().any(|node| {
                matches!(
                    &node.config,
                    perty_project::mod_grid::ModGridConfig::Target {
                        target: perty_project::mod_grid::ModGridTarget::Absolute(target),
                        ..
                    } if target.owner == perty_project::automation::TargetOwner::Bus(data.master.id)
                        && matches!(
                            &target.parameter,
                            perty_project::parameter_reference::ParameterSelector::Native(key)
                                if key.as_str() == "volume"
                        )
                )
            })
        });
        if !master_modulated
            && let Ok(master_owner) = LogicalBusIdentity::new(ns, data.master.id.as_u64())
            && let Some((slot, unit)) = derived_slot(
                plan,
                derived,
                DerivedNodeRole::MasterFader {
                    owner: master_owner,
                },
                parameters::TRIM_LEVEL,
            )
        {
            self.insert_single(
                LiveParameterTarget::MasterVolume {
                    bus: data.master.id,
                },
                slot,
                unit,
                false,
            );
        }
    }
}

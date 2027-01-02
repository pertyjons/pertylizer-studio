//! Resolves automation targets to parameter slots.
use super::*;

/// What a lane writes, and how its value becomes the value of each.
type Slots = Vec<(ParameterSlot, ValueMap)>;

/// Where a target is looked up.
pub(super) struct Targets<'a> {
    pub(super) snapshot: &'a ProjectSnapshot,
    pub(super) plan: &'a CompiledPlan,
    pub(super) authored: &'a BTreeMap<NodeId, CoreNode>,
    pub(super) derived: &'a BTreeMap<DerivedNodeIdentity, CoreNode>,
}

impl Targets<'_> {
    /// The parameters that a lane writes.
    pub(super) fn resolve(&self, target: ResolvedClipTarget) -> Result<Slots> {
        match target {
            ResolvedClipTarget::TrackMix { track, parameter } => {
                self.track_mix(track, mix_param_key(parameter))
            }
            ResolvedClipTarget::ChannelMix { channel, parameter } => {
                self.channel_mix(channel, mix_param_key(parameter))
            }
            ResolvedClipTarget::InstanceTrim(instance) => self.instance_trim(instance),
            ResolvedClipTarget::PatchTrim(patch) => self.patch_trim(patch),
            ResolvedClipTarget::Node { node, parameter } => self.node(node, &parameter),
            ResolvedClipTarget::BoundTarget { owner, parameter } => self.bound(&owner, &parameter),
            ResolvedClipTarget::TrackPitch(track) => {
                Err(unsupported(track, "track pitch automation"))
            }
        }
    }

    fn bound(&self, owner: &TargetOwner, parameter: &ParameterSelector) -> Result<Slots> {
        match *owner {
            TargetOwner::Node(node) => self.node(node, parameter),
            TargetOwner::Track(track) => self.track_mix(track, native_key(track, parameter)?),
            TargetOwner::Channel(channel) => {
                self.channel_mix(channel, native_key(channel, parameter)?)
            }
            TargetOwner::Bus(bus) => self.bus(bus, native_key(bus, parameter)?),
            TargetOwner::Instance(instance) => match native_key(instance, parameter)? {
                "trim" | "volume" => self.instance_trim(instance),
                _ => Err(unsupported(instance, "automation instance parameter")),
            },
            TargetOwner::Patch(patch) => match native_key(patch, parameter)? {
                "trim" | "volume" => self.patch_trim(patch),
                _ => Err(unsupported(patch, "automation patch parameter")),
            },
        }
    }

    fn derived_slot(
        &self,
        role: DerivedNodeRole,
        param: ParameterId,
        owner: impl PersistentId,
        field: &'static str,
    ) -> Result<ParameterSlot> {
        let identity = checked(DerivedNodeIdentity::new(role))?;
        self.derived
            .get(&identity)
            .and_then(|&node| self.plan.resolve_parameter(node, param))
            .ok_or_else(|| unsupported(owner, field))
    }

    fn track_mix(&self, track_id: TrackId, key: &str) -> Result<Slots> {
        let owner = checked(LogicalTrackIdentity::new(
            namespace(self.snapshot),
            track_id.as_u64(),
        ))?;
        self.balance(owner, track_id, key)
    }

    pub(super) fn loop_mix(&self, id: InstrumentId, parameter: MixParameter) -> Result<Slots> {
        let owner = self
            .derived
            .keys()
            .find_map(|k| match k.role() {
                DerivedNodeRole::TrackPerformanceMix { owner } => Some(owner),
                _ => None,
            })
            .ok_or_else(|| unsupported(id, "loop mix"))?;
        self.balance(owner, id, mix_param_key(parameter))
    }

    fn balance(
        &self,
        owner: LogicalTrackIdentity,
        track_id: impl PersistentId,
        key: &str,
    ) -> Result<Slots> {
        let (param, map) = match key {
            "volume" => (parameters::BALANCE_LEVEL, ValueMap::Unit),
            "pan" => (parameters::BALANCE_PAN, ValueMap::Bipolar),
            "mute" => (parameters::BALANCE_MUTE, ValueMap::Bool),
            _ => return Err(unsupported(track_id, "automation track parameter")),
        };
        let role = DerivedNodeRole::TrackPerformanceMix { owner };
        let field = "automation track mix outside compiled graph";
        Ok(vec![(
            self.derived_slot(role, param, track_id, field)?,
            map,
        )])
    }

    fn channel_mix(&self, channel_id: ChannelId, key: &str) -> Result<Slots> {
        let (param, send_param, map) = match key {
            "volume" => (
                parameters::CHANNEL_FADER,
                parameters::POST_FADER_SEND_FADER,
                ValueMap::Unit,
            ),
            "pan" => (
                parameters::CHANNEL_PAN,
                parameters::POST_FADER_SEND_PAN,
                ValueMap::Bipolar,
            ),
            "mute" => (
                parameters::CHANNEL_MUTE,
                parameters::POST_FADER_SEND_MUTE,
                ValueMap::Bool,
            ),
            _ => return Err(unsupported(channel_id, "automation channel parameter")),
        };
        let ns = namespace(self.snapshot);
        let data = self.snapshot.document().data();
        let owner = checked(LogicalChannelIdentity::new(ns, channel_id.as_u64()))?;
        let role = DerivedNodeRole::ChannelMix { owner };
        let primary = self.derived_slot(role, param, channel_id, "automation channel mix")?;
        let mut slots = vec![(primary, map)];
        // Fan channel fader/pan/mute out to PostFaderSend nodes owned by this channel's track.
        let Some(inst) = data.instruments.iter().find(|i| i.channel.id == channel_id) else {
            return Ok(slots);
        };
        for track in &data.tracks {
            let Track::Instrument(track) = track else {
                continue;
            };
            if track.instrument != Some(inst.id) {
                continue;
            }
            let owner = checked(LogicalTrackIdentity::new(ns, track.id.as_u64()))?;
            for send in &track.sends {
                // Do not unmute a disabled send when automating channel mute.
                if send.pre_fader || (key == "mute" && !send.enabled) {
                    continue;
                }
                let target = checked(LogicalBusIdentity::new(ns, send.target.as_u64()))?;
                let role = DerivedNodeRole::TrackSend { owner, target };
                let send_id = checked(DerivedNodeIdentity::new(role))?;
                if let Some(&send_node) = self.derived.get(&send_id)
                    && let Some(slot) = self.plan.resolve_parameter(send_node, send_param)
                {
                    slots.push((slot, map));
                }
            }
        }
        Ok(slots)
    }

    fn bus(&self, bus_id: BusId, key: &str) -> Result<Slots> {
        let ns = namespace(self.snapshot);
        let owner = checked(LogicalBusIdentity::new(ns, bus_id.as_u64()))?;
        if bus_id == self.snapshot.document().data().master.id {
            if key != "volume" {
                return Err(unsupported(bus_id, "automation master parameter"));
            }
            let role = DerivedNodeRole::MasterFader { owner };
            let field = "automation master fader";
            let slot = self.derived_slot(role, parameters::TRIM_LEVEL, bus_id, field)?;
            return Ok(vec![(slot, ValueMap::TrimGain)]);
        }
        let (param, map) = match key {
            "volume" => (parameters::CHANNEL_FADER, ValueMap::Unit),
            "pan" => (parameters::CHANNEL_PAN, ValueMap::Bipolar),
            "mute" => (parameters::CHANNEL_MUTE, ValueMap::Bool),
            _ => return Err(unsupported(bus_id, "automation return bus parameter")),
        };
        let role = DerivedNodeRole::ReturnMix { owner };
        let slot = self.derived_slot(role, param, bus_id, "automation return mix")?;
        Ok(vec![(slot, map)])
    }

    fn instance_trim(&self, inst_id: InstrumentId) -> Result<Slots> {
        let ns = namespace(self.snapshot);
        let owner = checked(LogicalInstrumentIdentity::new(ns, inst_id.as_u64()))?;
        let role = DerivedNodeRole::InstanceTrim { owner };
        let field = "automation instance trim";
        let slot = self.derived_slot(role, parameters::TRIM_LEVEL, inst_id, field)?;
        let mut slots = vec![(slot, ValueMap::TrimGain)];
        for copy in send_chains::trims(self.snapshot, self.derived, inst_id)? {
            let slot = self
                .plan
                .resolve_parameter(copy, parameters::TRIM_LEVEL)
                .ok_or_else(|| unsupported(inst_id, field))?;
            slots.push((slot, ValueMap::TrimGain));
        }
        Ok(slots)
    }

    fn patch_trim(&self, patch_id: PatchId) -> Result<Slots> {
        let ns = namespace(self.snapshot);
        let owner = checked(LogicalPatchIdentity::new(ns, patch_id.as_u64()))?;
        let role = DerivedNodeRole::PatchOutputTrim { owner };
        let field = "automation patch trim";
        let slot = self.derived_slot(role, parameters::TRIM_LEVEL, patch_id, field)?;
        Ok(vec![(slot, ValueMap::TrimGain)])
    }

    fn node(&self, node_id: NodeId, selector: &ParameterSelector) -> Result<Slots> {
        let mut nodes = self.snapshot.document().data().dsp_nodes();
        let node = nodes
            .find(|node| node.id == node_id)
            .ok_or_else(|| unsupported(node_id, "automation node target"))?;
        let players = driven::Players::new(self.snapshot, self.authored, self.derived);
        let core_node = players
            .of(node, selector)
            .ok_or_else(|| unsupported(node_id, "automation node outside compiled graph"))?;
        let (param, mut map) = node_parameter(node, selector)?;
        let slot_of = |core| {
            self.plan
                .resolve_parameter(core, param)
                .ok_or_else(|| unsupported(node_id, "automation node parameter slot"))
        };
        let slot = slot_of(core_node)?;
        if matches!(node.definition, NodeDefinition::Script(_)) {
            // Scale normalized script automation through the compiled ScriptScalar knob range.
            let target = self.plan.parameter_targets().get(slot.index());
            let Some(ParameterUnit::ScriptScalar(range)) = target.map(|target| target.unit) else {
                return Err(unsupported(node_id, "automation script parameter range"));
            };
            map = ValueMap::LinearRange {
                min: range.minimum(),
                max: range.maximum(),
            };
        }
        let mut slots = vec![(slot, map)];
        for copy in send_chains::inserts(self.snapshot, self.derived, node_id)? {
            slots.push((slot_of(copy)?, map));
        }
        Ok(slots)
    }
}

fn native_key(owner: impl PersistentId, selector: &ParameterSelector) -> Result<&str> {
    match selector {
        ParameterSelector::Native(key) => Ok(key.as_str()),
        _ => Err(unsupported(owner, "automation parameter selector")),
    }
}

fn mix_param_key(param: MixParameter) -> &'static str {
    match param {
        MixParameter::Volume => "volume",
        MixParameter::Pan => "pan",
        MixParameter::Mute => "mute",
    }
}

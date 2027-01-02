//! Authored-to-tap resolution and passive observer intent metadata (`ADR-0027`).
//!
//! Maps stable authored project identities (tracks, instrument channels, return buses,
//! master bus, voice outputs, and authored observer nodes) to compiled [`TapSlot`] handles
//! in a [`CompiledPlan`] without embedding any runtime buffers or session state in the
//! project document.
use super::super::NativeProgram;
use super::super::{
    DerivedNodeIdentity, DerivedNodeRole, GraphProduct, LogicalBusIdentity, LogicalChannelIdentity,
    LogicalInstrumentIdentity, lower, mod_grids, namespace,
};
use perty_engine::{
    ir::{NodeId as CoreNode, PortId},
    observe::TapMetadata,
    plan::{CompiledPlan, PlanId, TapSlot, VoiceInstanceIndex},
};
use perty_project::{
    authoring::{
        parameter_fields::grid::GridSource, presentation::node_title, revision::ProjectSnapshot,
    },
    document::{InstrumentInstance, Track},
    graph::NodeDefinition,
    identity::{BusId, ChannelId, InstrumentId, NodeId, ProjectNamespace, TrackId},
    native::{
        LevelMeterDefinition, OscilloscopeDefinition, SignalMonitorDefinition,
        SpectrumAnalyzerDefinition,
    },
    values::PortKey,
};
use std::collections::BTreeMap;

/// Stable authored signal point resolvable to a compiled observation tap.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub enum ObservationTarget {
    /// Authored observer node (`Oscilloscope`, `SpectrumAnalyzer`, `LevelMeter`, or
    /// voice instance 0 of a `SignalMonitor`).
    ObserverNode { node: NodeId },
    /// Specific voice instance of a voice-scope observer node (`SignalMonitor`) or
    /// voice output node (`StereoOutput`).
    VoiceObserverNode {
        node: NodeId,
        instance: VoiceInstanceIndex,
    },
    /// Post-fader stereo channel output for an instrument track (per-track mixer metering).
    TrackChannel { track: TrackId },
    /// Post-fader stereo mix stage of an instrument channel.
    InstrumentChannel { channel: ChannelId },
    /// Specific voice instance of an instrument's terminating stereo output.
    InstrumentVoiceOutput {
        instrument: InstrumentId,
        instance: VoiceInstanceIndex,
    },
    /// Post-fader stereo mix stage of a return bus.
    ReturnBus { bus: BusId },
    /// Post-fader / post-limiter master bus stereo output.
    MasterBus { bus: BusId },
    /// Control signal leaving one output of a Mod Grid module. `track` names the track
    /// whose copy of a track-scoped grid this is.
    ModGridSignal {
        node: NodeId,
        output: PortKey,
        track: Option<TrackId>,
    },
    /// Non-negative gain reduction in decibels (mono) on a dynamics effect (`Compressor` or
    /// `NoiseGate`).
    GainReduction { node: NodeId },
}

/// Read-only authored presentation settings for an observer node (`ADR-0027`).
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum ObserverNodeIntent {
    Oscilloscope(OscilloscopeDefinition),
    SignalMonitor(SignalMonitorDefinition),
    SpectrumAnalyzer(SpectrumAnalyzerDefinition),
    LevelMeter(LevelMeterDefinition),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolvedTap {
    slot: TapSlot,
    metadata: TapMetadata,
}

/// Resolved map from stable authored [`ObservationTarget`]s to compiled [`TapSlot`]s.
#[derive(Debug, Clone)]
#[must_use]
pub struct ObservationMap {
    plan_id: PlanId,
    namespace: Option<ProjectNamespace>,
    taps: BTreeMap<ObservationTarget, ResolvedTap>,
    intents: BTreeMap<NodeId, ObserverNodeIntent>,
    titles: BTreeMap<ObservationTarget, String>,
    sources: BTreeMap<InstrumentId, String>,
}

/// The control signals that Mod Grids have in the compiled arrangement, with their names.
pub fn mod_grid_signals(
    snapshot: &ProjectSnapshot,
) -> impl Iterator<Item = (ObservationTarget, String)> {
    mod_grids::signals(snapshot).filter_map(|signal| described(snapshot, &signal))
}

fn described(
    snapshot: &ProjectSnapshot,
    signal: &mod_grids::ModGridSignal<'_>,
) -> Option<(ObservationTarget, String)> {
    let name = GridSource::Mod(&signal.node.config).short_name().ok()?;
    let mut title = format!(
        "{} · {} · {}",
        signal.grid.name,
        node_title(name, signal.node.id),
        signal.output
    );
    if let Some(id) = signal.track {
        let tracks = &snapshot.document().data().tracks;
        let track = tracks.iter().find_map(|track| match track {
            Track::Instrument(track) if track.id == id => Some(track.metadata.name.clone()),
            _ => None,
        });
        let track = track.unwrap_or_else(|| format!("Track {}", id.as_u64()));
        title = format!("{title} · {track}");
    }
    let target = ObservationTarget::ModGridSignal {
        node: signal.node.id,
        output: PortKey::try_from(signal.output.to_owned()).ok()?,
        track: signal.track,
    };
    Some((target, title))
}

impl ObservationMap {
    /// Empty observation map bound to `plan_id`.
    pub const fn empty(plan_id: PlanId) -> Self {
        Self {
            plan_id,
            namespace: None,
            taps: BTreeMap::new(),
            intents: BTreeMap::new(),
            titles: BTreeMap::new(),
            sources: BTreeMap::new(),
        }
    }

    /// Build the complete observation map for a compiled arrangement [`NativeProgram`].
    pub(super) fn for_program(snapshot: &ProjectSnapshot, program: &NativeProgram) -> Self {
        Self::build(
            snapshot,
            program.plan(),
            &program.authored,
            &program.derived,
            None,
        )
    }

    /// Build the observation map for a single-instrument audition [`GraphProduct`].
    pub(super) fn for_audition(
        snapshot: &ProjectSnapshot,
        instance: &InstrumentInstance,
        graph: &GraphProduct,
    ) -> Self {
        Self::build(
            snapshot,
            &graph.plan,
            &graph.authored,
            &graph.derived,
            Some(instance.id),
        )
    }

    fn build(
        snapshot: &ProjectSnapshot,
        plan: &CompiledPlan,
        authored: &BTreeMap<NodeId, CoreNode>,
        derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
        single_instrument: Option<InstrumentId>,
    ) -> Self {
        let mut map = Self::empty(plan.id());
        let data = snapshot.document().data();
        map.sources = (data.instruments.iter())
            .map(|instrument| (instrument.id, instrument.name.clone()))
            .collect();
        map.namespace = Some(data.allocation.namespace());
        let ns = namespace(snapshot);

        // 1. Collect observer node intents across active graphs and map every authored tap.
        for inst in &data.instruments {
            if single_instrument.is_some_and(|only| inst.id != only) {
                continue;
            }
            map.collect_node_observers(&inst.patch.graph.nodes, plan, authored);
            map.collect_node_observers(inst.channel.inserts.active_nodes(), plan, authored);
            map.collect_voice_output(inst, ns, plan, authored, derived);
            map.titles.insert(
                ObservationTarget::InstrumentChannel {
                    channel: inst.channel.id,
                },
                inst.name.clone(),
            );

            // Channel mix tap (stereo).
            if let Ok(ch_owner) = LogicalChannelIdentity::new(ns, inst.channel.id.as_u64())
                && let Ok(identity) =
                    DerivedNodeIdentity::new(DerivedNodeRole::ChannelMix { owner: ch_owner })
                && let Some(&core_node) = derived.get(&identity)
            {
                map.insert_tap(
                    plan,
                    ObservationTarget::InstrumentChannel {
                        channel: inst.channel.id,
                    },
                    core_node,
                    PortId::FIRST,
                    VoiceInstanceIndex::FIRST,
                );
                // Mirror onto every instrument track bound to this instrument.
                for track in &data.tracks {
                    if let Track::Instrument(it) = track
                        && it.instrument == Some(inst.id)
                    {
                        map.titles.insert(
                            ObservationTarget::TrackChannel { track: it.id },
                            it.metadata.name.clone(),
                        );
                        map.insert_tap(
                            plan,
                            ObservationTarget::TrackChannel { track: it.id },
                            core_node,
                            PortId::FIRST,
                            VoiceInstanceIndex::FIRST,
                        );
                    }
                }
            }
        }

        // 2. Return bus mix taps and return effect observers.
        for bus in &data.returns {
            map.titles.insert(
                ObservationTarget::ReturnBus { bus: bus.id },
                bus.metadata.name.clone(),
            );
            map.collect_node_observers(bus.effects.active_nodes(), plan, authored);
            if let Ok(bus_owner) = LogicalBusIdentity::new(ns, bus.id.as_u64())
                && let Ok(identity) =
                    DerivedNodeIdentity::new(DerivedNodeRole::ReturnMix { owner: bus_owner })
                && let Some(&core_node) = derived.get(&identity)
            {
                map.insert_tap(
                    plan,
                    ObservationTarget::ReturnBus { bus: bus.id },
                    core_node,
                    PortId::FIRST,
                    VoiceInstanceIndex::FIRST,
                );
            }
        }

        // 3. Master bus monitor tap and master effect observers.
        map.collect_node_observers(data.master.effects.active_nodes(), plan, authored);
        if let Ok(master_owner) = LogicalBusIdentity::new(ns, data.master.id.as_u64())
            && let Ok(identity) = DerivedNodeIdentity::new(DerivedNodeRole::MasterMonitor {
                owner: master_owner,
            })
            && let Some(&core_node) = derived.get(&identity)
        {
            map.insert_tap(
                plan,
                ObservationTarget::MasterBus {
                    bus: data.master.id,
                },
                core_node,
                PortId::FIRST,
                VoiceInstanceIndex::FIRST,
            );
        }

        // 4. Mod Grid outputs.
        for signal in mod_grids::signals(snapshot) {
            if let Ok(identity) =
                mod_grids::signal_identity(snapshot, signal.node.id, signal.port, signal.track)
                && let Some(&core_node) = derived.get(&identity)
                && let Some((target, title)) = described(snapshot, &signal)
            {
                map.titles.insert(target.clone(), title);
                map.insert_tap(
                    plan,
                    target,
                    core_node,
                    PortId::FIRST,
                    VoiceInstanceIndex::FIRST,
                );
            }
        }

        map
    }

    /// What each voice of an instrument gives: its Stereo Output, or the sum of several.
    fn collect_voice_output(
        &mut self,
        instrument: &InstrumentInstance,
        ns: ProjectNamespace,
        plan: &CompiledPlan,
        authored: &BTreeMap<NodeId, CoreNode>,
        derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
    ) {
        let sum = LogicalInstrumentIdentity::new(ns, instrument.id.as_u64())
            .ok()
            .and_then(|owner| {
                DerivedNodeIdentity::new(DerivedNodeRole::InstrumentVoiceSum { owner }).ok()
            })
            .and_then(|identity| derived.get(&identity));
        let output = || {
            let outputs = lower::outputs(&instrument.patch.graph).ok()?;
            outputs.first().and_then(|(node, _)| authored.get(node))
        };
        let Some(&core_node) = sum.or_else(output) else {
            return;
        };
        for index in 0..usize::try_from(plan.voice_instances().get()).unwrap_or(0) {
            let instance = VoiceInstanceIndex::new(index);
            let target = ObservationTarget::InstrumentVoiceOutput {
                instrument: instrument.id,
                instance,
            };
            self.insert_tap(plan, target, core_node, PortId::FIRST, instance);
        }
    }

    fn collect_node_observers<'a>(
        &mut self,
        nodes: impl IntoIterator<Item = &'a perty_project::graph::GraphNode>,
        plan: &CompiledPlan,
        authored: &BTreeMap<NodeId, CoreNode>,
    ) {
        let voice_instances = usize::try_from(plan.voice_instances().get()).unwrap_or(0);
        for node in nodes {
            let Some(&core_node) = authored.get(&node.id) else {
                continue;
            };
            match &node.definition {
                NodeDefinition::Oscilloscope(def) => {
                    self.intents
                        .insert(node.id, ObserverNodeIntent::Oscilloscope(def.clone()));
                    self.insert_tap(
                        plan,
                        ObservationTarget::ObserverNode { node: node.id },
                        core_node,
                        PortId::FIRST,
                        VoiceInstanceIndex::FIRST,
                    );
                }
                NodeDefinition::SpectrumAnalyzer(def) => {
                    self.intents
                        .insert(node.id, ObserverNodeIntent::SpectrumAnalyzer(def.clone()));
                    self.insert_tap(
                        plan,
                        ObservationTarget::ObserverNode { node: node.id },
                        core_node,
                        PortId::FIRST,
                        VoiceInstanceIndex::FIRST,
                    );
                }
                NodeDefinition::LevelMeter(def) => {
                    self.intents
                        .insert(node.id, ObserverNodeIntent::LevelMeter(def.clone()));
                    self.insert_tap(
                        plan,
                        ObservationTarget::ObserverNode { node: node.id },
                        core_node,
                        PortId::FIRST,
                        VoiceInstanceIndex::FIRST,
                    );
                }
                NodeDefinition::SignalMonitor(def) => {
                    self.intents
                        .insert(node.id, ObserverNodeIntent::SignalMonitor(def.clone()));
                    self.insert_tap(
                        plan,
                        ObservationTarget::ObserverNode { node: node.id },
                        core_node,
                        PortId::FIRST,
                        VoiceInstanceIndex::FIRST,
                    );
                    for idx in 0..voice_instances {
                        let instance = VoiceInstanceIndex::new(idx);
                        self.insert_tap(
                            plan,
                            ObservationTarget::VoiceObserverNode {
                                node: node.id,
                                instance,
                            },
                            core_node,
                            PortId::FIRST,
                            instance,
                        );
                    }
                }
                NodeDefinition::Compressor(_) | NodeDefinition::NoiseGate(_) => {
                    self.insert_tap(
                        plan,
                        ObservationTarget::GainReduction { node: node.id },
                        core_node,
                        perty_engine::node::GAIN_REDUCTION_OUT,
                        VoiceInstanceIndex::FIRST,
                    );
                }
                NodeDefinition::StereoOutput(_) => {
                    for idx in 0..voice_instances {
                        let instance = VoiceInstanceIndex::new(idx);
                        self.insert_tap(
                            plan,
                            ObservationTarget::VoiceObserverNode {
                                node: node.id,
                                instance,
                            },
                            core_node,
                            PortId::FIRST,
                            instance,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn insert_tap(
        &mut self,
        plan: &CompiledPlan,
        target: ObservationTarget,
        core_node: CoreNode,
        port: PortId,
        instance: VoiceInstanceIndex,
    ) {
        if let Some(slot) = plan.resolve_tap_instance(core_node, port, instance)
            && let Some(metadata) = plan.tap_metadata(slot)
        {
            self.taps.insert(target, ResolvedTap { slot, metadata });
        }
    }

    /// The project's name for a return, channel, track or Mod Grid signal. Other
    /// targets have none.
    #[must_use]
    pub fn title(&self, target: &ObservationTarget) -> Option<&str> {
        self.titles.get(target).map(String::as_str)
    }

    /// The project's name for an instrument.
    #[must_use]
    pub fn instrument_name(&self, instrument: InstrumentId) -> Option<&str> {
        self.sources.get(&instrument).map(String::as_str)
    }

    /// Compiled plan identity this map belongs to.
    pub const fn plan_id(&self) -> PlanId {
        self.plan_id
    }

    /// Resolve a stable authored target to its compiled [`TapSlot`].
    #[must_use]
    pub fn resolve(&self, target: &ObservationTarget) -> Option<TapSlot> {
        self.taps.get(target).map(|entry| entry.slot)
    }

    /// Return declared layout, domain, and oversampling-rate metadata for a target.
    #[must_use]
    pub fn metadata(&self, target: &ObservationTarget) -> Option<TapMetadata> {
        self.taps.get(target).map(|entry| entry.metadata)
    }

    /// Iterate all resolved observation targets in canonical key order.
    pub fn targets(&self) -> impl Iterator<Item = (&ObservationTarget, TapSlot)> {
        self.taps.iter().map(|(target, entry)| (target, entry.slot))
    }

    /// Read-only authored presentation settings for an observer node, if present.
    #[must_use]
    pub fn observer_intent(&self, node: NodeId) -> Option<&ObserverNodeIntent> {
        self.intents.get(&node)
    }

    /// Number of resolved observation targets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.taps.len()
    }

    /// Whether no observation targets were resolved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.taps.is_empty()
    }

    /// Map a compiled `old_slot` belonging to `self` to its surviving `TapSlot` in `successor`
    /// by matching canonical 1-to-1 tap owner identity (`InstrumentChannel`, `ReturnBus`,
    /// `MasterBus`, `ObserverNode`, `VoiceObserverNode`, `InstrumentVoiceOutput`) within the
    /// same project namespace (`ADR-0084`), never across different project namespaces or
    /// mutable track aliases (`TrackChannel`).
    #[must_use]
    pub fn remap_slot(&self, old_slot: TapSlot, successor: &Self) -> Option<TapSlot> {
        if self.namespace.is_none() || self.namespace != successor.namespace {
            return None;
        }
        self.taps
            .iter()
            .find_map(|(target, entry)| {
                (!matches!(target, ObservationTarget::TrackChannel { .. })
                    && entry.slot == old_slot)
                    .then_some(target)
            })
            .and_then(|target| successor.resolve(target))
    }
}

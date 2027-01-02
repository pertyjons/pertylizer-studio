//! Shared native-to-Core live parameter resolution for both single-instrument
//! audition (`LiveInputStream`) and streaming arrangement playback (`SessionAudio`).
mod mix;
mod nodes;
pub use nodes::is_live_candidate;
mod target;
use super::super::NativeProgram;
use super::super::{
    DerivedNodeIdentity, DerivedNodeRole, GraphProduct, LogicalBusIdentity, LogicalChannelIdentity,
    LogicalInstrumentIdentity, LogicalPatchIdentity, LogicalTrackIdentity, NodeDefinition,
    namespace,
};
use super::{JobError, JobStage};
use crate::owned_patch::{driven::Players, send_chains};
pub use perty_engine::quantities::ParameterValue;
use perty_engine::{
    host::{
        live::{LiveInputError, LiveInputStream, UpdateVersion},
        session::transfer::{SessionAudio, replacement::PreparedPlanReplacement},
    },
    ir::{NodeId as CoreNode, ParameterId, parameters},
    node::ParameterUnit,
    plan::{CompiledPlan, ControlRate, ParameterSlot, ParameterWritePolicy},
    profile::HostProfile,
    quantities::PreparedBytes,
};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    document::{InstrumentInstance, Track},
    graph::GraphNode,
    identity::{BusId, ChannelId, InstrumentId, NodeId, PatchId, TrackId},
    timeline::MixParameter,
};
use std::collections::{BTreeMap, BTreeSet};
pub use target::{LiveParameterTarget, SendParameter};

#[derive(Debug, Clone)]
pub(super) struct LiveEntry {
    pub(super) slots: Vec<ParameterSlot>,
    /// A setting that its modules read from their records. It has no slots here, and it is
    /// heard from the next quantum.
    pub(super) settings: Vec<(CoreNode, ParameterId)>,
    /// The last write. Only `settings` need it: a player knows when it applies a slot.
    written: Option<UpdateVersion>,
    pub(super) unit: ParameterUnit,
}

#[derive(Debug, Default)]
pub(super) struct LiveParameterTable {
    entries: BTreeMap<LiveParameterTarget, LiveEntry>,
    flat_slots: Vec<ParameterSlot>,
}

/// Whether a value comes from a dial that is still in the hand, which goes over automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dial {
    Held,
    LetGo,
}

/// A player that takes live values.
pub(super) trait LiveSink {
    fn update(
        &mut self,
        slot: ParameterSlot,
        version: UpdateVersion,
        value: ParameterValue,
    ) -> Result<Option<UpdateVersion>, LiveInputError>;
    fn hold(
        &mut self,
        node: CoreNode,
        parameter: ParameterId,
        value: Option<ParameterValue>,
    ) -> bool;
    fn applied(&self, slot: ParameterSlot) -> Option<UpdateVersion>;
}

macro_rules! live_sink {
    ($($player:ty)+) => {$(
        impl LiveSink for $player {
            fn update(
                &mut self,
                slot: ParameterSlot,
                version: UpdateVersion,
                value: ParameterValue,
            ) -> Result<Option<UpdateVersion>, LiveInputError> {
                self.update_parameter(slot, version, value)
            }
            fn hold(
                &mut self,
                node: CoreNode,
                parameter: ParameterId,
                value: Option<ParameterValue>,
            ) -> bool {
                self.hold_setting(node, parameter, value)
            }
            fn applied(&self, slot: ParameterSlot) -> Option<UpdateVersion> {
                self.applied_parameter(slot)
            }
        }
    )+};
}

live_sink! { LiveInputStream SessionAudio }

fn rendering(reason: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: reason.to_string(),
    }
}

pub(super) fn is_live_eligible(plan: &CompiledPlan, slot: ParameterSlot) -> Option<ParameterUnit> {
    if slot.plan() != plan.id() {
        return None;
    }
    let target = plan.parameter_targets().get(slot.index())?;
    if target.rate != ControlRate::Quantum
        || target.write_policy == ParameterWritePolicy::NoteContext
        || plan.note_targets().iter().any(|t| t.parameter == slot)
        || plan.note_magnitudes().iter().any(|t| t.parameter == slot)
    {
        return None;
    }
    Some(target.unit)
}

impl LiveParameterTable {
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Keep the instrument playable if the stream cannot admit its live controls.
    pub(super) fn prepare_stream_controls(
        &mut self,
        stream: &mut LiveInputStream,
        budget: PreparedBytes,
        warning: &mut Option<String>,
    ) {
        if !self.is_empty()
            && let Err(error) = stream.prepare_parameters(self.slots(), budget)
        {
            self.clear();
            crate::owned_patch::fault::append_warning(
                warning,
                format!("Live controls unavailable: {error}"),
            );
        }
    }

    pub(super) fn slots(&self) -> &[ParameterSlot] {
        &self.flat_slots
    }

    pub(super) fn targets(&self) -> impl Iterator<Item = &LiveParameterTarget> {
        self.entries.keys()
    }

    pub(super) fn entry(&self, target: &LiveParameterTarget) -> Option<&LiveEntry> {
        self.entries.get(target)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.flat_slots.clear();
    }

    /// Resolve every eligible quantum-rate parameter across the full compiled arrangement
    /// (all patch nodes, channel inserts, track mix, channel mix + post-fader sends,
    /// track sends, return buses/effects, master volume/effects, and trims).
    pub(super) fn for_program(snapshot: &ProjectSnapshot, program: &NativeProgram) -> Self {
        let mut table = Self::default();
        let plan = program.plan();
        let derived = program.derived();
        let players = Players::new(snapshot, program.authored(), derived);
        let data = snapshot.document().data();

        // 1. Authored nodes across instruments, returns, and master.
        for inst in &data.instruments {
            for node in &inst.patch.graph.nodes {
                table.collect_node(plan, players, node, &[]);
            }
            for node in &inst.channel.inserts.nodes {
                let copies = send_chains::inserts(snapshot, derived, node.id).unwrap_or_default();
                table.collect_node(plan, players, node, &copies);
            }
        }
        for bus in &data.returns {
            for node in &bus.effects.nodes {
                table.collect_node(plan, players, node, &[]);
            }
        }
        for node in &data.master.effects.nodes {
            table.collect_node(plan, players, node, &[]);
        }

        // 2. Derived mix, send, bus, and trim stages.
        table.collect_derived_mix(snapshot, plan, derived, None);
        table.rebuild_flat_slots(None);
        table
    }

    /// Resolve eligible quantum-rate parameters for a single-instrument audition graph.
    /// The slots stay below the session share of `host`.
    pub(super) fn for_audition(
        snapshot: &ProjectSnapshot,
        instance: &InstrumentInstance,
        graph: &GraphProduct,
        host: HostProfile,
    ) -> Self {
        let mut table = Self::default();
        let plan = &graph.plan;
        let players = Players::new(snapshot, &graph.authored, &graph.derived);
        let nodes = (instance.patch.graph.nodes.iter())
            .chain(&instance.channel.inserts.nodes)
            .chain(&snapshot.document().data().master.effects.nodes);
        for node in nodes {
            table.collect_node(plan, players, node, &[]);
        }
        table.collect_derived_mix(snapshot, plan, &graph.derived, Some(instance.id));
        let share = host.limits().events().shares().session_event_share().get();
        table.rebuild_flat_slots(usize::try_from(share.saturating_sub(1)).ok());
        table
    }

    fn rebuild_flat_slots(&mut self, max_slots: Option<usize>) {
        let mut seen = BTreeSet::new();
        let mut kept = BTreeMap::new();
        let mut flat = Vec::new();
        for (target, entry) in std::mem::take(&mut self.entries) {
            let added = entry
                .slots
                .iter()
                .filter(|slot| !seen.contains(*slot))
                .count();
            if max_slots.is_some_and(|cap| flat.len().saturating_add(added) > cap) {
                continue;
            }
            for &slot in &entry.slots {
                if seen.insert(slot) {
                    flat.push(slot);
                }
            }
            kept.insert(target, entry);
        }
        self.entries = kept;
        self.flat_slots = flat;
    }

    /// Checks a value and gives it to the player of this table.
    pub(super) fn write(
        &mut self,
        player: &mut impl LiveSink,
        target: &LiveParameterTarget,
        value: ParameterValue,
        dial: Dial,
        version: UpdateVersion,
    ) -> Result<(), JobError> {
        self.validate_value(target, value)?;
        let Some(entry) = self.entries.get_mut(target) else {
            return Ok(());
        };
        for &slot in &entry.slots {
            let _superseded = player.update(slot, version, value).map_err(rendering)?;
        }
        let held = (dial == Dial::Held).then_some(value);
        for &(node, parameter) in &entry.settings {
            if !player.hold(node, parameter, held) {
                return Err(rendering("The plan does not have this setting"));
            }
        }
        entry.written = Some(version);
        Ok(())
    }

    /// Gives a validated value to a successor that is not heard yet, from its first quantum.
    pub(super) fn seed(
        &mut self,
        successor: &mut PreparedPlanReplacement,
        target: &LiveParameterTarget,
        value: ParameterValue,
        dial: Dial,
        version: UpdateVersion,
    ) -> Result<(), LiveInputError> {
        let Some(entry) = self.entries.get_mut(target) else {
            return Ok(());
        };
        if entry.settings.is_empty() {
            return successor.seed_parameters(&entry.slots, version, value);
        }
        let held = (dial == Dial::Held).then_some(value);
        for &(node, parameter) in &entry.settings {
            if !successor.hold_setting(node, parameter, held) {
                return Err(LiveInputError::Identity);
            }
        }
        entry.written = Some(version);
        Ok(())
    }

    /// Whether `target` is a setting that its modules read from their records.
    pub(super) fn is_setting(&self, target: &LiveParameterTarget) -> bool {
        (self.entries.get(target)).is_some_and(|entry| !entry.settings.is_empty())
    }

    /// The newest version that is heard in every place of `target`.
    pub(super) fn applied(
        &self,
        player: &impl LiveSink,
        target: &LiveParameterTarget,
    ) -> Option<UpdateVersion> {
        let entry = self.entries.get(target)?;
        if !entry.settings.is_empty() {
            return entry.written;
        }
        let mut earliest = None;
        for &slot in &entry.slots {
            let applied = player.applied(slot)?;
            earliest = Some(earliest.map_or(applied, |found: UpdateVersion| found.min(applied)));
        }
        earliest
    }

    pub(super) fn validate_value(
        &self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<(), JobError> {
        let entry = self
            .entries
            .get(target)
            .ok_or_else(|| rendering(format!("Live parameter unavailable for {target:?}")))?;
        let raw = value.as_f32();
        let valid = match entry.unit {
            // A level below zero turns the signal over, where the setting goes there.
            ParameterUnit::LinearAmplitude if !entry.settings.is_empty() => true,
            ParameterUnit::Hertz | ParameterUnit::LinearAmplitude | ParameterUnit::LinearGain => {
                raw >= 0.0
            }
            unit => unit.admits(value),
        };
        if !valid {
            return Err(rendering(format!(
                "Value {raw} outside live parameter domain {:?}",
                entry.unit
            )));
        }
        if target.stops_at_unity() && raw > 1.0 {
            return Err(rendering(format!("Value {raw} above unity")));
        }
        Ok(())
    }
}

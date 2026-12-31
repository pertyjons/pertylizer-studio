//! Shared native-to-Core live parameter resolution for both single-instrument
//! audition (`LiveInputStream`) and streaming arrangement playback (`SessionAudio`).
mod mix;
mod nodes;
pub use nodes::{is_live_candidate, static_live_value, take_static_live_changes};
mod target;
use super::super::NativeProgram;
use super::super::{
    DerivedNodeIdentity, DerivedNodeRole, GraphProduct, LogicalBusIdentity, LogicalChannelIdentity,
    LogicalInstrumentIdentity, LogicalPatchIdentity, LogicalTrackIdentity, NodeDefinition,
    namespace,
};
use super::{JobError, JobStage};
use crate::owned_patch::send_chains;
use perty_core::units::DeviceSampleRate;
pub use perty_engine::quantities::ParameterValue;
use perty_engine::{
    ir::{NodeId as CoreNode, ParameterId, parameters},
    node::ParameterUnit,
    plan::{CompiledPlan, ControlRate, ParameterSlot, ParameterWritePolicy},
    quantities::CutoffFrequency,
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
    pub(super) unit: ParameterUnit,
    pub(super) nyquist_guarded: bool,
    /// Optional native authored bounds tighter than the Core `ParameterUnit`
    /// (for example `UnitValue` `[0.0, 1.0]` controls lowered to `LinearAmplitude`).
    pub(super) native_range: Option<(f32, f32)>,
}

#[derive(Debug, Default)]
pub(super) struct LiveParameterTable {
    entries: BTreeMap<LiveParameterTarget, LiveEntry>,
    flat_slots: Vec<ParameterSlot>,
    rate: Option<DeviceSampleRate>,
}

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
    pub(super) fn empty(rate: DeviceSampleRate) -> Self {
        Self {
            entries: BTreeMap::new(),
            flat_slots: Vec::new(),
            rate: Some(rate),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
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
    pub(super) fn for_program(
        snapshot: &ProjectSnapshot,
        program: &NativeProgram,
        rate: DeviceSampleRate,
    ) -> Self {
        let mut table = Self::empty(rate);
        let plan = program.plan();
        let authored = program.authored();
        let derived = program.derived();
        let data = snapshot.document().data();

        // 1. Authored nodes across instruments, returns, and master.
        for inst in &data.instruments {
            for node in &inst.patch.graph.nodes {
                table.collect_node(plan, authored, node, &[]);
            }
            for node in &inst.channel.inserts.nodes {
                let copies = send_chains::inserts(snapshot, derived, node.id).unwrap_or_default();
                table.collect_node(plan, authored, node, &copies);
            }
        }
        for bus in &data.returns {
            for node in &bus.effects.nodes {
                table.collect_node(plan, authored, node, &[]);
            }
        }
        for node in &data.master.effects.nodes {
            table.collect_node(plan, authored, node, &[]);
        }

        // 2. Derived mix, send, bus, and trim stages.
        table.collect_derived_mix(snapshot, plan, derived, None);
        table.rebuild_flat_slots(None);
        table
    }

    /// Resolve eligible quantum-rate parameters for a single-instrument audition graph.
    /// When `required_cutoff` is `Some(node)`, only that filter's `/cutoff` is resolved.
    /// `max_slots` keeps total registered slots strictly below `LiveInputStream`'s session
    /// share while prioritizing filter cutoffs first.
    pub(super) fn for_audition(
        snapshot: &ProjectSnapshot,
        instance: &InstrumentInstance,
        graph: &GraphProduct,
        rate: DeviceSampleRate,
        required_cutoff: Option<NodeId>,
        max_slots: Option<usize>,
    ) -> (Self, Vec<NodeId>) {
        let mut table = Self::empty(rate);
        let mut expected_cutoffs = Vec::new();
        let plan = &graph.plan;
        let authored = &graph.authored;
        let derived = &graph.derived;

        // Slot capping prioritizes cutoffs in rebuild_flat_slots.
        for node in &instance.patch.graph.nodes {
            if matches!(node.definition, NodeDefinition::Filter(_))
                && required_cutoff.is_none_or(|id| id == node.id)
            {
                expected_cutoffs.push(node.id);
            }
            if required_cutoff.is_none()
                || (required_cutoff == Some(node.id)
                    && matches!(node.definition, NodeDefinition::Filter(_)))
            {
                table.collect_node(plan, authored, node, &[]);
            }
        }

        if let Some(id) = required_cutoff {
            let required = LiveParameterTarget::filter_cutoff(id);
            table.entries.retain(|target, _| *target == required);
        } else {
            for node in &instance.channel.inserts.nodes {
                table.collect_node(plan, authored, node, &[]);
            }
            for node in &snapshot.document().data().master.effects.nodes {
                table.collect_node(plan, authored, node, &[]);
            }
            table.collect_derived_mix(snapshot, plan, derived, Some(instance.id));
        }

        table.rebuild_flat_slots(max_slots);
        let missing_cutoffs = expected_cutoffs
            .into_iter()
            .filter(|&node| {
                !table
                    .entries
                    .contains_key(&LiveParameterTarget::filter_cutoff(node))
            })
            .collect();
        (table, missing_cutoffs)
    }

    fn rebuild_flat_slots(&mut self, max_slots: Option<usize>) {
        // Order filter cutoffs first so any slot cap keeps cutoffs live ahead of extras.
        let mut ordered: Vec<LiveParameterTarget> = self.entries.keys().cloned().collect();
        ordered.sort_by_key(|target| (target.cutoff_node().is_none(), target.clone()));

        let mut seen = BTreeSet::new();
        let mut kept = BTreeMap::new();
        let mut flat = Vec::new();
        for target in ordered {
            let Some(entry) = self.entries.get(&target) else {
                continue;
            };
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
            kept.insert(target, entry.clone());
        }
        self.entries = kept;
        self.flat_slots = flat;
    }

    pub(super) fn validate_value(
        &self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<(&[ParameterSlot], ParameterValue), JobError> {
        let entry = self
            .entries
            .get(target)
            .ok_or_else(|| rendering(format!("Live parameter unavailable for {target:?}")))?;
        let raw = value.as_f32();
        if entry.nyquist_guarded {
            let rate = self.rate.ok_or_else(|| rendering("Missing sample rate"))?;
            if raw >= rate.as_f32() / 2.0 {
                return Err(rendering("Cutoff reaches or exceeds Nyquist"));
            }
            let cutoff = CutoffFrequency::new(raw).map_err(rendering)?;
            return Ok((&entry.slots, ParameterValue::from_cutoff(cutoff)));
        }
        let valid = match entry.unit {
            ParameterUnit::ScriptScalar(range) => {
                (range.minimum()..=range.maximum()).contains(&raw)
            }
            ParameterUnit::BipolarValue => (-1.0..=1.0).contains(&raw),
            ParameterUnit::NormalizedValue => (0.0..=1.0).contains(&raw),
            ParameterUnit::Seconds | ParameterUnit::Milliseconds => raw >= 0.0,
            ParameterUnit::DelayFeedback => (0.0..=0.95).contains(&raw),
            ParameterUnit::DelayTime => (0.001..=2.0).contains(&raw),
            ParameterUnit::Decibels => (-48.0..=48.0).contains(&raw),
            ParameterUnit::Cents => true,
            ParameterUnit::Gate => raw == 0.0 || raw == 1.0,
            ParameterUnit::QualityFactor => raw > 0.0,
            ParameterUnit::Hertz | ParameterUnit::LinearAmplitude | ParameterUnit::LinearGain => {
                raw >= 0.0
            }
        };
        if !valid {
            return Err(rendering(format!(
                "Value {raw} outside live parameter domain {:?}",
                entry.unit
            )));
        }
        if let Some((min, max)) = entry.native_range
            && !(min..=max).contains(&raw)
        {
            return Err(rendering(format!(
                "Value {raw} outside native parameter range {min}..={max}"
            )));
        }
        Ok((&entry.slots, value))
    }
}

#[cfg(test)]
mod tests;

//! Immutable derived resource analysis. Authored inputs and their nested leases are separate.
use super::*;
use crate::quantities::{FanOut, SendCount};
use std::collections::BTreeMap;

/// An ephemeral component label, preserving the original saturated node-position law.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(crate) struct NoteIsland(u32);
impl NoteIsland {
    fn for_position(position: usize) -> Self {
        Self(u32::try_from(position).unwrap_or(u32::MAX))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
struct InputExpansionRecords(u64);
/// Distinct sample-positioned control rows after the original saturated voice expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub(super) struct ModulatedControlRowCount(u32);
impl ModulatedControlRowCount {
    pub(super) const fn as_u32(self) -> u32 {
        self.0
    }
}
#[derive(Debug, Clone, Copy)]
struct InputCable {
    target: (NodeId, PortId),
    widens: bool,
    summed: bool,
    instances: u32,
}
#[derive(Clone)]
pub(super) struct Resources {
    index: Vec<(NodeId, usize)>,
    islands: Vec<NoteIsland>,
    pub(super) summaries: Vec<ScopeSummary>,
    pub(super) voice_sources: Vec<NodeId>,
    pub(super) tuning_bytes: PreparedBytes,
    pub(super) sample_bytes: PreparedBytes,
    fan_out: FanOut,
    fan_out_port: Option<(NodeId, PortId)>,
    pub(super) modulated_rows: ModulatedControlRowCount,
    pub(super) sends: SendCount,
    /// One send of the channel that `sends` counts.
    pub(super) busiest_send: Option<NodeId>,
    input_records: InputExpansionRecords,
    reached_mono_output: bool,
}
impl Default for Resources {
    fn default() -> Self {
        Self {
            index: Vec::new(),
            islands: Vec::new(),
            summaries: Vec::new(),
            voice_sources: Vec::new(),
            tuning_bytes: PreparedBytes::NONE,
            sample_bytes: PreparedBytes::NONE,
            fan_out: FanOut::measured(0),
            fan_out_port: None,
            modulated_rows: ModulatedControlRowCount::default(),
            sends: SendCount::measured(0),
            busiest_send: None,
            input_records: InputExpansionRecords::default(),
            reached_mono_output: false,
        }
    }
}
#[derive(Clone, Copy)]
#[must_use]
pub(crate) struct NoteIslands<'a> {
    resources: &'a Resources,
}
impl NoteIslands<'_> {
    pub(crate) fn get(&self, node: &NodeId) -> Option<&NoteIsland> {
        self.resources
            .position(*node)
            .and_then(|position| self.resources.islands.get(position))
    }
}
impl Resources {
    pub(super) fn position(&self, node: NodeId) -> Option<usize> {
        self.index
            .binary_search_by_key(&node, |entry| entry.0)
            .ok()
            .and_then(|at| self.index.get(at))
            .map(|entry| entry.1)
    }
    fn node<'a>(&self, ir: &'a GraphIr, node: NodeId) -> Option<&'a IrNode> {
        self.position(node)
            .and_then(|position| ir.nodes.get(position))
    }
    pub(super) const fn islands(&self) -> NoteIslands<'_> {
        NoteIslands { resources: self }
    }
    pub(super) fn peak_fan_out(&self) -> (FanOut, IrObject) {
        (
            self.fan_out,
            self.fan_out_port
                .map_or(IrObject::Plan, |(node, port)| IrObject::Port(node, port)),
        )
    }
    pub(super) fn inserted_records(
        &self,
        ir: &GraphIr,
        layout: crate::quantities::ChannelLayout,
    ) -> u64 {
        let steals = ir.declarations.stealing.steals();
        let sums = self.voice_sources.iter().fold(0_u64, |total, id| {
            let Some(node) = self.node(ir, *id) else {
                return total;
            };
            let instances = u64::from(ir.scope_voice_instances(node.scope()).get());
            if instances > 1 || steals {
                total.saturating_add((ir.output_count(*id) as u64).saturating_mul(instances))
            } else {
                total
            }
        });
        u64::from(self.reached_mono_output && layout.channels() > 1)
            .saturating_add(sums)
            .saturating_add(ir.decimator_ports() as u64)
            .saturating_add(self.input_records.0)
    }
    pub(super) fn build(ir: &GraphIr) -> Self {
        let mut out = Self::default();
        let mut parent = Vec::new();
        let mut summary_positions: BTreeMap<NoteIsland, usize> = BTreeMap::new();
        let mut tunings: Vec<usize> = Vec::new();
        let mut samples: Vec<usize> = Vec::new();
        let mut fanouts = Vec::new();
        let mut targets = Vec::new();
        let mut sends = Vec::new();
        let mut inputs: Vec<InputCable> = Vec::new();
        let mut boundary = Vec::new();
        for (position, node) in ir.nodes.iter().enumerate() {
            out.index.push((node.id(), position));
            parent.push(position);
        }
        out.index.sort_unstable_by_key(|entry| entry.0);
        for (from, to) in ir
            .edges
            .iter()
            .map(|edge| (edge.from().0, edge.to().0))
            .chain(
                ir.modulations
                    .iter()
                    .map(|edge| (edge.source_node(), edge.target().0)),
            )
        {
            let (Some(a), Some(b)) = (out.position(from), out.position(to)) else {
                continue;
            };
            let (Some(source), Some(target)) = (ir.nodes.get(a), ir.nodes.get(b)) else {
                continue;
            };
            if source.scope() != target.scope() {
                continue;
            }
            let (a, b) = (root(&mut parent, a), root(&mut parent, b));
            if a != b {
                let (low, high) = if a < b { (a, b) } else { (b, a) };
                if let Some(slot) = parent.get_mut(high) {
                    *slot = low;
                }
            }
        }
        // Script source bindings connect same-scope sources (such as Voice `NoteSource` or
        // `AuxEnvelope` read only by a hosted/standalone Script) into the script's note island.
        for (target_pos, node) in ir.nodes.iter().enumerate() {
            let (IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program }) = node.kind()
            else {
                continue;
            };
            let Some(script) = ir.scripts.get(program.index()) else {
                continue;
            };
            for source in script.external_sources() {
                let from = match source {
                    crate::script::ScriptSource::Signal { node, .. }
                    | crate::script::ScriptSource::AudioSignal { node, .. }
                    | crate::script::ScriptSource::Parameter { node, .. } => node,
                    crate::script::ScriptSource::Constant(_) => continue,
                };
                let Some(src_pos) = out.position(from) else {
                    continue;
                };
                let Some(source) = ir.nodes.get(src_pos) else {
                    continue;
                };
                if source.scope() != node.scope() {
                    continue;
                }
                let (a, b) = (root(&mut parent, src_pos), root(&mut parent, target_pos));
                if a != b {
                    let (low, high) = if a < b { (a, b) } else { (b, a) };
                    if let Some(slot) = parent.get_mut(high) {
                        *slot = low;
                    }
                }
            }
        }
        for (position, node) in ir.nodes.iter().enumerate() {
            let island = NoteIsland::for_position(root(&mut parent, position));
            out.islands.push(island);
            let index = match summary_positions.get(&island).copied() {
                Some(index) => index,
                None => {
                    let index = out.summaries.len();
                    out.summaries.push(ScopeSummary {
                        scope: node.scope(),
                        playable: false,
                        magnitudes: 0,
                        pitch_destinations: 0,
                    });
                    summary_positions.insert(island, index);
                    index
                }
            };
            let Some(descriptor) = ir.descriptor(node.kind()) else {
                continue;
            };
            let Some(summary) = out.summaries.get_mut(index) else {
                continue;
            };
            if descriptor.note_control.is_some() {
                summary.playable = true;
            }
            if requires_context(ir, node.kind()) {
                summary.magnitudes = summary.magnitudes.saturating_add(1);
            }
            for spec in &descriptor.controls {
                match spec.magnitude {
                    Some(crate::node::NoteMagnitude::Pitch) => {
                        summary.magnitudes = summary.magnitudes.saturating_add(1);
                        summary.pitch_destinations = summary.pitch_destinations.saturating_add(1);
                    }
                    Some(
                        crate::node::NoteMagnitude::KeyNumber
                        | crate::node::NoteMagnitude::Velocity
                        | crate::node::NoteMagnitude::Lane
                        | crate::node::NoteMagnitude::Trigger
                        | crate::node::NoteMagnitude::Source(_),
                    ) => {
                        summary.magnitudes = summary.magnitudes.saturating_add(1);
                    }
                    None => {}
                }
            }
        }
        let mut references = 0u64;
        for summary in &out.summaries {
            if !summary.playable || summary.pitch_destinations == 0 {
                continue;
            }
            references = references.saturating_add(u64::from(summary.pitch_destinations));
            let Some((position, tuning)) = ir
                .tunings
                .iter()
                .enumerate()
                .find(|(_, entry)| entry.scope() == summary.scope)
            else {
                continue;
            };
            if !tunings.iter().any(|index| {
                ir.tunings
                    .get(*index)
                    .is_some_and(|earlier| earlier.tuning() == tuning.tuning())
            }) {
                tunings.push(position);
            }
        }
        out.tuning_bytes = PreparedBytes::measured(
            (tunings.len() as u64)
                .saturating_mul(PreparedTuning::prepared_bytes())
                .saturating_add(
                    references.saturating_mul(size_of::<crate::plan::TuningSlot>() as u64),
                ),
        );
        let mut references = 0u64;
        for node in &ir.nodes {
            if matches!(
                node.kind(),
                IrNodeKind::Send { .. } | IrNodeKind::PostFaderSend { .. }
            ) {
                sends.push((node.scope(), node.id()));
            }
            let (IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. }) =
                node.kind()
            else {
                continue;
            };
            references = references.saturating_add(1);
            let Some(map) = ir.maps.get(map.index()) else {
                continue;
            };
            for zone in map.zones() {
                let Some(sample) = ir.samples.get(zone.sample().index()) else {
                    continue;
                };
                if !samples
                    .iter()
                    .any(|index| ir.samples.get(*index) == Some(sample))
                {
                    samples.push(zone.sample().index());
                }
            }
        }
        let tables = samples
            .iter()
            .filter_map(|index| ir.samples.get(*index))
            .fold(0u64, |total, sample| {
                total.saturating_add(sample.prepared_bytes())
            });
        out.sample_bytes = PreparedBytes::measured(tables.saturating_add(
            references.saturating_mul(size_of::<crate::plan::SampleSlot>() as u64),
        ));
        sends.sort_unstable();
        let mut run = 0u32;
        let mut previous = None;
        let mut maximum = 0u32;
        for (scope, id) in sends {
            run = if previous == Some(scope) {
                run.saturating_add(1)
            } else {
                1
            };
            if run > maximum {
                maximum = run;
                out.busiest_send = Some(id);
            }
            previous = Some(scope);
        }
        out.sends = SendCount::measured(maximum);
        for edge in &ir.edges {
            fanouts.push(edge.from());
            let (Some(source), Some(target)) =
                (out.node(ir, edge.from().0), out.node(ir, edge.to().0))
            else {
                continue;
            };
            let source_layout = ir
                .descriptor(source.kind())
                .and_then(|descriptor| {
                    descriptor
                        .ports
                        .iter()
                        .find(|port| {
                            port.id() == edge.from().1
                                && port.direction() == crate::validate::PortDirection::Output
                        })
                        .map(|port| port.layout())
                })
                .unwrap_or(crate::quantities::ChannelLayout::Mono);
            if matches!(target.kind(), IrNodeKind::Output)
                && source_layout == crate::quantities::ChannelLayout::Mono
            {
                out.reached_mono_output = true;
            }
            if source.scope().is_voice() && !target.scope().is_voice() {
                boundary.push(source.id());
            }
            if let Some(port) = ir.descriptor(target.kind()).and_then(|descriptor| {
                descriptor.ports.iter().find(|port| {
                    port.id() == edge.to().1
                        && port.direction() == crate::validate::PortDirection::Input
                })
            }) {
                inputs.push(InputCable {
                    target: edge.to(),
                    widens: source_layout != port.layout(),
                    summed: port.fan_in() == crate::validate::FanIn::Summed,
                    instances: ir.scope_voice_instances(target.scope()).get(),
                });
            }
        }
        for edge in &ir.modulations {
            if let Some(signal) = edge.source_signal() {
                fanouts.push(signal);
            }
            targets.push(edge.target());
        }
        fanouts.sort_unstable();
        let mut run = 0u32;
        let mut previous = None;
        for (at, port) in fanouts.iter().copied().enumerate() {
            run = if previous == Some(port) {
                run.saturating_add(1)
            } else {
                1
            };
            previous = Some(port);
            if fanouts.get(at + 1).is_none_or(|next| *next != port) && run > out.fan_out.get() {
                out.fan_out = FanOut::measured(run);
                out.fan_out_port = Some(port);
            }
        }
        targets.sort_unstable();
        targets.dedup();
        let mut rows = 0u32;
        for (node, parameter) in targets {
            let Some(node) = out.node(ir, node) else {
                continue;
            };
            if ir.descriptor(node.kind()).is_some_and(|descriptor| {
                descriptor.controls.iter().any(|spec| {
                    spec.parameter == parameter && spec.rate == crate::plan::ControlRate::Sample
                })
            }) {
                rows = rows.saturating_add(ir.scope_voice_instances(node.scope()).get());
            }
        }
        out.modulated_rows = ModulatedControlRowCount(rows);
        boundary.sort_unstable();
        boundary.dedup();
        out.voice_sources = boundary;
        inputs.sort_unstable_by_key(|input| input.target);
        let mut cursor = 0usize;
        let mut total = 0u64;
        while let Some(first) = inputs.get(cursor) {
            let mut end = cursor;
            let mut cables = 0u64;
            let mut widened = 0u64;
            while let Some(input) = inputs.get(end) {
                if input.target != first.target {
                    break;
                }
                cables = cables.saturating_add(1);
                widened = widened.saturating_add(u64::from(input.widens));
                end += 1;
            }
            let accumulates = if first.summed {
                cables.saturating_sub(1)
            } else {
                0
            };
            total = total.saturating_add(
                widened
                    .saturating_add(accumulates)
                    .saturating_mul(u64::from(first.instances)),
            );
            cursor = end;
        }
        out.input_records = InputExpansionRecords(total);
        out
    }
}
fn root(parent: &mut [usize], mut at: usize) -> usize {
    while let Some(&up) = parent.get(at) {
        if up == at {
            break;
        }
        let grand = parent.get(up).copied().unwrap_or(up);
        if let Some(slot) = parent.get_mut(at) {
            *slot = grand;
        }
        at = up;
    }
    at
}
pub(super) fn requires_context(ir: &GraphIr, kind: IrNodeKind) -> bool {
    if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } = kind {
        ir.map_of(map).is_some_and(|map| {
            map.selection_policy() == crate::sample::SampleSelectionPolicy::FirstMatch
        })
    } else {
        false
    }
}

#[cfg(test)]
mod tests;

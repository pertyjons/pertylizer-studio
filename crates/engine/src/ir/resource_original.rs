//! Parent 97448fd7 resource methods; names and dependency adapters only.
use super::*;

impl GraphIr {
    pub(crate) fn node_original(&self, id: NodeId) -> Option<&IrNode> {
        self.nodes.iter().find(|node| node.id() == id)
    }

    pub(crate) fn tuning_bytes_original(&self) -> u64 {
        let mut distinct: Vec<&PreparedTuning> = Vec::new();
        let mut references = 0_u64;
        for summary in self.island_summaries_original() {
            if !summary.playable || summary.pitch_destinations == 0 {
                continue;
            }
            references = references.saturating_add(u64::from(summary.pitch_destinations));
            let Some(tuning) = self.tuning_of(summary.scope) else {
                // Admission refuses this plan; the row still owes a figure, and the
                // references are real whether or not a table backs them.
                continue;
            };
            // Compared by **content**, not by digest: a digest is a 64-bit hash, and two
            // scales colliding on one would be charged as a single table here while
            // resolving through a single table there. At most one comparison per scope, and
            // a plan has five.
            if !distinct.contains(&tuning) {
                distinct.push(tuning);
            }
        }
        let tables =
            (distinct.len() as u64).saturating_mul(crate::tuning::PreparedTuning::prepared_bytes());
        tables
            .saturating_add(references.saturating_mul(size_of::<crate::plan::TuningSlot>() as u64))
    }

    pub(crate) fn sample_bytes_original(&self) -> u64 {
        let mut distinct: Vec<&PreparedSample> = Vec::new();
        let mut references = 0_u64;
        for node in &self.nodes {
            let (IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. }) =
                node.kind()
            else {
                continue;
            };
            references = references.saturating_add(1);
            let Some(map) = self.maps.get(map.index()) else {
                continue;
            };
            for zone in map.zones() {
                let Some(sample) = self.samples.get(zone.sample().index()) else {
                    continue;
                };
                if !distinct.contains(&sample) {
                    distinct.push(sample);
                }
            }
        }
        let tables = distinct.iter().fold(0_u64, |total, sample| {
            total.saturating_add(sample.prepared_bytes())
        });
        tables
            .saturating_add(references.saturating_mul(size_of::<crate::plan::SampleSlot>() as u64))
    }

    pub(crate) fn max_writes_per_note_original(&self) -> WritesPerNote {
        self.island_summaries_original()
            .into_iter()
            .filter(|summary| summary.playable)
            .map(|summary| WritesPerNote::with_magnitudes(summary.magnitudes))
            .max()
            .unwrap_or(WritesPerNote::GATE_ONLY)
    }

    pub(crate) fn note_islands_original(&self) -> std::collections::HashMap<NodeId, u32> {
        let index: std::collections::HashMap<NodeId, usize> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (node.id(), position))
            .collect();
        let mut parent: Vec<usize> = (0..self.nodes.len()).collect();
        fn root(parent: &mut [usize], mut at: usize) -> usize {
            while let Some(&up) = parent.get(at) {
                if up == at {
                    break;
                }
                // Path halving: point at the grandparent on the way up.
                let grand = parent.get(up).copied().unwrap_or(up);
                if let Some(slot) = parent.get_mut(at) {
                    *slot = grand;
                }
                at = up;
            }
            at
        }
        let mut join = |a: NodeId, b: NodeId| {
            let (Some(&a), Some(&b)) = (index.get(&a), index.get(&b)) else {
                return;
            };
            let (Some(scope_a), Some(scope_b)) = (self.nodes.get(a), self.nodes.get(b)) else {
                return;
            };
            if scope_a.scope() != scope_b.scope() {
                return;
            }
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            if ra != rb {
                // The lower position roots, so an island is numbered by its first node.
                let (low, high) = if ra < rb { (ra, rb) } else { (rb, ra) };
                if let Some(slot) = parent.get_mut(high) {
                    *slot = low;
                }
            }
        };
        for edge in &self.edges {
            join(edge.from().0, edge.to().0);
        }
        for modulation in &self.modulations {
            join(modulation.source_node(), modulation.target().0);
        }
        for node in &self.nodes {
            let (IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program }) = node.kind()
            else {
                continue;
            };
            let Some(script) = self.scripts.get(program.index()) else {
                continue;
            };
            for source in script.external_sources() {
                let from = match source {
                    crate::script::ScriptSource::Signal { node, .. }
                    | crate::script::ScriptSource::AudioSignal { node, .. }
                    | crate::script::ScriptSource::Parameter { node, .. } => node,
                    crate::script::ScriptSource::Constant(_) => continue,
                };
                join(from, node.id());
            }
        }
        self.nodes
            .iter()
            .enumerate()
            .map(|(position, node)| {
                let island = root(&mut parent, position);
                (node.id(), u32::try_from(island).unwrap_or(u32::MAX))
            })
            .collect()
    }

    pub(super) fn island_summaries_original(&self) -> Vec<ScopeSummary> {
        let islands = self.note_islands_original();
        let mut summaries: Vec<ScopeSummary> = Vec::new();
        let mut position_of: std::collections::HashMap<u32, usize> =
            std::collections::HashMap::new();
        for node in &self.nodes {
            let scope = node.scope();
            let island = islands.get(&node.id()).copied().unwrap_or(u32::MAX);
            let index = match position_of.get(&island) {
                Some(index) => *index,
                None => {
                    summaries.push(ScopeSummary {
                        scope,
                        playable: false,
                        magnitudes: 0,
                        pitch_destinations: 0,
                    });
                    position_of.insert(island, summaries.len() - 1);
                    summaries.len() - 1
                }
            };
            let Some(descriptor) = self.descriptor(node.kind()) else {
                continue;
            };
            let Some(summary) = summaries.get_mut(index) else {
                continue;
            };
            if descriptor.note_control.is_some() {
                summary.playable = true;
            }
            if self.sampler_requires_context_original(node.id()) {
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
                        | crate::node::NoteMagnitude::Trigger
                        | crate::node::NoteMagnitude::Source(_),
                    ) => {
                        summary.magnitudes = summary.magnitudes.saturating_add(1);
                    }
                    None => {}
                }
            }
        }
        summaries
    }

    pub(crate) fn peak_fan_out_original(&self) -> (crate::quantities::FanOut, IrObject) {
        // A modulation edge leaves a port as a cable does and is read from it as one is
        // (`SOUND-INV-027`), so it counts toward that port's fan-out.
        let mut sources: Vec<(NodeId, PortId)> = self
            .edges
            .iter()
            .map(crate::ir::IrEdge::from)
            .chain(
                self.modulations
                    .iter()
                    .filter_map(IrModulation::source_signal),
            )
            .collect();
        sources.sort_unstable();

        let mut peak = (0_u32, IrObject::Plan);
        let mut run = 0_u32;
        let mut index = 0;
        while index < sources.len() {
            run = run.saturating_add(1);
            let is_last_of_run = sources
                .get(index + 1)
                .is_none_or(|next| *next != sources[index]);
            if is_last_of_run {
                if run > peak.0 {
                    let (node, port) = sources[index];
                    peak = (run, IrObject::Port(node, port));
                }
                run = 0;
            }
            index += 1;
        }
        (crate::quantities::FanOut::measured(peak.0), peak.1)
    }

    pub(crate) fn modulated_sample_positioned_rows_original(&self) -> u32 {
        let voices = self.voice_instances().get();
        let mut targets: Vec<(NodeId, ParameterId)> =
            self.modulations.iter().map(IrModulation::target).collect();
        targets.sort_unstable();
        targets.dedup();
        targets.iter().fold(0_u32, |total, (node, parameter)| {
            let Some(declared) = self.node_original(*node) else {
                return total;
            };
            let sample_positioned = self.descriptor(declared.kind()).is_some_and(|descriptor| {
                descriptor.controls.iter().any(|spec| {
                    spec.parameter == *parameter && spec.rate == crate::plan::ControlRate::Sample
                })
            });
            if !sample_positioned {
                return total;
            }
            let instances = if declared.scope() == ExecutionScope::Voice {
                voices
            } else {
                1
            };
            total.saturating_add(instances)
        })
    }

    pub(crate) fn steal_expansion_original(&self) -> WritesPerNote {
        if !self.declarations.stealing.steals() {
            return WritesPerNote::GATE_ONLY;
        }
        let voice_nodes = self
            .nodes
            .iter()
            .filter(|node| {
                node.scope() == ExecutionScope::Voice && self.descriptor(node.kind()).is_some()
            })
            .count();
        let sums = crate::compile::resource_original::voice_sum_sources_original(self)
            .iter()
            .map(|id| self.output_count(*id))
            .fold(0_usize, usize::saturating_add);
        WritesPerNote::at_least(u32::try_from(voice_nodes.saturating_add(sums)).unwrap_or(u32::MAX))
    }

    pub(crate) fn sampler_requires_context_original(&self, node: NodeId) -> bool {
        self.nodes
            .iter()
            .find(|entry| entry.id() == node)
            .is_some_and(|entry| {
                if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } =
                    entry.kind()
                {
                    self.map_of(map).is_some_and(|map| {
                        map.selection_policy() == crate::sample::SampleSelectionPolicy::FirstMatch
                    })
                } else {
                    false
                }
            })
    }
}

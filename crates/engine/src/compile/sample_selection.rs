//! Which samples a plan carries, and the slot each sample reference resolves to.
use crate::{
    ir::{GraphIr, IrNodeKind},
    plan::{PlanId, SampleSlot},
    sample::PreparedSample,
};

pub(super) struct SampleSelection {
    pub(super) prepared_samples: Vec<PreparedSample>,
    pub(super) sample_slots: Vec<Option<SampleSlot>>,
}
impl SampleSelection {
    pub(super) fn new(ir: &GraphIr, plan: PlanId) -> Self {
        // ADR-0026 clause 3: only references reached by sampler maps receive a slot.
        // Compare by full content, never just digest. First reached IR order wins,
        // so equal references share the original plan-local slot and PCM Arc.
        let mut reached = vec![false; ir.samples().len()];
        for node in ir.nodes() {
            if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } =
                node.kind()
                && let Some(map) = ir.map_of(map)
            {
                for zone in map.zones() {
                    if let Some(flag) = reached.get_mut(zone.sample().index()) {
                        *flag = true;
                    }
                }
            }
        }
        let mut prepared_samples: Vec<PreparedSample> = Vec::new();
        let sample_slots = ir
            .samples()
            .iter()
            .zip(reached)
            .map(|(sample, reached)| {
                reached.then(|| {
                    let index = prepared_samples
                        .iter()
                        .position(|held| held == sample)
                        .unwrap_or_else(|| {
                            prepared_samples.push(sample.clone());
                            prepared_samples.len() - 1
                        });
                    SampleSlot::new(plan, index)
                })
            })
            .collect();
        Self {
            prepared_samples,
            sample_slots,
        }
    }
}

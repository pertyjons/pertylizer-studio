//! Aggregate selector preparation admission before lowering allocates anything.
use super::*;
use crate::{
    quantities::{SamplerSelectionWork, SamplerZoneCount},
    sample::{SampleSelectionPolicy, selection::SelectionRequirements},
};

#[derive(Default)]
struct Totals {
    zones: u32,
    work: u64,
    prepared: u64,
    scratch: u64,
}
fn totals(ir: &GraphIr) -> Option<Totals> {
    let mut sum = Totals::default();
    for node in ir.nodes() {
        let (IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. }) = node.kind()
        else {
            continue;
        };
        let map = ir.map_of(map)?;
        if map.selection_policy() != SampleSelectionPolicy::FirstMatch {
            continue;
        }
        let required = SelectionRequirements::for_map(map).ok()?;
        sum.zones = sum.zones.checked_add(required.zones().get())?;
        sum.work = sum.work.checked_add(required.work().get())?;
        sum.prepared = sum
            .prepared
            .checked_add(required.prepared_map_bytes().ok()?.get())?;
        sum.scratch = sum.scratch.max(required.scratch().get());
    }
    Some(sum)
}
pub(super) fn rows(ir: &GraphIr, profile: &HostProfile) -> [ResourceRow; 4] {
    let requested = totals(ir);
    let cap = profile.limits().sampler_selection();
    let values = requested
        .map(|sum| {
            [
                ResourceAmount::SamplerZones(SamplerZoneCount::measured(sum.zones)),
                ResourceAmount::SamplerWork(SamplerSelectionWork::measured(sum.work)),
                ResourceAmount::Bytes(PreparedBytes::measured(sum.prepared)),
                ResourceAmount::Bytes(PreparedBytes::measured(sum.scratch)),
            ]
        })
        .unwrap_or([ResourceAmount::SamplerPreparationUnavailable; 4]);
    let available = [
        ResourceAmount::SamplerZones(cap.map_or(SamplerZoneCount::measured(0), |cap| cap.zones())),
        ResourceAmount::SamplerWork(
            cap.map_or(SamplerSelectionWork::measured(0), |cap| cap.work()),
        ),
        ResourceAmount::Bytes(cap.map_or(PreparedBytes::NONE, |cap| cap.prepared())),
        ResourceAmount::Bytes(cap.map_or(PreparedBytes::NONE, |cap| cap.scratch())),
    ];
    let fields = [
        ResourceField::SamplerSelectionZones,
        ResourceField::SamplerSelectionWork,
        ResourceField::SamplerSelectionPreparedBytes,
        ResourceField::SamplerSelectionScratchBytes,
    ];
    std::array::from_fn(|index| {
        ResourceRow::new(
            fields[index],
            values[index],
            available[index],
            IrObject::Plan,
        )
    })
}

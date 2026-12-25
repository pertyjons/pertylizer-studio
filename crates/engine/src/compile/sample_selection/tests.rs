use super::*;
use crate::{
    compile::storage::faults,
    compile::{
        self, ArenaPolicy, PlanPreparation, RenderConfig, lookup_original,
        sampler_map_tests as fixture,
    },
    ir::{ExecutionScope, NodeId, PortId, SignalDomain},
    sample::{SampleMap, SampleMapRef, SampleRef, SampleZone},
    tests::render_allocation::measure_allocations,
};

// Complete selection block from parent 65f6397d. This oracle does not call the
// replacement factory, quote, or fault-aware reservation helper.
fn original(ir: &GraphIr, plan_id: PlanId) -> (Vec<PreparedSample>, Vec<Option<SampleSlot>>) {
    // ADR-0026 clause 3: the plan's sample table, one entry per **distinct** sample the IR
    // holds, compared by content as the tunings are and for the same reason — a digest is
    // a hash and a collision would have two zones read one buffer. Every IR reference
    // resolves to a slot here, and that resolution is what the prepare context carries.
    // Only the samples a sampler node reaches through its map are prepared into the plan:
    // `GraphIr::sample_bytes` charges exactly that set, and a sample the IR holds but no
    // sampler plays must not be allocated unpaid for. An independent read found every IR
    // sample prepared. An unreached reference resolves to no slot.
    let mut reached = vec![false; ir.samples().len()];
    for node in ir.nodes() {
        if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } = node.kind()
            && let Some(map) = ir.map_of(map)
        {
            for zone in map.zones() {
                if let Some(flag) = reached.get_mut(zone.sample().index()) {
                    *flag = true;
                }
            }
        }
    }
    let mut prepared_samples: Vec<crate::sample::PreparedSample> = Vec::new();
    let sample_slots: Vec<Option<crate::plan::SampleSlot>> = ir
        .samples()
        .iter()
        .zip(reached)
        .map(|(sample, reached)| {
            if !reached {
                return None;
            }
            let index = prepared_samples
                .iter()
                .position(|held| held == sample)
                .unwrap_or_else(|| {
                    prepared_samples.push(sample.clone());
                    prepared_samples.len() - 1
                });
            Some(crate::plan::SampleSlot::new(plan_id, index))
        })
        .collect();

    (prepared_samples, sample_slots)
}

fn graph(references: &[u32], with_sampler: bool, samples: usize) -> GraphIr {
    let mut b = GraphIr::builder();
    for index in 0..samples {
        // Separate allocations for equal contents exercise content equality, not
        // Arc-pointer deduplication. Index 2 is a different sample of equal shape.
        b = b.sample(if index == 2 {
            PreparedSample::prepare(
                vec![0.5; 64],
                crate::quantities::ChannelLayout::Mono,
                crate::quantities::SampleRate::new(48_000.0).unwrap(),
            )
            .unwrap()
        } else {
            fixture::sample()
        });
    }
    let zones = references
        .iter()
        .map(|index| {
            let zone = fixture::zone();
            SampleZone::new(SampleRef::new(*index), zone.root(), zone.region())
        })
        .collect();
    b = b.sample_map(SampleMap::first_match(zones));
    if with_sampler {
        b = b
            .node(
                NodeId::new(7),
                fixture::sampler(SampleMapRef::new(0)),
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(7), PortId::FIRST),
                (NodeId::new(1), PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    b.node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap()
}

#[test]
fn selection_matches_parent_contents_slots_sharing_and_capacity() {
    for ir in [
        graph(&[], false, 0),
        graph(&[0], false, 4),
        graph(&[0], true, 4),
        graph(&[2, 1, 0, 2], true, 4),
        graph(&[2, 1], true, 4),
    ] {
        let expected = original(&ir, PlanId::FILL);
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(SampleSelectionStorageQuote::for_graph(&ir).unwrap())
            )
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let mut owner = None;
        let allocation =
            measure_allocations(|| owner = Some(SampleSelection::new(&ir, PlanId::FILL).unwrap()));
        let owner = owner.unwrap();
        assert_eq!(owner.prepared_samples, expected.0);
        assert_eq!(owner.sample_slots, expected.1);
        assert!(allocation.bytes_max <= quote.construction_backing_bound().get());
        let retained = STORAGE
            .bytes::<PreparedSample>(owner.prepared_samples.capacity())
            .unwrap();
        let slots = STORAGE
            .bytes::<Option<SampleSlot>>(owner.sample_slots.capacity())
            .unwrap();
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(STORAGE.add(retained, slots).unwrap().get()).unwrap()
        );
        assert!(retained <= quote.retained_backing_bound());
        // Every held sample shares the first content-equal reached source backing.
        for (index, slot) in owner.sample_slots.iter().enumerate() {
            if let Some(slot) = slot {
                let first = owner
                    .sample_slots
                    .iter()
                    .position(|other| other == &Some(*slot))
                    .unwrap();
                let held = owner
                    .prepared_samples
                    .iter()
                    .find(|held| *held == &ir.samples()[index])
                    .unwrap();
                assert!(std::sync::Arc::ptr_eq(
                    &held.frames,
                    &ir.samples()[first].frames
                ));
            }
        }
        if ir.nodes().len() > 1 && ir.samples().len() == 4 {
            assert_eq!(
                owner.prepared_samples.capacity(),
                owner.sample_slots.iter().filter(|s| s.is_some()).count()
            );
        }
    }
    let duplicate = SampleSelection::new(&graph(&[2, 1, 0, 2], true, 4), PlanId::FILL).unwrap();
    assert_eq!(duplicate.prepared_samples.len(), 2);
    assert_eq!(duplicate.prepared_samples.capacity(), 3);
    assert_eq!(duplicate.sample_slots[0], duplicate.sample_slots[1]);
    assert_ne!(duplicate.sample_slots[1], duplicate.sample_slots[2]);
    assert_eq!(duplicate.sample_slots[3], None);
}

#[test]
fn all_factory_refusals_drop_arrays_and_sample_arcs() {
    for ir in [
        graph(&[], false, 0),
        graph(&[0], false, 4),
        graph(&[2, 1, 0, 2], true, 4),
    ] {
        let mut roles = vec![];
        if !ir.samples().is_empty() {
            roles.push("sample reach flags");
        }
        if ir.nodes().len() > 1 {
            roles.push("selected sample records");
        }
        if !ir.samples().is_empty() {
            roles.push("sample reference slots");
        }
        let counts: Vec<_> = ir
            .samples()
            .iter()
            .map(|s| std::sync::Arc::strong_count(&s.frames))
            .collect();
        for once in [false, true] {
            for rank in 0..=roles.len() {
                let allocation = measure_allocations(|| {
                    let body = || SampleSelection::new(&ir, PlanId::FILL);
                    let result = if once {
                        faults::once_after(PreparationStage::SampleSelection, rank, body)
                    } else {
                        faults::after(PreparationStage::SampleSelection, rank, body)
                    };
                    if rank == roles.len() {
                        assert!(result.is_ok());
                    } else {
                        assert!(
                            matches!(result, Err(PreparationStorageError::Allocation { stage: PreparationStage::SampleSelection, role }) if role == roles[rank])
                        );
                    }
                    drop(result);
                });
                assert_eq!(allocation.bytes_current, 0);
                assert_eq!(
                    ir.samples()
                        .iter()
                        .map(|s| std::sync::Arc::strong_count(&s.frames))
                        .collect::<Vec<_>>(),
                    counts
                );
            }
        }
    }
    let zero = SampleSelectionStorageQuote::for_references(PreparationEntries::new(0)).unwrap();
    assert_eq!(zero.construction_backing_bound(), PreparedBytes::NONE);
    assert_eq!(zero.retained_backing_bound(), PreparedBytes::NONE);
    assert!(matches!(
        SampleSelectionStorageQuote::for_references(PreparationEntries::new(usize::MAX)),
        Err(PreparationStorageError::Layout {
            stage: PreparationStage::SampleSelection
        })
    ));
}

// Singleton samplers are admitted by the ordinary harness profile. The direct
// selection fixtures above also cover repeated FirstMatch zones without admission.
fn admitted_graph(references: &[u32]) -> GraphIr {
    let sources = graph(&[], false, 4);
    let mut b = GraphIr::builder();
    for sample in sources.samples() {
        b = b.sample(sample.clone());
    }
    for (at, reference) in references.iter().enumerate() {
        let zone = fixture::zone();
        let map = SampleMapRef::new(u32::try_from(at).unwrap());
        let id = NodeId::new(u32::try_from(at).unwrap() + 10);
        b = b
            .sample_map(SampleMap::new(vec![SampleZone::new(
                SampleRef::new(*reference),
                zone.root(),
                zone.region(),
            )]))
            .node(id, fixture::sampler(map), ExecutionScope::Global)
            .connect(
                (id, PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    b.node(NodeId::new(2), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(1), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}

#[test]
fn full_sampler_lowering_matches_parent_and_compiler_refusals_propagate() {
    for ir in [admitted_graph(&[0]), admitted_graph(&[2, 1, 0, 2])] {
        let profile = crate::profile::HostProfile::harness(
            crate::quantities::SampleRate::new(48_000.0).unwrap(),
            crate::time::FrameCount::new(256),
            crate::quantities::ChannelLayout::Stereo,
        )
        .unwrap();
        let validated =
            crate::validate::validate(&ir, profile.capabilities().channel_layout()).unwrap();
        let paths = crate::latency::analyze(
            &ir,
            validated.order(),
            profile.capabilities().sample_rate(),
            ir.declarations().compensation,
        )
        .unwrap();
        let mut new_warnings = vec![];
        let mut old_warnings = vec![];
        let mut new_preparation = crate::sample::preparation::NativeSamplerPreparation;
        let mut old_preparation = crate::sample::preparation::NativeSamplerPreparation;
        let new = compile::lower(
            &ir,
            &profile,
            &validated,
            &mut new_warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut new_preparation,
            },
        )
        .unwrap();
        let old = lookup_original::lower_original(
            &ir,
            &profile,
            &validated,
            &mut old_warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut old_preparation,
            },
        )
        .unwrap();
        assert!(new.fault.is_none(), "{:?}", new.fault);
        assert_eq!(new.fault, old.fault);
        assert_eq!(new_warnings, old_warnings);
        assert_eq!(
            new.into_plan(&profile, ir.declarations(), paths.clone())
                .unwrap(),
            old.into_plan(&profile, ir.declarations(), paths).unwrap()
        );
        let config = RenderConfig::new(profile);
        let baseline =
            compile::compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || Some(PlanId::FILL));
        assert!(baseline.plan().is_ok());
        for once in [false, true] {
            for rank in 0..=3 {
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile::compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::SampleSelection, rank, body)
                    } else {
                        faults::after(PreparationStage::SampleSelection, rank, body)
                    };
                    if rank == 3 {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(crate::diagnostics::CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::SampleSelection,
                                    ..
                                }
                            ))
                        ));
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
            }
        }
    }
}

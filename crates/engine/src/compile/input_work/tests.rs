use super::*;
use crate::{
    compile::{
        self, ArenaPolicy, CompileError, CompileWarning, PlanPreparation, RenderConfig,
        lookup_original, lowering_schedule::tests as schedule, lowering_tables::tests as tables,
        modulation_work::tests as modulation, post_lowering_tests, routing::tests as routing,
        storage::faults,
    },
    ir::IrNodeKind,
    plan::PlanId,
    tests::render_allocation::measure_allocations,
    time::PlanPosition,
};
use std::collections::HashMap;
fn backing(work: &Work) -> PreparedBytes {
    let mut bytes = PreparedBytes::NONE;
    for term in [
        STORAGE
            .bytes::<VoiceRow>(work.voice_slots.index.capacity())
            .unwrap(),
        STORAGE
            .bytes::<BufferSlot>(work.voice_slots.payload.capacity())
            .unwrap(),
        STORAGE
            .bytes::<AlignedRow>(work.aligned.index.capacity())
            .unwrap(),
        STORAGE
            .bytes::<BufferSlot>(work.aligned.payload.capacity())
            .unwrap(),
        STORAGE
            .bytes::<(usize, BufferSlot)>(work.compensation_sources.rows.capacity())
            .unwrap(),
        STORAGE
            .bytes::<BoundInput>(work.bound.rows.capacity())
            .unwrap(),
        STORAGE
            .bytes::<BufferSlot>(work.additional.rows.capacity())
            .unwrap(),
        STORAGE
            .bytes::<BufferSlot>(work.outs.rows.capacity())
            .unwrap(),
    ] {
        bytes = STORAGE.add(bytes, term).unwrap();
    }
    bytes
}
#[test]
fn graph_quote_covers_all_eight_capacities_and_construction_peak_without_retention() {
    for ir in [
        tables::graph(3, true, false, true),
        tables::graph(1, false, false, false),
        routing::rich(false, false),
        schedule::feedback(),
        modulation::graph(3, true, false, true),
        post_lowering_tests::fixture(2, false, false, true),
        tables::global_monitor(),
        GraphIr::empty(),
    ] {
        let (_, paths) = tables::analyzed(&ir);
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(InputWorkStorageQuote::for_graph(&ir, &paths).unwrap())
            )
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let shape = InputWorkShape::for_graph(&ir, &paths).unwrap();
        let mut held = None;
        let allocation = measure_allocations(|| held = Some(Work::new(&ir, &paths).unwrap()));
        let work = held.unwrap();
        assert_eq!(backing(&work), quote.construction_backing_bound());
        assert_eq!(allocation.bytes_max, backing(&work).get());
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(backing(&work).get()).unwrap()
        );
        assert_eq!(quote.retained_backing_bound(), PreparedBytes::NONE);
        assert_eq!(work.voice_slots.index.len(), shape.voice_nodes.get());
        assert_eq!(work.aligned.index.len(), shape.aligned_edges.get());
        if ir
            .nodes()
            .iter()
            .any(|n| matches!(n.kind(), IrNodeKind::Compressor { .. }))
        {
            assert_eq!(allocation.count_total, 8);
            assert!(shape.voice_nodes.get() > 0);
            assert!(shape.aligned_edges.get() > 0);
            assert!(shape.additional.get() > 0);
        }
        // Fixed storage starts unpublished: initialized placeholder values never escape.
        for row in &work.voice_slots.index {
            assert!(work.voice_slots.get(&row.id).unwrap().is_none());
        }
        for row in &work.aligned.index {
            assert!(work.aligned.get(&row.edge).unwrap().is_none());
        }
        assert!(work.additional.rows().is_empty());
        assert_eq!(work.additional.rows.capacity(), shape.additional.get());
        let allocation = measure_allocations(|| drop(Work::new(&ir, &paths).unwrap()));
        assert_eq!(allocation.bytes_current, 0);
    }
}
#[test]
fn voice_rows_preserve_identity_last_wins_shorter_and_present_empty_without_allocation() {
    let ir = tables::graph(3, true, false, true);
    let (_, paths) = tables::analyzed(&ir);
    let mut work = Work::new(&ir, &paths).unwrap();
    let id = work.voice_slots.index[0].id;
    let other = work.voice_slots.index[1].id;
    let unknown = NodeId::new(u32::MAX);
    let mut old = HashMap::new();
    let a = [
        BufferSlot::new(90),
        BufferSlot::new(17),
        BufferSlot::new(200),
    ];
    for values in [&a[..], &a[..1], &a[..0], &a[1..]] {
        old.insert(id, values.to_vec());
        assert_eq!(
            measure_allocations(|| {
                work.voice_slots.insert(id, values).unwrap();
                assert_eq!(
                    work.voice_slots.get(&id).unwrap(),
                    old.get(&id).map(Vec::as_slice)
                );
                assert!(work.voice_slots.get(&other).unwrap().is_none());
                assert!(work.voice_slots.get(&unknown).unwrap().is_none());
            })
            .count_total,
            0
        );
    }
    let before = work.voice_slots.get(&id).unwrap().unwrap().to_vec();
    assert!(work.voice_slots.insert(unknown, &a).is_err());
    assert!(
        work.voice_slots
            .insert(id, &[BufferSlot::new(0); 4])
            .is_err()
    );
    assert_eq!(work.voice_slots.get(&id).unwrap().unwrap(), before);
    work.voice_slots.insert(other, &a).unwrap();
    assert_eq!(work.voice_slots.get(&other).unwrap(), Some(&a[..]));
    assert_eq!(work.voice_slots.get(&id).unwrap().unwrap(), before);
    work.voice_slots.index[0].published = Some(PreparationEntries::new(4));
    assert!(matches!(
        work.voice_slots.get(&id),
        Err(PreparationStorageError::Capacity {
            role: "input work published length",
            ..
        })
    ));
}
#[test]
fn aligned_rows_preserve_compacted_holes_overwrite_empty_and_active_target_isolation() {
    let ir = tables::graph(3, true, false, false);
    let (_, paths) = tables::analyzed(&ir);
    let mut work = Work::new(&ir, &paths).unwrap();
    assert!(!work.aligned.index.is_empty());
    let (target, edge) = (work.aligned.index[0].target, work.aligned.index[0].edge);
    let unknown = NodeId::new(u32::MAX);
    let surviving = [(0, BufferSlot::new(70)), (2, BufferSlot::new(72))];
    let mut old: HashMap<EdgeId, Vec<BufferSlot>> = HashMap::new();
    old.insert(edge, surviving.iter().map(|(_, buffer)| *buffer).collect());
    let mut first_groups = 0;
    assert_eq!(
        measure_allocations(|| {
            work.aligned.begin_node(target).unwrap();
            assert!(work.aligned.get(&edge).unwrap().is_none());
            let mut writer = work.aligned.begin(edge).unwrap();
            for (_, buffer) in surviving {
                if writer.is_empty() {
                    first_groups += 1;
                }
                writer.push(buffer).unwrap();
            }
            writer.finish();
            let buffers = work.aligned.get(&edge).unwrap().unwrap();
            assert_eq!(buffers, old[&edge]);
            assert_eq!(buffers.get(1), Some(&BufferSlot::new(72)));
            assert!(buffers.get(2).is_none());
            work.aligned.begin_node(unknown).unwrap();
            assert!(work.aligned.get(&edge).unwrap().is_none());
            assert!(work.aligned.begin(edge).is_err());
            work.aligned.begin_node(target).unwrap();
            assert!(work.aligned.get(&edge).unwrap().is_none());
        })
        .count_total,
        0
    );
    assert_eq!(first_groups, 1);
    // A second port visiting the same edge replaces it, including a shorter/empty value.
    for values in [&surviving[..1], &surviving[..0]] {
        old.insert(edge, values.iter().map(|(_, buffer)| *buffer).collect());
        assert_eq!(
            measure_allocations(|| {
                let mut writer = work.aligned.begin(edge).unwrap();
                for (_, buffer) in values {
                    writer.push(*buffer).unwrap();
                }
                writer.finish();
                assert_eq!(
                    work.aligned.get(&edge).unwrap(),
                    old.get(&edge).map(Vec::as_slice)
                );
            })
            .count_total,
            0
        );
    }
    assert_eq!(work.aligned.get(&edge).unwrap(), Some(&[][..]));
    {
        let mut writer = work.aligned.begin(edge).unwrap();
        writer.push(BufferSlot::new(91)).unwrap();
        // No finish: a private partial candidate is never published.
    }
    assert!(work.aligned.get(&edge).unwrap().is_none());
    {
        let mut writer = work.aligned.begin(edge).unwrap();
        for i in 0..3 {
            writer.push(BufferSlot::new(i)).unwrap();
        }
        assert!(writer.push(BufferSlot::new(4)).is_err());
    }
    assert!(work.aligned.get(&edge).unwrap().is_none());
}
#[test]
fn known_aligned_targets_keep_distinct_segments_and_reset_only_the_selected_group() {
    let a = NodeId::new(2);
    let b = NodeId::new(9);
    let x = EdgeId::new(12);
    let y = EdgeId::new(7);
    let mut aligned = Aligned {
        index: vec![
            AlignedRow {
                target: a,
                edge: x,
                capacity: Span::from_len(0, 3).unwrap(),
                published: None,
            },
            AlignedRow {
                target: b,
                edge: y,
                capacity: Span::from_len(3, 3).unwrap(),
                published: None,
            },
        ],
        payload: vec![BufferSlot::new(0); 6],
        active: None,
    };
    assert_eq!(
        measure_allocations(|| {
            aligned.begin_node(a).unwrap();
            let mut writer = aligned.begin(x).unwrap();
            writer.push(BufferSlot::new(40)).unwrap();
            writer.finish();
            aligned.begin_node(b).unwrap();
            let mut writer = aligned.begin(y).unwrap();
            writer.push(BufferSlot::new(90)).unwrap();
            writer.finish();
            assert_eq!(aligned.get(&y).unwrap(), Some(&[BufferSlot::new(90)][..]));
            assert!(aligned.get(&x).unwrap().is_none());
            // The inactive row retains its own physical cells, but cannot be read by get.
            assert_eq!(
                aligned.index[0].capacity.slice(&aligned.payload).unwrap()[0],
                BufferSlot::new(40)
            );
            assert_eq!(aligned.index[0].published, Some(PreparationEntries::new(1)));
            aligned.begin_node(a).unwrap();
            assert!(aligned.get(&x).unwrap().is_none());
            assert!(aligned.get(&y).unwrap().is_none());
            assert_eq!(aligned.index[1].published, Some(PreparationEntries::new(1)));
            let mut writer = aligned.begin(x).unwrap();
            writer.push(BufferSlot::new(41)).unwrap();
            writer.finish();
            assert_eq!(aligned.get(&x).unwrap(), Some(&[BufferSlot::new(41)][..]));
            assert_eq!(
                aligned.index[1].capacity.slice(&aligned.payload).unwrap()[0],
                BufferSlot::new(90)
            );
            aligned.begin_node(b).unwrap();
            assert!(aligned.get(&y).unwrap().is_none());
        })
        .count_total,
        0
    );
}
// Frozen old per-port resolved-Vec behavior with an abstract aligned/ordinary input driver.
// This exercises cold missing/overfull-port cases, not native qualification of those graphs.
fn old_port(arrivals: &[(BufferSlot, bool)], one: bool) -> Vec<BufferSlot> {
    let mut resolved = Vec::new();
    for (buffer, aligned) in arrivals {
        if *aligned {
            resolved.push(*buffer);
            continue;
        }
        resolved.push(*buffer);
        if one {
            break;
        }
    }
    resolved
}
#[test]
fn flat_per_instance_spans_preserve_each_port_split_and_aligned_one_continue() {
    let arrivals = [
        (BufferSlot::new(10), true),
        (BufferSlot::new(12), true),
        (BufferSlot::new(14), false),
        (BufferSlot::new(16), false),
    ];
    let ports = MAX_INPUTS + 2;
    let mut expected = Vec::new();
    for _ in 0..2 {
        let mut inputs = [None; MAX_INPUTS];
        let mut additional = Vec::new();
        for port in 0..ports {
            let mut resolved = old_port(&arrivals, port % 2 == 0).into_iter();
            let first = resolved.next();
            additional.extend(resolved);
            if let Some(slot) = inputs.get_mut(port) {
                *slot = first;
            }
        }
        expected.push((inputs, additional));
    }
    let mut bound = Scratch::new(PreparationEntries::new(2), "test bound").unwrap();
    let mut additional = Scratch::new(
        PreparationEntries::new(ports * arrivals.len() * 2),
        "test summed",
    )
    .unwrap();
    let mut outs = Scratch::new(PreparationEntries::new(2), "test outs").unwrap();
    assert_eq!(
        measure_allocations(|| {
            for instance in 0..2 {
                let mut inputs = [None; MAX_INPUTS];
                let start = additional.mark();
                for port in 0..ports {
                    let mut first = None;
                    for (buffer, aligned) in arrivals {
                        if aligned {
                            resolve(&mut first, &mut additional, buffer).unwrap();
                            continue;
                        }
                        resolve(&mut first, &mut additional, buffer).unwrap();
                        if port % 2 == 0 {
                            break;
                        }
                    }
                    if let Some(slot) = inputs.get_mut(port) {
                        *slot = first;
                    }
                }
                bound
                    .push(BoundInput {
                        inputs,
                        additional: additional.span_from(start).unwrap(),
                    })
                    .unwrap();
                outs.push(BufferSlot::new(instance)).unwrap();
            }
            for (instance, (row, out)) in paired(&bound, &outs).unwrap().enumerate() {
                assert_eq!(row.inputs, expected[instance].0);
                assert_eq!(
                    additional.slice(row.additional).unwrap(),
                    expected[instance].1
                );
                assert_eq!(out, BufferSlot::new(instance));
            }
        })
        .count_total,
        0
    );
    assert!(expected[0].1.len() > MAX_INPUTS * 2);
    // Per-node clear reuses capacities and starts the next span at zero.
    let capacity = additional.rows.capacity();
    additional.clear();
    bound.clear();
    outs.clear();
    assert_eq!(additional.mark(), PreparationEntries::new(0));
    assert_eq!(additional.rows.capacity(), capacity);
}
#[test]
fn full_flat_lowering_matches_frozen_parent_plans_faults_warnings_prepass_and_finite_audio() {
    let profile = post_lowering_tests::profile();
    for ir in [
        tables::graph(3, true, false, false),
        tables::graph(1, false, false, true),
        tables::graph(1, true, false, false),
        tables::graph(3, true, true, true),
        routing::rich(true, false),
        schedule::feedback(),
        modulation::graph(3, true, false, true),
        modulation::graph(1, false, false, false),
        post_lowering_tests::fixture(2, false, false, true),
        tables::global_monitor(),
        GraphIr::empty(),
    ] {
        let (validated, paths) = tables::analyzed(&ir);
        let (mut warnings, mut old_warnings) = (vec![], vec![]);
        let mut lower = |old: bool| {
            let f = if old {
                lookup_original::lower_original
            } else {
                compile::lower
            };
            f(
                &ir,
                &profile,
                &validated,
                if old {
                    &mut old_warnings
                } else {
                    &mut warnings
                },
                ArenaPolicy::Reuse,
                &paths,
                PlanPreparation {
                    id: PlanId::FILL,
                    sampler_maps: vec![],
                    sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
                },
            )
            .unwrap()
        };
        let new = lower(false);
        let old = lower(true);
        assert_eq!(new.fault, old.fault);
        assert_eq!(warnings, old_warnings);
        assert_eq!(new.prepass, old.prepass);
        assert_eq!(new.inserted, old.inserted);
        if ir
            .nodes()
            .iter()
            .any(|n| matches!(n.kind(), IrNodeKind::Compressor { .. }))
        {
            assert!(
                paths
                    .edges()
                    .iter()
                    .any(|edge| edge.compensation() != FrameCount::ZERO)
            );
            assert!(!new.instance_groups.is_empty());
            assert!(!new.note_targets.is_empty());
            assert!(!new.taps.is_empty());
        }
        let render = new.fault.is_none();
        let new = new
            .into_plan(&profile, ir.declarations(), paths.clone())
            .unwrap();
        let old = old.into_plan(&profile, ir.declarations(), paths).unwrap();
        assert_eq!(new, old);
        if render {
            let a =
                crate::offline::render_offline(new, FrameCount::new(256), PlanPosition::ZERO, &[])
                    .unwrap();
            let b =
                crate::offline::render_offline(old, FrameCount::new(256), PlanPosition::ZERO, &[])
                    .unwrap();
            assert!(a.iter().all(|s| s.is_finite()));
            assert!(b.iter().all(|s| s.is_finite()));
            assert_eq!(
                a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
            );
            if ir.nodes().iter().any(|n| n.id() == NodeId::new(90)) {
                assert!(a.iter().any(|s| *s != 0.0));
            }
        }
    }
}
#[test]
fn all_eight_prefix_fault_ranks_refuse_without_retained_owners_through_real_compiler() {
    let roles = [
        "voice output index",
        "voice output buffers",
        "aligned edge index",
        "aligned buffers",
        "compensation sources",
        "bound input rows",
        "additional input buffers",
        "authored output buffers",
    ];
    for bad in [false, true] {
        let ir = tables::graph(3, true, bad, false);
        let (_, paths) = tables::analyzed(&ir);
        let config = RenderConfig::new(post_lowering_tests::profile());
        let baseline =
            compile::compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || Some(PlanId::FILL));
        if bad {
            assert!(matches!(
                baseline.plan(),
                Err(CompileError::NodeNotPreparable { .. })
            ));
        } else {
            assert!(baseline.plan().is_ok());
        }
        for once in [false, true] {
            for rank in 0..=roles.len() {
                let allocation = measure_allocations(|| {
                    let body = || Work::new(&ir, &paths);
                    let result = if once {
                        faults::once_after(PreparationStage::LoweringInputs, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringInputs, rank, body)
                    };
                    if rank == roles.len() {
                        assert!(result.is_ok());
                    } else {
                        assert!(
                            matches!(result, Err(PreparationStorageError::Allocation { stage: PreparationStage::LoweringInputs, role }) if role == roles[rank])
                        );
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile::compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::LoweringInputs, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringInputs, rank, body)
                    };
                    if rank == roles.len() {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::LoweringInputs,
                                    ..
                                }
                            ))
                        ));
                        assert!(
                            !outcome
                                .warnings()
                                .iter()
                                .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
                        );
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
            }
        }
    }
}
fn shape(values: [PreparationEntries; 7]) -> InputWorkShape {
    InputWorkShape::new(
        values[0], values[1], values[2], values[3], values[4], values[5], values[6],
    )
}
#[test]
fn zero_layout_range_capacity_and_metadata_failures_are_checked() {
    let zero = PreparationEntries::new(0);
    let empty = GraphIr::empty();
    let paths = PathLatencies::default();
    assert_eq!(
        InputWorkStorageQuote::for_shape(shape([zero; 7]))
            .unwrap()
            .construction_backing_bound(),
        PreparedBytes::NONE
    );
    assert_eq!(
        measure_allocations(
            || drop(faults::after(PreparationStage::LoweringInputs, 0, || {
                Work::new(&empty, &paths).unwrap()
            }))
        )
        .count_total,
        0
    );
    for field in 0..7 {
        let mut values = [zero; 7];
        values[field] = PreparationEntries::new(usize::MAX);
        assert!(matches!(
            InputWorkStorageQuote::for_shape(shape(values)),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::LoweringInputs
            })
        ));
    }
    assert!(add(usize::MAX, 1).is_err());
    assert!(mul(usize::MAX, 2).is_err());
    assert!(Span::from_len(usize::MAX, 1).is_err());
    assert!(
        Span {
            start: PreparationEntries::new(1),
            end: zero
        }
        .slice::<BufferSlot>(&[])
        .is_err()
    );
    assert!(
        Span::from_len(0, 1)
            .unwrap()
            .prefix(PreparationEntries::new(2))
            .is_err()
    );
    assert!(check_latency_order([EdgeId::new(2), EdgeId::new(1)].into_iter()).is_err());
    assert!(check_latency_order([EdgeId::new(1), EdgeId::new(1)].into_iter()).is_err());
    let ir = tables::graph(3, true, false, false);
    let (_, paths) = tables::analyzed(&ir);
    assert!(
        paths
            .edges()
            .iter()
            .any(|edge| edge.compensation() != FrameCount::ZERO)
    );
    assert!(matches!(
        InputWorkShape::for_graph(&empty, &paths),
        Err(PreparationStorageError::Capacity {
            role: "unknown compensated input edge",
            ..
        })
    ));
    let valid = InputWorkShape::for_graph(&ir, &paths).unwrap();
    for field in 0..4 {
        let mut values = [
            valid.voice_nodes,
            valid.voice_buffers,
            valid.aligned_edges,
            valid.aligned_buffers,
            valid.sources,
            valid.instances,
            valid.additional,
        ];
        values[field] = zero;
        assert!(matches!(
            Work::for_shape(&ir, &paths, shape(values)),
            Err(PreparationStorageError::Capacity { .. })
        ));
    }
    let mut extra = Scratch::new(zero, "test extra").unwrap();
    let mut first = None;
    resolve(&mut first, &mut extra, BufferSlot::new(7)).unwrap();
    assert_eq!(first, Some(BufferSlot::new(7)));
    assert!(resolve(&mut first, &mut extra, BufferSlot::new(8)).is_err());
    assert!(extra.span_from(PreparationEntries::new(1)).is_err());
    assert!(extra.slice(Span::from_len(0, 1).unwrap()).is_err());
    let mut bound = Scratch::new(PreparationEntries::new(1), "test bound").unwrap();
    let mut outs = Scratch::new(PreparationEntries::new(1), "test outs").unwrap();
    bound
        .push(BoundInput {
            inputs: [None; MAX_INPUTS],
            additional: Span::from_len(0, 0).unwrap(),
        })
        .unwrap();
    assert!(paired(&bound, &outs).is_err());
    outs.push(BufferSlot::new(0)).unwrap();
    assert_eq!(paired(&bound, &outs).unwrap().count(), 1);
    assert!(outs.push(BufferSlot::new(1)).is_err());
}

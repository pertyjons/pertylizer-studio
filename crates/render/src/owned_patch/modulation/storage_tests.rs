use super::*;
use crate::tests::owned_patch_cases::{
    capture, limits, modulation_storage_fixture, profile, requests,
};
use perty_project::{
    mod_matrix::{ModMatrixDefinition, ModMatrixSlot, ModulationParameterLayer},
    parameter_reference::ParameterSelector,
    values::{ParameterKey, PortKey},
};
fn fixture() -> (ProjectSnapshot, GraphDefinition) {
    let snapshot = modulation_storage_fixture();
    let graph = snapshot.document().data().instruments[0]
        .patch
        .graph
        .clone();
    (snapshot, graph)
}
fn change(graph: &mut GraphDefinition, modify: impl FnOnce(&mut ModMatrixSlot)) {
    let node = graph
        .nodes
        .iter_mut()
        .find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .unwrap();
    let NodeDefinition::ModMatrix(matrix) = &node.definition else {
        unreachable!()
    };
    let mut slots = matrix.slots().to_vec();
    modify(&mut slots[0]);
    node.definition = NodeDefinition::ModMatrix(Box::new(
        ModMatrixDefinition::new(matrix.grid_size(), slots).unwrap(),
    ));
}
fn make_active(graph: &GraphDefinition, extra: usize) -> NativeSet<NodeId> {
    let canonical = active_nodes(graph, &limits()).unwrap();
    let mut active = NativeSet::prepare(
        BindingEntries::new(graph.nodes.len() + extra),
        "route test active",
    )
    .unwrap();
    for id in canonical.iter() {
        active.insert(*id).unwrap();
    }
    active
}
fn compare(graph: &GraphDefinition, ns: CoreNamespace, cap: NativeLimits) {
    let mut a = make_active(graph, 0);
    let mut b = make_active(graph, 0);
    let new = routes(graph, &mut a, ns, &cap, EdgeCount::NONE);
    let old = original::routes_original(graph, &mut b, ns, &cap, EdgeCount::NONE);
    assert_eq!(
        a.iter().copied().collect::<Vec<_>>(),
        b.iter().copied().collect::<Vec<_>>()
    );
    match (new, old) {
        (Ok(a), Ok(b)) => assert_eq!(a, b),
        (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
        _ => panic!("route preparation changed acceptance"),
    }
}
#[test]
fn route_and_audible_copy_actual_backing_fits_capacity_quote_and_each_fault_cleans_up() {
    let (snapshot, graph) = fixture();
    let ns = namespace(&snapshot);
    for extra in [0, 5, 100] {
        let mut active = make_active(&graph, extra);
        let mut quote = None;
        let info = allocation_counter::measure(|| {
            quote = Some(RouteStorageQuote::for_graph(&graph, active.storage_entries()).unwrap())
        });
        assert_eq!(info.count_total, 0);
        let quote = quote.unwrap();
        assert_eq!(quote.entries.get(), 16);
        assert!(active.storage_entries().get() > active.len());
        let mut output = None;
        let info = allocation_counter::measure(|| {
            output = Some(routes(&graph, &mut active, ns, &limits(), EdgeCount::NONE).unwrap())
        });
        let output = output.unwrap();
        assert_eq!(info.bytes_max, quote.construction.as_u64());
        assert_eq!(
            u64::try_from(info.bytes_current).unwrap(),
            quote.prepared.as_u64()
        );
        assert_eq!(output.len(), 1);
        assert_eq!(output.capacity(), 16);
        compare(&graph, ns, limits());
    }
    for after in 0..2 {
        let mut active = make_active(&graph, 0);
        let before: Vec<_> = active.iter().copied().collect();
        let info = allocation_counter::measure(|| {
            assert!(matches!(
                source_storage::faults::after(after, || routes(
                    &graph,
                    &mut active,
                    ns,
                    &limits(),
                    EdgeCount::NONE
                )),
                Err(Fault::SourceStorage(
                    source_storage::SourceStorageError::Allocation { .. }
                ))
            ))
        });
        assert_eq!(info.bytes_current, 0);
        assert_eq!(active.iter().copied().collect::<Vec<_>>(), before);
    }
    let mut active = make_active(&graph, 0);
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            bindings::faults::after(0, || routes(
                &graph,
                &mut active,
                ns,
                &limits(),
                EdgeCount::NONE
            )),
            Err(Fault::BindingAllocation { .. })
        ))
    });
    assert_eq!(info.bytes_current, 0);
    let info = allocation_counter::measure(|| {
        assert!(
            RouteStorageQuote::for_entries(
                SourceStorageEntries::new(usize::MAX),
                BindingEntries::new(0)
            )
            .is_err()
        )
    });
    assert_eq!(info.count_total, 0);
    let quote =
        NativeProgram::graph_auxiliary_storage_quote(&snapshot, &requests(&snapshot), limits())
            .unwrap();
    let wrong = make_active(&graph, 1);
    assert!(matches!(
        quote.validate_active(&wrong),
        Err(Fault::BindingGranted { .. })
    ));
}
#[test]
fn typed_selector_borrowing_and_first_route_refusals_match_frozen_parent() {
    let (snapshot, base) = fixture();
    let ns = namespace(&snapshot);
    for case in 0..11 {
        let mut graph = base.clone();
        let lfo = graph
            .nodes
            .iter()
            .find(|n| matches!(n.definition, NodeDefinition::Lfo(_)))
            .unwrap()
            .id;
        change(&mut graph, |slot| match case {
            0 => slot.enabled = false,
            1 => slot.destination = None,
            2 => slot.source = None,
            3 => {
                let ModulationSource::Signal { port, .. } = slot.source.as_mut().unwrap() else {
                    unreachable!()
                };
                *port = PortKey::try_from("wrong".to_owned()).unwrap();
            }
            4 => {
                let ModulationSource::Signal { node, .. } = slot.source.as_mut().unwrap() else {
                    unreachable!()
                };
                *node = NodeId::try_from(999u64).unwrap();
            }
            5 => {
                slot.source = Some(ModulationSource::Parameter {
                    address: slot.destination.clone().unwrap(),
                    layer: ModulationParameterLayer::Base,
                })
            }
            6 => slot.destination.as_mut().unwrap().node = lfo,
            7 => {
                slot.destination.as_mut().unwrap().parameter =
                    ParameterSelector::Script(perty_project::scripts::ScriptParameterId::new(7))
            }
            8 => {
                slot.destination.as_mut().unwrap().parameter = ParameterSelector::Native(
                    ParameterKey::try_from("unsupported".to_owned()).unwrap(),
                )
            }
            9 => {
                let target = slot.destination.as_ref().unwrap().node;
                let ModulationSource::Signal { node, .. } = slot.source.as_mut().unwrap() else {
                    unreachable!()
                };
                *node = target;
            }
            10 => {}
            _ => unreachable!(),
        });
        if case == 5 {
            // Stage 8 supports `ModulationSource::Parameter` (frozen parent refused it).
            let mut active = make_active(&graph, 0);
            let out = routes(&graph, &mut active, ns, &limits(), EdgeCount::NONE).unwrap();
            assert_eq!(out.len(), 1);
            assert!(matches!(out[0].source, RouteSource::Parameter { .. }));
            continue;
        }
        compare(&graph, ns, limits());
        let mut cap = limits();
        cap.graph_edges = EdgeCount::NONE;
        compare(&graph, ns, cap);
    }
    let key = ParameterSelector::Native(ParameterKey::try_from("cutoff".to_owned()).unwrap());
    let owner = base.nodes[0].id;
    let info =
        allocation_counter::measure(|| assert_eq!(native_key(owner, &key).unwrap(), "cutoff"));
    assert_eq!(info.count_total, 0);
    let mut active = make_active(&base, 0);
    let output = routes(&base, &mut active, ns, &limits(), EdgeCount::NONE).unwrap();
    let required = base.edges.len() + output.len();
    for count in [required - 1, required, required + 1] {
        let mut cap = limits();
        cap.graph_edges = EdgeCount::measured(u32::try_from(count).unwrap());
        compare(&base, ns, cap);
    }
}
#[test]
fn stable_route_merge_preserves_equal_keys_without_allocating_and_rejects_short_scratch() {
    let (snapshot, graph) = fixture();
    let mut active = make_active(&graph, 0);
    let base = routes(
        &graph,
        &mut active,
        namespace(&snapshot),
        &limits(),
        EdgeCount::NONE,
    )
    .unwrap()[0];
    for count in [0, 1, 2, 3, 7, 16, 31, 64, 127] {
        let mut values: Vec<_> = (0..count)
            .map(|i| {
                let mut route = base;
                route.identity = NativeModulationIdentity::new(
                    base.identity.matrix_owner().unwrap(),
                    u8::try_from((count - i) % 4).unwrap().try_into().unwrap(),
                );
                route.source = RouteSource::Signal {
                    node: NodeId::try_from(u64::try_from(i + 1).unwrap()).unwrap(),
                    port: PortId::FIRST,
                };
                route
            })
            .collect();
        let mut expected = values.clone();
        expected.sort_by_key(|r| r.identity);
        let mut scratch = values.clone();
        let info =
            allocation_counter::measure(|| stable_sort_routes(&mut values, &mut scratch).unwrap());
        assert_eq!(info.count_total, 0);
        assert_eq!(values, expected);
        if count > 0 {
            let before = values.clone();
            assert!(stable_sort_routes(&mut values, &mut scratch[..count - 1]).is_err());
            assert_eq!(values, before);
        }
    }
}
#[test]
fn full_modulation_graphs_quote_auxiliary_construction_and_match_frozen_audio() {
    let snapshot = modulation_storage_fixture();
    let mut data = snapshot.document().candidate();
    // Multiple matrices and reversed source order exercise stable owner/position ordering.
    let authority = perty_project::authoring::AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    for master in [false, true] {
        let id = batch.allocate().unwrap();
        let node = perty_project::graph::GraphNode {
            id, description: "Combined auxiliary-owner witness".into(),
            definition: serde_json::from_str(r#"{"distortion":{"mode":"SoftClip","drive":0.9,"tone":0.6,"mix":1.0,"bit_depth":16.0}}"#).unwrap(),
        };
        let (graph, order) = if master {
            (&mut data.master.effects, &mut data.master.effect_order)
        } else {
            let channel = &mut data.instruments[0].channel;
            (&mut channel.inserts, &mut channel.insert_order)
        };
        graph.nodes.push(node);
        order.push(id);
    }
    let matrix = data.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::ModMatrix(_)))
        .unwrap()
        .clone();
    for _ in 0..3 {
        let mut copy = matrix.clone();
        copy.id = batch.allocate().unwrap();
        data.instruments[0].patch.graph.nodes.push(copy);
    }
    data.instruments[0].patch.graph.nodes.reverse();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, snapshot.assets().clone());
    let selected = requests(&snapshot);
    let mut quote = None;
    let readonly = allocation_counter::measure(|| {
        quote = Some(
            NativeProgram::graph_auxiliary_storage_quote(&snapshot, &selected, limits()).unwrap(),
        );
    });
    assert_eq!(readonly.count_total, 0);
    let quote = quote.unwrap();
    assert_eq!(quote.route_entries().get(), 64);
    assert_eq!(quote.channel_entries().get(), 1);
    assert_eq!(quote.master_entries().get(), 1);
    let instance = &snapshot.document().data().instruments[0];
    let mut active = make_active(&instance.patch.graph, 0);
    let mut owners = None;
    let info = allocation_counter::measure(|| {
        let channel = effects::PreparedChain::prepare(
            &instance.channel.inserts,
            &instance.channel.insert_order,
            ExecutionScope::Channel(ChannelTag::new(0)),
            namespace(&snapshot),
        )
        .unwrap();
        let master = &snapshot.document().data().master;
        let master = effects::PreparedChain::prepare(
            &master.effects,
            &master.effect_order,
            ExecutionScope::Global,
            namespace(&snapshot),
        )
        .unwrap();
        let routes = routes(
            &instance.patch.graph,
            &mut active,
            namespace(&snapshot),
            &limits(),
            EdgeCount::NONE,
        )
        .unwrap();
        owners = Some((channel, master, routes));
    });
    let owners = owners.unwrap();
    assert!(info.bytes_max <= quote.construction_backing_bound().as_u64());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        quote.prepared_backing_bound().as_u64()
    );
    assert_eq!(
        source_storage::add(
            source_storage::add(
                owners.0.storage_backing_bytes().unwrap(),
                owners.1.storage_backing_bytes().unwrap()
            )
            .unwrap(),
            source_storage::bytes::<Route>(
                SourceStorageEntries::new(owners.2.capacity()),
                "route output"
            )
            .unwrap()
        )
        .unwrap(),
        quote.prepared_backing_bound()
    );
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let new = sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        let old = sources::aux_original::compile_original_aux(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Exclusive,
        )
        .unwrap();
        source_storage::tests::compare(&new, &old);
        assert_eq!(new.modulations().len(), 4);
    }
    // Both nonempty chains and route/sort arrays are the first six fixed source reservations.
    for after in 0..6 {
        let info = allocation_counter::measure(|| {
            assert!(matches!(
                source_storage::faults::after(after, || sources::compile(
                    &snapshot,
                    &selected,
                    profile(),
                    limits(),
                    MixPolicy::FloatHeadroom,
                    VoiceOwnership::Exclusive,
                )),
                Err(Fault::SourceStorage(
                    source_storage::SourceStorageError::Allocation { .. }
                ))
            ));
        });
        assert_eq!(info.bytes_current, 0);
    }
}

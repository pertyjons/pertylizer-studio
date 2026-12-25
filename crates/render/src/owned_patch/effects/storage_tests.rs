use super::*;
use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, requests};
use perty_project::graph::GraphNode;
use serde_json::json;
fn node(id: u64, kind: serde_json::Value) -> GraphNode {
    GraphNode {
        id: NodeId::try_from(id).unwrap(),
        description: "Effect storage witness".into(),
        definition: serde_json::from_value(kind).unwrap(),
    }
}
fn nodes() -> Vec<GraphNode> {
    let mut nodes: Vec<_> = [
        "SoftClip",
        "HardClip",
        "Tube",
        "Foldback",
        "VariableClip",
        "Bitcrush",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, mode)| {
        node(
            u64::try_from(i + 1).unwrap(),
            json!({"distortion":{"mode":mode,"drive":0.5,"tone":0.6,"mix":0.7,"bit_depth":5.5}}),
        )
    })
    .collect();
    nodes.push(node(7,json!({"delay":{"mode":perty_project::choices::DelayMode::Mono,"time_left":0.01,"time_right":0.02,"feedback":0.4,"mix":0.5,"high_cut_position":0.6,"tempo_sync":false,"sync_division":2.0}})));
    for enabled in [false, true] {
        nodes.push(node(u64::try_from(nodes.len()+1).unwrap(),json!({"compressor":{"threshold":-18.0,"ratio":4.0,"attack":0.5,"release":70.0,"makeup":2.0,"mix":0.7,"sidechain_enabled":enabled,"sidechain_filter":180.0}})));
    }
    nodes
}
fn graph(nodes: Vec<GraphNode>) -> GraphDefinition {
    GraphDefinition {
        id: GraphId::try_from(100u64).unwrap(),
        nodes,
        edges: vec![],
        output: None,
    }
}
fn records(chain: &PreparedChain) -> Vec<(NodeId, LogicalNodeIdentity, IrNodeKind)> {
    chain
        .effects
        .iter()
        .map(|e| (e.source, e.identity, e.kind))
        .collect()
}
fn compare(graph: &GraphDefinition, order: &[NodeId], scope: ExecutionScope) {
    let ns = CoreNamespace::from_bytes([19; 16]);
    let new = PreparedChain::prepare(graph, order, scope, ns);
    let old = PreparedChain::prepare_original(graph, order, scope, ns);
    match (new, old) {
        (Ok(new), Ok(old)) => {
            assert_eq!(records(&new), records(&old));
            assert_eq!(new.scope, old.scope);
            assert_eq!(new.dispositions(), old.dispositions());
        }
        (Err(new), Err(old)) => assert_eq!(new.to_string(), old.to_string()),
        _ => panic!("effect preparation changed acceptance"),
    }
}
#[test]
fn effect_layouts_actual_peaks_fields_and_each_reservation_failure_are_bounded() {
    let graph = graph(nodes());
    let order: Vec<_> = graph.nodes.iter().rev().map(|n| n.id).collect();
    let entries = SourceStorageEntries::new(order.len());
    let mut quote = None;
    let readonly = allocation_counter::measure(|| {
        quote = Some(EffectStorageQuote::for_entries(entries).unwrap())
    });
    assert_eq!(readonly.count_total, 0);
    let quote = quote.unwrap();
    for scope in [
        ExecutionScope::Global,
        ExecutionScope::Channel(ChannelTag::new(0)),
    ] {
        let mut chain = None;
        let info = allocation_counter::measure(|| {
            chain = Some(
                PreparedChain::prepare(&graph, &order, scope, CoreNamespace::from_bytes([19; 16]))
                    .unwrap(),
            )
        });
        let chain = chain.unwrap();
        assert_eq!(info.bytes_max, quote.backing.as_u64());
        assert_eq!(
            u64::try_from(info.bytes_current).unwrap(),
            quote.backing.as_u64()
        );
        assert_eq!(chain.storage_backing_bytes().unwrap(), quote.backing);
        assert_eq!(chain.effects.capacity(), order.len());
        assert_eq!(chain.dormant.capacity(), order.len());
        assert_eq!(chain.dormant.len(), 7);
        compare(&graph, &order, scope);
        for n in &graph.nodes {
            let info = allocation_counter::measure(|| {
                let _kind = kind(n).unwrap();
            });
            assert_eq!(info.count_total, 0);
        }
        for after in 0..2 {
            let info = allocation_counter::measure(|| {
                assert!(matches!(
                    source_storage::faults::after(after, || PreparedChain::prepare(
                        &graph,
                        &order,
                        scope,
                        CoreNamespace::from_bytes([19; 16])
                    )),
                    Err(Fault::SourceStorage(
                        source_storage::SourceStorageError::Allocation { .. }
                    ))
                ))
            });
            assert_eq!(info.bytes_current, 0);
        }
    }
    let info = allocation_counter::measure(|| {
        assert!(EffectStorageQuote::for_entries(SourceStorageEntries::new(usize::MAX)).is_err())
    });
    assert_eq!(info.count_total, 0);
}
#[test]
fn borrowed_effect_order_and_last_replacement_match_parent_on_malformed_and_reordered_inputs() {
    let nodes = nodes();
    for size in 0..=nodes.len() {
        let graph = graph(nodes[..size].to_vec());
        let mut order: Vec<_> = graph.nodes.iter().map(|n| n.id).collect();
        compare(&graph, &order, ExecutionScope::Global);
        order.reverse();
        compare(&graph, &order, ExecutionScope::Global);
        if let Some(id) = order.first().copied() {
            order.push(id);
            compare(&graph, &order, ExecutionScope::Global);
            order.pop();
            order.pop();
            compare(&graph, &order, ExecutionScope::Global);
        }
        order.push(NodeId::try_from(999u64).unwrap());
        compare(&graph, &order, ExecutionScope::Global);
    }
    let mut duplicate = graph(vec![nodes[0].clone(), nodes[1].clone()]);
    duplicate.nodes[1].id = duplicate.nodes[0].id;
    let order = [duplicate.nodes[0].id];
    compare(&duplicate, &order, ExecutionScope::Global);
    let result = PreparedChain::prepare(
        &duplicate,
        &order,
        ExecutionScope::Global,
        CoreNamespace::from_bytes([19; 16]),
    )
    .unwrap();
    assert_eq!(result.effects[0].kind, kind(&duplicate.nodes[1]).unwrap().0);
    let mut wrong = graph(vec![nodes[0].clone()]);
    wrong.output = Some(perty_project::graph::GraphEndpoint {
        node: wrong.nodes[0].id,
        port: perty_project::values::PortKey::try_from("out".to_owned()).unwrap(),
    });
    compare(&wrong, &[], ExecutionScope::Global);
    let mut unsupported = graph(vec![nodes[6].clone()]);
    if let NodeDefinition::Delay(fx) = &mut unsupported.nodes[0].definition {
        fx.time_left = serde_json::from_value(json!(3.0)).unwrap();
    }
    compare(
        &unsupported,
        &[unsupported.nodes[0].id],
        ExecutionScope::Global,
    );
    compare(&unsupported, &[], ExecutionScope::Global);
}
#[test]
fn actual_channel_master_effect_graphs_match_frozen_auxiliary_compiler_audio() {
    use perty_project::authoring::AllocationAuthority;
    let (mut data, assets) = fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut expected = 0;
    for master in [false, true] {
        let (graph, order) = if master {
            (&mut data.master.effects, &mut data.master.effect_order)
        } else {
            let c = &mut data.instruments[0].channel;
            (&mut c.inserts, &mut c.insert_order)
        };
        // All six distortion laws plus mono delay and the internal compressor.
        for mut n in nodes().into_iter().take(8) {
            n.id = batch.allocate().unwrap();
            order.push(n.id);
            graph.nodes.push(n);
            expected += 1;
        }
    }
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let mut quote = None;
    let readonly = allocation_counter::measure(|| {
        quote = Some(
            NativeProgram::graph_auxiliary_storage_quote(&snapshot, &selected, limits()).unwrap(),
        )
    });
    assert_eq!(readonly.count_total, 0);
    let quote = quote.unwrap();
    assert_eq!(
        quote.channel_entries().get() + quote.master_entries().get(),
        expected
    );
    assert_eq!(quote.route_entries().get(), 0);
    assert_eq!(
        quote.audible_entries().get(),
        snapshot.document().data().instruments[0]
            .patch
            .graph
            .nodes
            .len()
    );
    assert!(quote.construction_backing_bound().as_u64() >= quote.prepared_backing_bound().as_u64());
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
        assert_eq!(
            new.dispositions()
                .iter()
                .filter(|d| matches!(d, Disposition::DormantEffectField { .. }))
                .count(),
            14
        );
    }
}

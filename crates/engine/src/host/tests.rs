use super::*;

#[test]
fn callbacks_neither_allocate_nor_reclaim_even_during_fault_and_retirement() {
    use crate::ir::{ExecutionScope, IrNodeKind, NodeId, PortId, SignalDomain};
    use crate::quantities::{Amplitude, ChannelLayout, SampleRate};
    use crate::render::AudioBlockMut;
    use crate::time::FrameCount;

    let endpoint = EndpointId::new("test-output".to_owned()).unwrap();
    let format = OutputFormat {
        rate: SampleRate::new(48_000.0).unwrap(),
        layout: ChannelLayout::Mono,
    };
    let request = OutputRequest::new(EndpointSelection::Exact(endpoint.clone()), format);
    let backend = SimulatedBackend {
        endpoints: vec![SimulatedEndpoint {
            id: endpoint,
            display_name: "Output".to_owned(),
            format,
            callback_bound: CallbackBound::Guaranteed(FrameCount::new(64)),
            open_succeeds: true,
        }],
        default_output: None,
    };
    let graph = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(0.25).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let mut host = SimulatedHost::new();
    let old = host.begin(request.clone()).unwrap();
    host.prepare(old, &backend, &graph).unwrap();
    host.activate(old).unwrap();
    host.start(old).unwrap();
    let mut samples = [1.0; 64];
    let mut oversized = [1.0; 65];
    let events = crate::tests::render_allocation::count_allocs(|| {
        host.callback(
            old,
            AudioBlockMut::new(&mut samples, 64, format.layout).unwrap(),
        )
        .unwrap();
        assert!(
            host.callback(
                old,
                AudioBlockMut::new(&mut oversized, 65, format.layout).unwrap()
            )
            .is_err()
        );
        host.callback(
            old,
            AudioBlockMut::new(&mut samples, 64, format.layout).unwrap(),
        )
        .unwrap();
    });
    assert_eq!(events, 0);
    assert!(host.active.as_ref().unwrap().prepared.is_some());
    // Retirement is stalled. Repeated user requests replace only the candidate;
    // they cannot reclaim the old callback state or activate alongside it.
    for _ in 0..8 {
        let candidate = host.begin(request.clone()).unwrap();
        host.prepare(candidate, &backend, &graph).unwrap();
        let events = crate::tests::render_allocation::count_allocs(|| {
            host.callback(
                candidate,
                AudioBlockMut::new(&mut samples, 64, format.layout).unwrap(),
            )
            .unwrap();
        });
        assert_eq!(events, 0);
        assert!(matches!(
            host.activate(candidate),
            Err(HostError::AwaitingQuiescence)
        ));
        assert!(host.active.as_ref().unwrap().prepared.is_some());
        assert!(matches!(
            host.begin(request.clone()),
            Err(HostError::AwaitingQuiescence)
        ));
        host.shutdown(candidate).unwrap();
        host.acknowledge_quiescence(candidate).unwrap();
    }
    host.acknowledge_quiescence(old).unwrap();
    assert!(host.active.as_ref().unwrap().prepared.is_none());
    assert!(host.last_valid.is_some());
    let new = host.begin(request).unwrap();
    host.prepare(new, &backend, &graph).unwrap();
    host.activate(new).unwrap();
    let events = crate::tests::render_allocation::count_allocs(|| {
        assert_eq!(
            host.callback(
                old,
                AudioBlockMut::new(&mut samples, 64, format.layout).unwrap()
            ),
            Err(CallbackError::StaleGeneration)
        );
        host.callback(
            new,
            AudioBlockMut::new(&mut samples, 64, format.layout).unwrap(),
        )
        .unwrap();
    });
    assert_eq!(events, 0);
}

#[test]
fn generation_exhaustion_never_wraps_or_reuses() {
    let counter = AtomicU64::new(u64::MAX - 1);
    assert_eq!(issue_generation(&counter).unwrap().as_u64(), u64::MAX);
    assert!(matches!(
        issue_generation(&counter),
        Err(HostError::GenerationExhausted)
    ));
    assert!(matches!(
        issue_generation(&counter),
        Err(HostError::GenerationExhausted)
    ));
}

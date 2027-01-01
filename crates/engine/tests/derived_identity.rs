//! Full owner/role inputs remain independent of compact execution addresses.
mod common;
use perty_engine::{
    ir::{ExecutionScope, GraphIr, IrError, IrNodeKind, NodeId, PortId, SignalDomain},
    logical::*,
    offline::render_offline,
    quantities::{Amplitude, ChannelLayout},
    time::{FrameCount, PlanPosition},
};
fn ns() -> ProjectNamespace {
    ProjectNamespace::from_bytes([17; 16])
}
fn output(namespace: ProjectNamespace, ordinal: u64) -> DerivedNodeIdentity {
    DerivedNodeIdentity::new(DerivedNodeRole::GraphOutput {
        owner: LogicalGraphIdentity::new(namespace, ordinal).unwrap(),
    })
    .unwrap()
}
#[test]
fn all_owner_types_reject_zero_and_keep_the_entire_positive_ordinal_and_namespace() {
    macro_rules! check {
        ($ty:ty, $kind:ident) => {
            assert_eq!(
                <$ty>::new(ns(), 0).unwrap_err(),
                LogicalOwnerIdentityError {
                    kind: LogicalOwnerKind::$kind
                }
            );
            let value = <$ty>::new(ns(), u64::MAX).unwrap();
            assert_eq!(value.ordinal(), u64::MAX);
            assert_eq!(value.namespace(), ns());
        };
    }
    check!(LogicalGraphIdentity, Graph);
    check!(LogicalPatchIdentity, Patch);
    check!(LogicalInstrumentIdentity, Instrument);
    check!(LogicalTrackIdentity, Track);
    check!(LogicalChannelIdentity, Channel);
    check!(LogicalBusIdentity, Bus);
    let base = output(ProjectNamespace::from_bytes([0; 16]), 1);
    for bit in 0..128 {
        let mut bytes = [0; 16];
        bytes[bit / 8] = 1 << (bit % 8);
        assert_ne!(base, output(ProjectNamespace::from_bytes(bytes), 1));
    }
    for bit in 1..64 {
        assert_ne!(
            base,
            output(ProjectNamespace::from_bytes([0; 16]), 1 | (1 << bit))
        );
    }
}
#[test]
fn roles_owner_kinds_and_send_targets_are_distinct_and_cross_namespace_sends_refuse() {
    let graph = LogicalGraphIdentity::new(ns(), 1).unwrap();
    let patch = LogicalPatchIdentity::new(ns(), 2).unwrap();
    let instrument = LogicalInstrumentIdentity::new(ns(), 3).unwrap();
    let track = LogicalTrackIdentity::new(ns(), 4).unwrap();
    let channel = LogicalChannelIdentity::new(ns(), 5).unwrap();
    let bus = LogicalBusIdentity::new(ns(), 6).unwrap();
    let target = LogicalBusIdentity::new(ns(), 7).unwrap();
    let master = LogicalBusIdentity::new(ns(), 8).unwrap();
    let node = LogicalNodeIdentity::new(ns(), 9).unwrap();
    let roles = [
        DerivedNodeRole::GraphOutput { owner: graph },
        DerivedNodeRole::PatchOutputTrim { owner: patch },
        DerivedNodeRole::InstanceTrim { owner: instrument },
        DerivedNodeRole::InstrumentVelocity { owner: instrument },
        DerivedNodeRole::InstrumentVoiceSum { owner: instrument },
        DerivedNodeRole::TrackPerformanceMix { owner: track },
        DerivedNodeRole::TrackSendTrim { owner: track },
        DerivedNodeRole::TrackSend {
            owner: track,
            target,
        },
        DerivedNodeRole::ChannelMix { owner: channel },
        DerivedNodeRole::ChannelLimiter { owner: channel },
        DerivedNodeRole::ReturnInputSum { owner: bus },
        DerivedNodeRole::ReturnMix { owner: bus },
        DerivedNodeRole::ReturnLimiter { owner: bus },
        DerivedNodeRole::ReturnSend { owner: bus, target },
        DerivedNodeRole::MasterInputSum { owner: master },
        DerivedNodeRole::MasterFader { owner: master },
        DerivedNodeRole::MasterLimiter { owner: master },
        DerivedNodeRole::MasterMonitor { owner: master },
        DerivedNodeRole::ModGridSignal {
            owner: node,
            output: PortId::FIRST,
            track: None,
        },
        DerivedNodeRole::ModGridSignal {
            owner: node,
            output: PortId::new(1),
            track: None,
        },
        DerivedNodeRole::ModGridSignal {
            owner: node,
            output: PortId::FIRST,
            track: Some(track),
        },
        DerivedNodeRole::ModGridModule {
            owner: node,
            track: None,
        },
        DerivedNodeRole::ModGridModule {
            owner: node,
            track: Some(track),
        },
        DerivedNodeRole::ModulationRow {
            owner: node,
            row: 0,
        },
        DerivedNodeRole::ModulationRow {
            owner: node,
            row: 1,
        },
    ];
    let identities: std::collections::BTreeSet<_> = roles
        .into_iter()
        .map(|role| {
            let identity = DerivedNodeIdentity::new(role).unwrap();
            assert_eq!(identity.role(), role);
            assert_eq!(identity.namespace(), ns());
            identity
        })
        .collect();
    assert_eq!(identities.len(), roles.len());
    let first = DerivedNodeIdentity::new(DerivedNodeRole::TrackSend {
        owner: track,
        target: bus,
    })
    .unwrap();
    let second = DerivedNodeIdentity::new(DerivedNodeRole::TrackSend {
        owner: track,
        target,
    })
    .unwrap();
    assert_ne!(first, second);
    let foreign =
        LogicalBusIdentity::new(ProjectNamespace::from_bytes([18; 16]), target.ordinal()).unwrap();
    for role in [
        DerivedNodeRole::TrackSend {
            owner: track,
            target: foreign,
        },
        DerivedNodeRole::ReturnSend {
            owner: bus,
            target: foreign,
        },
    ] {
        assert_eq!(
            DerivedNodeIdentity::new(role),
            Err(DerivedIdentityError::CrossNamespaceSend)
        );
    }
    let elsewhere = LogicalTrackIdentity::new(ProjectNamespace::from_bytes([18; 16]), 4).unwrap();
    assert_eq!(
        DerivedNodeIdentity::new(DerivedNodeRole::ModGridSignal {
            owner: node,
            output: PortId::FIRST,
            track: Some(elsewhere),
        }),
        Err(DerivedIdentityError::CrossNamespaceTrack)
    );
    assert_eq!(
        DerivedNodeIdentity::new(DerivedNodeRole::ModGridModule {
            owner: node,
            track: Some(elsewhere),
        }),
        Err(DerivedIdentityError::CrossNamespaceTrack)
    );
}
#[test]
fn derived_census_and_authored_mapping_refuse_aliases_before_admission() {
    let identity = output(ns(), 2);
    let a = NodeId::new(10);
    let b = NodeId::new(20);
    let builder = GraphIr::builder()
        .derived_node(a, identity, IrNodeKind::Output, ExecutionScope::Global)
        .derived_node(b, identity, IrNodeKind::Output, ExecutionScope::Global);
    assert_eq!(
        builder.build().unwrap_err(),
        IrError::DuplicateDerivedNode {
            first: a,
            second: b
        }
    );
    let graph = GraphIr::builder()
        .derived_node(a, identity, IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap();
    let logical = LogicalNodeIdentity::new(ns(), 1).unwrap();
    assert_eq!(
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical, a)]).unwrap_err(),
        LogicalNodeMapError::DerivedAsAuthored { logical, slot: a }
    );
    assert_eq!(graph.derived_node(identity).unwrap().id(), a);
    assert_eq!(graph.node(a).unwrap().logical_identity(), None);
    assert!(graph.derived_node(output(ns(), 3)).is_none());
    let builder = GraphIr::builder()
        .node(a, IrNodeKind::Output, ExecutionScope::Global)
        .derived_node(a, identity, IrNodeKind::Output, ExecutionScope::Global);
    assert_eq!(
        builder.build().unwrap_err(),
        IrError::DuplicateNode { id: a }
    );
}
#[test]
fn tagging_renderer_boundary_and_changing_compact_ids_preserves_admitted_audio() {
    let owner = output(ns(), u64::MAX);
    let mut reference = None;
    for [source, sink] in [[1, 2], [u32::MAX, 0]] {
        let source = NodeId::new(source);
        let sink = NodeId::new(sink);
        for derived in [false, true] {
            let mut builder = GraphIr::builder().logical_node(
                source,
                LogicalNodeIdentity::new(ns(), 1).unwrap(),
                IrNodeKind::Constant {
                    level: Amplitude::new(0.375).unwrap(),
                },
                ExecutionScope::Global,
            );
            builder = if derived {
                builder.derived_node(sink, owner, IrNodeKind::Output, ExecutionScope::Global)
            } else {
                builder.node(sink, IrNodeKind::Output, ExecutionScope::Global)
            };
            let ir = builder
                .connect(
                    (source, PortId::FIRST),
                    (sink, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .unwrap();
            assert_eq!(
                ir.derived_node(owner).map(|node| node.id()),
                derived.then_some(sink)
            );
            let plan = common::admit(&ir, common::profile(512, ChannelLayout::Mono));
            let audio =
                render_offline(plan, FrameCount::new(256), PlanPosition::ZERO, &[]).unwrap();
            assert!(
                audio
                    .iter()
                    .all(|value| value.to_bits() == 0.375_f32.to_bits())
            );
            if let Some(before) = &reference {
                assert_eq!(&audio, before);
            } else {
                reference = Some(audio);
            }
        }
    }
}

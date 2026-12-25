//! The real compiler must refuse map-bank reservation faults before publishing a plan.
use super::sampler_map_tests::{
    graph, graph_from, immutable, limited, profile, sample, sampler, zone,
};
use super::*;
use crate::{ir::ExecutionScope, sample::SampleMap};
use std::cell::Cell;

#[derive(Default)]
struct BankProbe {
    surplus: bool,
    calls: Vec<(usize, bool, usize)>,
}
impl SamplerBankReservation for BankProbe {
    fn reserve(
        &mut self,
        maps: &mut Vec<crate::sample::prepared::PreparedSamplerMap>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        assert!(maps.is_empty());
        let requested = if self.surplus { count + 1 } else { usize::MAX };
        let result = maps.try_reserve_exact(requested);
        self.calls.push((count, result.is_err(), maps.capacity()));
        result
    }
}

fn two_samplers() -> GraphIr {
    GraphIr::builder()
        .sample(sample())
        .sample_map(SampleMap::new(vec![zone()]))
        .node(
            NodeId::new(1),
            sampler(crate::sample::SampleMapRef::new(0)),
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            sampler(crate::sample::SampleMapRef::new(0)),
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
fn stereo() -> HostProfile {
    HostProfile::harness(
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}

#[test]
fn real_bank_failure_and_surplus_refuse_without_issuing_identity_and_allow_retry() {
    for (ir, host, count) in [
        (graph(SampleMap::new(vec![zone()])), profile(), 1),
        (two_samplers(), stereo(), 2),
    ] {
        let before = ir.clone();
        let normal = compile(&ir, &RenderConfig::new(host));
        assert!(normal.plan().is_ok());
        for surplus in [false, true] {
            let issued = Cell::new(false);
            let mut probe = BankProbe {
                surplus,
                ..BankProbe::default()
            };
            let refused = compile_with_sampler_bank(
                &ir,
                &RenderConfig::new(host),
                ArenaPolicy::Reuse,
                || {
                    issued.set(true);
                    issue_plan_id()
                },
                &mut probe,
            );
            assert!(!issued.get());
            assert_eq!(ir, before);
            assert_eq!(probe.calls.len(), 1);
            assert_eq!(probe.calls[0].0, count);
            assert_eq!(
                probe.calls[0].1, !surplus,
                "failure is an actual TryReserveError"
            );
            assert_eq!(
                refused.plan(),
                Err(&CompileError::SamplerSelection {
                    node: NodeId::new(1),
                    message: if surplus {
                        "map-bank reservation exceeds preflight layout"
                    } else {
                        "map-bank allocation failed"
                    },
                })
            );
            if surplus {
                assert!(probe.calls[0].2 > count);
            }
            assert!(refused.report().arena_is_estimated());
            assert!(!refused.report().rows().is_empty());
            assert_eq!(immutable(&refused), immutable(&normal));
            let retry = compile(&ir, &RenderConfig::new(host));
            assert!(retry.plan().is_ok());
            assert_eq!(retry.report(), normal.report());
            assert_eq!(retry.plan().unwrap().prepared_sampler_maps().len(), count);
        }
    }
}

#[test]
fn structural_and_early_memory_refusals_never_attempt_bank_reservation() {
    let map = SampleMap::new(vec![zone()]);
    let malformed = graph_from(map.clone(), PortId::new(99));
    let ir = graph(map);
    for (input, host) in [
        (&malformed, profile()),
        (&ir, limited(PreparedBytes::measured(1))),
    ] {
        let expected = compile(input, &RenderConfig::new(host));
        assert!(expected.plan().is_err());
        let mut probe = BankProbe::default();
        let actual = compile_with_sampler_bank(
            input,
            &RenderConfig::new(host),
            ArenaPolicy::Reuse,
            || panic!("no identity before admission"),
            &mut probe,
        );
        assert!(probe.calls.is_empty());
        assert_eq!(actual, expected);
    }
}

#[test]
fn selection_admission_refuses_before_map_bank_reservation() {
    let ir = graph(SampleMap::first_match(vec![zone(), zone()]));
    let mut probe = BankProbe::default();
    let refused = compile_with_sampler_bank(
        &ir,
        &RenderConfig::new(profile()),
        ArenaPolicy::Reuse,
        || panic!("selection is disabled"),
        &mut probe,
    );
    assert!(probe.calls.is_empty());
    assert!(matches!(
        refused.plan(),
        Err(CompileError::LimitExceeded {
            field: ResourceField::SamplerSelectionZones,
            ..
        })
    ));
}

#[test]
fn graph_without_samplers_never_attempts_map_bank_reservation() {
    let ir = GraphIr::builder()
        .node(NodeId::new(1), IrNodeKind::Silence, ExecutionScope::Global)
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            crate::ir::SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let mut probe = BankProbe::default();
    let outcome = compile_with_sampler_bank(
        &ir,
        &RenderConfig::new(profile()),
        ArenaPolicy::Reuse,
        issue_plan_id,
        &mut probe,
    );
    assert!(probe.calls.is_empty());
    assert!(
        outcome
            .into_plan()
            .unwrap()
            .prepared_sampler_maps()
            .is_empty()
    );
}

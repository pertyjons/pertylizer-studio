//! Cold reservation faults must traverse real compilation without a partial plan.
use super::sampler_map_tests::{graph, profile, sample, sampler, zone};
use super::*;
use crate::{
    ir::{ExecutionScope, NoteProducerDeclaration, SignalDomain},
    quantities::{NormalizedValue, SampleRate, SamplerSelectionWork, SamplerZoneCount, Seconds},
    sample::{
        SampleMap, SampleMapRef, SampleRef,
        preparation::SamplerPreparation,
        prepared::{PreparedSamplerMap, PreparedSamplerZone},
        selection::{
            Reservations, SelectionError, SelectionLimits, SelectionRequirements, SelectionStorage,
        },
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Resolved,
    Selector(SelectionStorage),
}
#[derive(Debug)]
struct Call {
    node: NodeId,
    stage: Stage,
    failed: bool,
    requested: usize,
    capacity: usize,
}
struct Probe {
    target: NodeId,
    stage: Stage,
    surplus: bool,
    calls: Vec<Call>,
    completed: Vec<NodeId>,
}
impl Probe {
    fn new(target: NodeId, stage: Stage, surplus: bool) -> Self {
        Self {
            target,
            stage,
            surplus,
            calls: Vec::new(),
            completed: Vec::new(),
        }
    }
    fn reserve<T>(
        &mut self,
        node: NodeId,
        stage: Stage,
        values: &mut Vec<T>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        assert!(values.is_empty());
        let requested = if (node, stage) != (self.target, self.stage) {
            count
        } else if self.surplus {
            count.checked_add(1).unwrap()
        } else {
            usize::MAX
        };
        let result = values.try_reserve_exact(requested);
        self.calls.push(Call {
            node,
            stage,
            failed: result.is_err(),
            requested: count,
            capacity: values.capacity(),
        });
        result
    }
}
struct SelectorProbe<'a> {
    node: NodeId,
    probe: &'a mut Probe,
}
impl Reservations for SelectorProbe<'_> {
    fn reserve<T>(
        &mut self,
        values: &mut Vec<T>,
        count: usize,
        storage: SelectionStorage,
    ) -> Result<(), SelectionError> {
        self.probe
            .reserve(self.node, Stage::Selector(storage), values, count)
            .map_err(|error| SelectionError::Allocation { storage, error })
    }
}
impl SamplerPreparation for Probe {
    fn reserve_zones(
        &mut self,
        node: NodeId,
        zones: &mut Vec<PreparedSamplerZone>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        self.reserve(node, Stage::Resolved, zones, count)
    }
    fn first_match(
        &mut self,
        node: NodeId,
        zones: Box<[PreparedSamplerZone]>,
        map: &SampleMap,
    ) -> Result<PreparedSamplerMap, SelectionError> {
        let result = PreparedSamplerMap::first_match_with(
            zones,
            map,
            &mut SelectorProbe { node, probe: self },
        );
        if result.is_ok() {
            self.completed.push(node);
        }
        if let Err(
            SelectionError::PreparedLimit { required, limit }
            | SelectionError::ScratchLimit { required, limit },
        ) = &result
        {
            assert!(self.surplus);
            assert!(
                *required > *limit,
                "actual returned capacity exceeds the constructor's byte cap"
            );
        }
        result
    }
}
fn fixture() -> (GraphIr, HostProfile, SelectionRequirements) {
    fixture_with_policy(true)
}
pub(super) fn fixture_with_policy(
    selection: bool,
) -> (GraphIr, HostProfile, SelectionRequirements) {
    let key = |raw| crate::quantities::MidiNote::new(raw).unwrap();
    let first = zone().selected_by_keys(crate::sample::KeyRange::new(key(60), key(61)).unwrap());
    let second = crate::sample::SampleZone::new(SampleRef::new(1), first.root(), first.region())
        .selected_by_keys(crate::sample::KeyRange::new(key(62), key(64)).unwrap());
    let map = if selection {
        SampleMap::first_match(vec![first, second])
    } else {
        SampleMap::new(vec![first])
    };
    let requirements = SelectionRequirements::for_map(&map).unwrap();
    let voice = ExecutionScope::Voice;
    let global = ExecutionScope::Global;
    let mut builder = GraphIr::builder()
        .sample(sample())
        .sample(
            crate::sample::PreparedSample::prepare(
                vec![-0.5; 64],
                ChannelLayout::Mono,
                SampleRate::new(48_000.0).unwrap(),
            )
            .unwrap(),
        )
        .sample_map(map);
    for id in [1, 2] {
        builder = builder.node(NodeId::new(id), sampler(SampleMapRef::new(0)), voice);
    }
    builder = builder
        .node(NodeId::new(3), IrNodeKind::Mix, global)
        .node(NodeId::new(4), IrNodeKind::Output, global)
        .node(
            NodeId::new(5),
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            voice,
        );
    for (source, amp) in [(1, 6), (2, 7)] {
        builder = builder
            .node(NodeId::new(amp), IrNodeKind::Amplifier, voice)
            .connect(
                (NodeId::new(source), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(source), PortId::FIRST),
                (NodeId::new(amp), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(5), PortId::FIRST),
                (NodeId::new(amp), crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            );
    }
    let ir = builder
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: crate::quantities::HeldNoteCount::measured(1),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: crate::quantities::HeldNoteCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let host = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
    .with_sampler_selection(
        SelectionLimits::new(
            SamplerZoneCount::measured(requirements.zones().get() * 2),
            SamplerSelectionWork::measured(requirements.work().get() * 2),
            requirements.scratch(),
            PreparedBytes::measured(requirements.prepared_map_bytes().unwrap().get() * 2),
        )
        .unwrap(),
    );
    (ir, host, requirements)
}
fn expected_message(stage: Stage, surplus: bool) -> &'static str {
    match (stage, surplus) {
        (Stage::Resolved, false) => "resolved-zone allocation failed",
        (Stage::Resolved, true) => "zone reservation exceeds preflight layout",
        (Stage::Selector(SelectionStorage::Zones), false) => "selector zone allocation failed",
        (Stage::Selector(SelectionStorage::Runs), false) => "selector run allocation failed",
        (Stage::Selector(SelectionStorage::Boundaries), false) => {
            "selector boundary allocation failed"
        }
        (Stage::Selector(SelectionStorage::Zones | SelectionStorage::Runs), true) => {
            "selector retained storage exceeds preflight layout"
        }
        (Stage::Selector(SelectionStorage::Boundaries), true) => {
            "selector scratch storage exceeds preflight layout"
        }
    }
}
fn check_refusal(
    ir: &GraphIr,
    host: HostProfile,
    node: NodeId,
    stage: Stage,
    surplus: bool,
    normal: &CompileOutcome,
) {
    let before = ir.clone();
    let mut probe = Probe::new(node, stage, surplus);
    let refused = compile_with_preparation(
        ir,
        &RenderConfig::new(host),
        ArenaPolicy::Reuse,
        issue_plan_id,
        &mut NativeSamplerBankReservation,
        &mut probe,
    );
    assert_eq!(
        refused.plan(),
        Err(&CompileError::SamplerSelection {
            node,
            message: expected_message(stage, surplus)
        })
    );
    assert_eq!(ir, &before);
    assert_eq!(refused.report(), normal.report());
    assert!(!refused.report().arena_is_estimated());
    let calls: Vec<_> = probe
        .calls
        .iter()
        .filter(|call| call.node == node)
        .collect();
    let target = calls.iter().find(|call| call.stage == stage).unwrap();
    assert_eq!(
        target.failed, !surplus,
        "an allocation failure is a real TryReserveError"
    );
    if surplus {
        assert!(target.capacity > target.requested);
    }
    let stages = [
        Stage::Resolved,
        Stage::Selector(SelectionStorage::Zones),
        Stage::Selector(SelectionStorage::Runs),
        Stage::Selector(SelectionStorage::Boundaries),
    ];
    let end = if surplus && stage != Stage::Resolved {
        stages.len()
    } else {
        stages
            .iter()
            .position(|candidate| *candidate == stage)
            .unwrap()
            + 1
    };
    assert_eq!(
        calls.iter().map(|call| call.stage).collect::<Vec<_>>(),
        stages[..end]
    );
    assert!(!probe.completed.contains(&node));
    if node == NodeId::new(2) {
        assert_eq!(
            probe.completed,
            [NodeId::new(1)],
            "an earlier map was completely prepared"
        );
    }
    let retry = compile(ir, &RenderConfig::new(host));
    assert!(retry.plan().is_ok());
    assert_eq!(retry.report(), normal.report());
}
#[test]
fn every_compiled_reservation_stage_refuses_at_either_sampler_and_allows_retry() {
    let (ir, host, required) = fixture();
    let normal = compile(&ir, &RenderConfig::new(host));
    let maps = normal.plan().unwrap().prepared_sampler_maps();
    assert_eq!(maps.len(), 2);
    assert_eq!(
        maps.iter()
            .map(|map| map.retained_bytes().get())
            .sum::<u64>(),
        required.prepared_map_bytes().unwrap().get() * 2
    );
    for stage in [
        Stage::Resolved,
        Stage::Selector(SelectionStorage::Zones),
        Stage::Selector(SelectionStorage::Runs),
        Stage::Selector(SelectionStorage::Boundaries),
    ] {
        for surplus in [false, true] {
            for node in [NodeId::new(1), NodeId::new(2)] {
                check_refusal(&ir, host, node, stage, surplus, &normal);
            }
        }
    }
}
#[test]
fn singleton_resolved_storage_faults_share_the_real_compile_path() {
    let ir = graph(SampleMap::new(vec![zone()]));
    let host = profile();
    let normal = compile(&ir, &RenderConfig::new(host));
    assert!(normal.plan().is_ok());
    for surplus in [false, true] {
        check_refusal(&ir, host, NodeId::new(1), Stage::Resolved, surplus, &normal);
    }
}
#[test]
fn legacy_multizone_refusal_precedes_any_zone_preparation() {
    let ir = graph(SampleMap::new(vec![zone(), zone()]));
    let mut probe = Probe::new(NodeId::new(1), Stage::Resolved, false);
    let refused = compile_with_preparation(
        &ir,
        &RenderConfig::new(profile()),
        ArenaPolicy::Reuse,
        issue_plan_id,
        &mut NativeSamplerBankReservation,
        &mut probe,
    );
    assert!(matches!(
        refused.plan(),
        Err(CompileError::MapBeyondOneZone { zones: 2, .. })
    ));
    assert!(probe.calls.is_empty());
    assert!(probe.completed.is_empty());
}

mod owner_matrix;

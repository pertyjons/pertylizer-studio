use super::*;
use crate::{
    ir::{ExecutionScope, SignalDomain},
    latency::CompensationPolicy,
    quantities::{Amplitude, CostRatio, CutoffFrequency, Resonance, SampleRate},
    report::{LatencyAccounting, LatencyContributor},
};
fn profile(layout: ChannelLayout, hz: f32, advisory: bool) -> HostProfile {
    let p =
        HostProfile::harness(SampleRate::new(hz).unwrap(), FrameCount::new(512), layout).unwrap();
    if !advisory {
        return p;
    }
    let l = p.limits();
    let l = crate::profile::RenderLimits::new(
        l.stream(),
        l.graph(),
        l.voices(),
        l.events(),
        l.observation(),
        l.mixing(),
        l.memory(),
        l.script(),
        l.recording(),
        crate::profile::CostBudget::new(CostRatio::limit(1e-9).unwrap()).unwrap(),
    )
    .unwrap();
    HostProfile::new(p.capabilities(), l).unwrap()
}
fn feedback(bad_filter: bool) -> GraphIr {
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
        compensation: CompensationPolicy::Decline,
        ..PlanDeclarations::default()
    });
    for (id, kind) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
        ),
        (2, IrNodeKind::FeedbackDelay),
        (3, IrNodeKind::Mix),
        (4, IrNodeKind::Output),
        (
            5,
            if bad_filter {
                IrNodeKind::Filter {
                    cutoff: CutoffFrequency::new(100_000.0).unwrap(),
                    resonance: Resonance::BUTTERWORTH,
                }
            } else {
                IrNodeKind::Latency {
                    frames: FrameCount::new(17),
                }
            },
        ),
    ] {
        b = b.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (a, z) in [(1, 5), (5, 3), (2, 3), (3, 2), (3, 4)] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
fn voice() -> GraphIr {
    use crate::ir::NoteProducerDeclaration;
    use crate::quantities::VoiceCount;
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(3),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(3),
        voices_per_instrument: VoiceCount::measured(3),
        ..PlanDeclarations::default()
    });
    for (id, kind, scope) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        ),
        (
            2,
            IrNodeKind::Latency {
                frames: FrameCount::new(7),
            },
            ExecutionScope::Voice,
        ),
        (
            3,
            IrNodeKind::Controller {
                kind: crate::controller::ControllerKind::ModWheel,
            },
            ExecutionScope::Global,
        ),
        (4, IrNodeKind::Amplifier, ExecutionScope::Voice),
        (5, IrNodeKind::Output, ExecutionScope::Global),
    ] {
        b = b.node(NodeId::new(id), kind, scope);
    }
    for (from, to, port, domain) in [
        (1, 2, PortId::FIRST, SignalDomain::Audio),
        (2, 4, PortId::FIRST, SignalDomain::Audio),
        (3, 4, crate::node::AMPLIFIER_CONTROL, SignalDomain::Control),
        (4, 5, PortId::FIRST, SignalDomain::Audio),
    ] {
        b = b.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), port),
            domain,
        );
    }
    b.build().unwrap()
}
fn capacity_declarations() -> GraphIr {
    let program = |id, n| {
        crate::ir::IrProgram::new(
            crate::ir::ProgramId::new(id),
            InstructionCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            SlotCount::measured(n),
            3,
        )
    };
    GraphIr::builder()
        .declaring(PlanDeclarations {
            programs: vec![program(91, 5), program(12, 7), program(13, 7)],
            events_per_quantum: EventCount::measured(43),
            held_notes_per_take: HeldNoteCount::measured(17),
            recorded_events_per_take: EventCount::measured(79),
            ..PlanDeclarations::default()
        })
        .node(NodeId::new(99), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap()
}
fn with_capture(p: HostProfile) -> HostProfile {
    use crate::profile::{CaptureLimits, CaptureLimitsInput, RenderLimits};
    use crate::quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, ProjectionTickCount,
        TrackedInputNoteCount,
    };
    let capture = CaptureLimits::new(CaptureLimitsInput {
        max_tracked_input_notes: TrackedInputNoteCount::measured(64),
        max_capture_sources: CaptureSourceCount::measured(2),
        max_capture_passes: CapturePassCount::measured(3),
        max_pending_capture_results: CaptureResultCount::measured(4),
        max_capture_bytes: PreparedBytes::measured(1_000_000),
        max_audio_capture_frames: FrameCount::new(31),
        max_projection_ticks: ProjectionTickCount::measured(41),
        capture_lateness_allowance: FrameCount::new(5),
    })
    .unwrap();
    let l = p.limits();
    HostProfile::new(
        p.capabilities(),
        RenderLimits::new(
            l.stream(),
            l.graph(),
            l.voices(),
            l.events(),
            l.observation(),
            l.mixing(),
            l.memory(),
            l.script(),
            l.recording().with_capture(capture).unwrap(),
            l.cost(),
        )
        .unwrap(),
    )
    .unwrap()
}
fn paths(ir: &GraphIr, p: &HostProfile) -> crate::latency::PathLatencies {
    let v = validate(ir, p.capabilities().channel_layout()).unwrap();
    crate::latency::analyze(
        ir,
        v.order(),
        p.capabilities().sample_rate(),
        ir.declarations().compensation,
    )
    .unwrap()
}
#[test]
fn fixed_rows_match_all_original_formulas_and_complete_reports() {
    let sample = super::sampler_map_tests::graph(crate::sample::SampleMap::new(vec![
        super::sampler_map_tests::zone(),
    ]));
    let empty = GraphIr::builder()
        .node(NodeId::new(99), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap();
    let graphs = [
        feedback(false),
        feedback(true),
        sample,
        empty,
        voice(),
        capacity_declarations(),
    ];
    for hz in [44_100.0, 48_000.0, 96_000.0] {
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            for p in [
                profile(layout, hz, false),
                with_capture(profile(layout, hz, true)),
            ] {
                for ir in &graphs {
                    // Invalid-layout inputs still owe an unanalysed preflight report.
                    let path = validate(ir, layout).ok().and_then(|v| {
                        crate::latency::analyze(
                            ir,
                            v.order(),
                            p.capabilities().sample_rate(),
                            ir.declarations().compensation,
                        )
                        .ok()
                    });
                    for analysed in [false, true] {
                        for (arena, inserted, tuning, history) in [
                            (0, 0, 0, 0),
                            (137, 3, 211, 511),
                            (u64::MAX, u64::MAX, u64::MAX, u64::MAX),
                        ] {
                            let input = if analysed { path.as_ref() } else { None };
                            let actual = build_report(
                                ir,
                                &p,
                                arena,
                                inserted,
                                tuning,
                                input.cloned(),
                                history,
                            );
                            assert_eq!(actual.rows().len(), ResourceField::COUNT);
                            assert_eq!(
                                actual.rows().iter().map(|r| r.field()).collect::<Vec<_>>(),
                                ResourceField::ALL
                            );
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn custom_rows_and_duplicate_latency_contributors_preserve_sequence_and_equality() {
    let ir = feedback(false);
    let p = profile(ChannelLayout::Mono, 48_000.0, false);
    let inline = build_report(&ir, &p, 0, 0, 0, None, 0);
    let custom = ResourceReport::new(
        inline.rows().to_vec(),
        inline.latency().clone(),
        *inline.reported(),
        inline.capability_source(),
    );
    assert_eq!(inline, custom);
    assert_eq!(format!("{inline:?}"), format!("{custom:?}"));
    let mut changed_rows = inline.rows().to_vec();
    let first = changed_rows[0];
    changed_rows[0] = ResourceRow::new(
        first.field(),
        ResourceAmount::NotConfigured,
        first.available(),
        first.contributor(),
    );
    let changed = ResourceReport::new(
        changed_rows,
        inline.latency().clone(),
        *inline.reported(),
        inline.capability_source(),
    );
    assert_ne!(inline.rows(), changed.rows());
    assert_ne!(inline, changed);
    let changed = ResourceReport::new(
        inline.rows().to_vec(),
        LatencyAccounting::default()
            .with(LatencyContributor::RenderQuantumCarry, FrameCount::new(1)),
        *inline.reported(),
        inline.capability_source(),
    );
    assert_eq!(inline.rows(), changed.rows());
    assert_ne!(
        inline.latency().contributors(),
        changed.latency().contributors()
    );
    assert_ne!(inline, changed);
    let source = paths(&ir, &profile(ChannelLayout::Stereo, 48_000.0, false));
    let complete = build_report(&ir, &p, 0, 0, 0, Some(source.clone()), 0);
    let no_paths = complete.latency().contributors().iter().fold(
        LatencyAccounting::default(),
        |latency, (contributor, frames)| latency.with(*contributor, *frames),
    );
    let changed = ResourceReport::new(
        complete.rows().to_vec(),
        no_paths,
        *complete.reported(),
        complete.capability_source(),
    );
    assert_eq!(complete.rows(), changed.rows());
    assert_eq!(
        complete.latency().contributors(),
        changed.latency().contributors()
    );
    assert_ne!(complete.latency().paths(), changed.latency().paths());
    assert_ne!(complete, changed);
    let q = ReportedQuantities::new(
        crate::quantities::ScriptWorkPerQuantum::NONE,
        IrObject::Plan,
        None,
    );
    let values = vec![inline.rows()[0]; ResourceField::COUNT + 71];
    let custom = ResourceReport::new(
        values.clone(),
        LatencyAccounting::default(),
        q,
        p.capabilities().source(),
    );
    assert_eq!(custom.rows(), values);
    let empty = ResourceReport::new(
        Vec::new(),
        LatencyAccounting::default(),
        q,
        p.capabilities().source(),
    );
    assert!(empty.rows().is_empty());
    let mut latency = LatencyAccounting::default();
    let mut expected = Vec::new();
    for i in 0..7 {
        let entry = (LatencyContributor::RenderQuantumCarry, FrameCount::new(i));
        expected.push(entry);
        latency = latency.with(entry.0, entry.1);
        assert_eq!(latency.contributors(), expected);
    }
    assert_eq!(latency.total(), Some(FrameCount::new(21)));
    assert_eq!(
        latency.frames_of(LatencyContributor::RenderQuantumCarry),
        Some(FrameCount::ZERO)
    );
    assert_eq!(latency, latency.clone());
}

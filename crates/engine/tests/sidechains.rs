//! Current-quantum sidechain timing and path compensation.
mod common;
use perty_engine::compile::{RenderConfig, compile};
use perty_engine::inserts::CompressorSettings;
use perty_engine::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use perty_engine::offline::render_offline;
use perty_engine::quantities::{Amplitude, ChannelLayout, Hertz};
use perty_engine::quantities::{Decibels, Milliseconds, Ratio};
use perty_engine::render::{AudioBlockMut, Renderer, TimedEvents};
use perty_engine::stream::StreamControl;
use perty_engine::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor};

fn settings() -> CompressorSettings {
    CompressorSettings {
        ratio: Ratio::new(10.0).unwrap(),
        attack: Milliseconds::new(0.1).unwrap(),
        release: Milliseconds::new(10.0).unwrap(),
        sidechain_enabled: true,
        sidechain_filter: Hertz::new(20.0).unwrap(),
        ..Default::default()
    }
}
fn graph(delay: u64, connected: bool, detector_level: f32) -> GraphIr {
    let mut b = GraphIr::builder();
    for (id, kind) in [
        (
            9,
            IrNodeKind::Constant {
                level: Amplitude::new(0.5).expect("level"),
            },
        ),
        (
            8,
            IrNodeKind::Constant {
                level: Amplitude::new(detector_level).expect("level"),
            },
        ),
        (
            7,
            IrNodeKind::Latency {
                frames: FrameCount::new(delay),
            },
        ),
        (
            2,
            IrNodeKind::Compressor {
                settings: settings(),
            },
        ),
        (1, IrNodeKind::Output),
    ] {
        b = b.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (from, to, port) in [(9, 2, 0), (8, 7, 0), (2, 1, 0)] {
        b = b.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), PortId::new(port)),
            SignalDomain::Audio,
        );
    }
    if connected {
        b = b.connect(
            (NodeId::new(7), PortId::FIRST),
            (NodeId::new(2), PortId::new(1)),
            SignalDomain::Audio,
        );
    }
    b.build().expect("graph")
}
fn plan(ir: &GraphIr) -> perty_engine::plan::CompiledPlan {
    compile(
        ir,
        &RenderConfig::new(common::profile(4096, ChannelLayout::Stereo)),
    )
    .into_plan()
    .expect("plan")
}
/// The fault of a compressor that the plan refuses.
fn refusal(settings: CompressorSettings) -> Option<String> {
    let ir = GraphIr::builder()
        .node(
            NodeId::new(2),
            IrNodeKind::Compressor { settings },
            ExecutionScope::Global,
        )
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap();
    let config = RenderConfig::new(common::profile(4096, ChannelLayout::Stereo));
    let outcome = compile(&ir, &config).into_plan();
    outcome.err().map(|fault| format!("{fault:?}"))
}
fn samples(ir: &GraphIr) -> Vec<f32> {
    render_offline(plan(ir), FrameCount::new(2048), PlanPosition::ZERO, &[]).expect("render")
}

#[test]
fn detector_changes_gain_without_becoming_an_audible_input() {
    let loud = samples(&graph(0, true, 1.0));
    let silent = samples(&graph(0, true, 0.0));
    let absent = samples(&graph(0, false, 0.0));
    assert_ne!(loud, silent);
    assert_ne!(
        silent, absent,
        "a silent cable must not select the unpatched fallback"
    );
    assert!(loud[2048..].iter().all(|value| *value < 0.1));
    assert!(silent[2048..].iter().all(|value| *value == 0.5));
}

#[test]
fn detector_latency_aligns_main_audio_and_is_independent_of_callback_size() {
    let p = plan(&graph(137, true, 1.0));
    assert_eq!(p.added_latency(), FrameCount::new(201));
    assert!(
        p.path_latencies()
            .edges()
            .iter()
            .any(|edge| edge.compensation() == FrameCount::new(137))
    );
    let drive = |pattern: &[usize]| {
        let (_, mut renderer) = StreamControl::open(
            p.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .expect("open");
        let mut out = vec![0.0; 4096];
        let mut at = 0;
        let mut index = 0;
        while at < out.len() {
            let n = pattern[index % pattern.len()].min((out.len() - at) / 2);
            renderer
                .render(
                    AudioBlockMut::new(&mut out[at..at + n * 2], n, ChannelLayout::Stereo)
                        .expect("shape"),
                    TimedEvents::EMPTY,
                )
                .expect("render");
            at += n * 2;
            index += 1;
        }
        out
    };
    let expected = drive(&[2048]);
    assert!(expected[..402].iter().all(|s| *s == 0.0));
    assert!(expected[402] > 0.0);
    for pattern in [&[64][..], &[256], &[13, 257, 1, 63]] {
        assert_eq!(expected, drive(pattern));
    }
}

#[test]
fn dynamics_outside_their_range_are_refused() {
    let base = CompressorSettings::default();
    let decibels = |value| Decibels::new(value).unwrap();
    let corner = Hertz::new(501.0).unwrap();
    for (field, settings) in [
        (
            "threshold",
            CompressorSettings {
                threshold: decibels(-61.0),
                ..base
            },
        ),
        (
            "threshold",
            CompressorSettings {
                threshold: decibels(1.0),
                ..base
            },
        ),
        (
            "sidechain_filter",
            CompressorSettings {
                sidechain_enabled: true,
                sidechain_filter: corner,
                ..base
            },
        ),
    ] {
        let fault = refusal(settings).expect("refused");
        assert!(fault.contains(field), "{fault}");
    }
    // Detector HPF applies to both internal and external detectors, so an out-of-range corner is refused either way.
    let internal_bad = CompressorSettings {
        sidechain_filter: corner,
        ..base
    };
    let fault = refusal(internal_bad).expect("refused");
    assert!(fault.contains("sidechain_filter"), "{fault}");
}

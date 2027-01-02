//! Phase 3 falsifier suite (A3.1–A3.15):
//! Verifies every V1-inherited DSP bug fix directly against its falsifiable
//! mathematical/acoustic criterion from
//! `pertylizer@3363410e:plans/v2-engine-audit-and-roadmap.md`.

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::controller::BipolarValue;
use perty_engine::inserts::CompressorSettings;
use perty_engine::inserts::{
    BbdDelaySettings, ConvolverDecay, ConvolverSettings, FftSizeOption, FlangerSettings,
    FrequencyShifterSettings, GranularFxSettings, ImpulseResponse, PhaseVocoderSettings,
    ReverseGateMode, ReverseGateReverbSettings, ReverseGateTrigger, ShimmerReverbSettings,
    VocoderSettings, WaveshaperCurve, WaveshaperSettings,
};
use perty_engine::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use perty_engine::node::kernels::{
    self, ControlIndex, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, TimedControl,
};
use perty_engine::node::{prepare_table, timing_of};
use perty_engine::output::OutputLimiting;
use perty_engine::profile::HostProfile;
use perty_engine::quantities::{
    ChannelLayout, Decibels, Gain, Hertz, Milliseconds, NormalizedValue, ParameterValue, Ratio,
    SampleRate, Seconds, Semitones,
};
use perty_engine::tempo::Bpm;
use perty_engine::time::{FrameCount, QuantumOffset, QuantumTimeline};
use perty_engine::voice::{
    AmFormantSettings, BeatDetectorSettings, BodyResonanceSettings, EasingCurve, EuclideanSettings,
    FooglersSettings, FormantFilterSettings, KineticLoopMode, KineticModulatorSettings, MathAlgo,
    MathOscillatorSettings, MechanicalNoiseSettings, MechanicalNoiseType, NoiseSettings, NoiseType,
    PadSynthSettings, PitchTrackerSettings, RingModSettings, SidClock, SidFrequencyMask,
    SidFrequencyRegister, SidModel, SidOscillatorSettings, SidPulseWidthRegister, SidQuality,
    SidSeed, SidSequenceLength, SidSequenceRate, SidWaveformMask, SpatialPannerSettings, StepCount,
    TuringMachineSettings, TuringScale, VocalTractSettings, VoiceNoiseSeed, VoiceSynthSettings,
    Waveform,
};

mod chaos;
mod core_fixes;
mod formants;
mod high_rates;
mod pad_and_beat;
mod phase_vocoder;
mod pitch_tracker;
mod sequencers;

const NODE: NodeId = NodeId::new(1);
const OUT: NodeId = NodeId::new(2);

fn norm(v: f32) -> NormalizedValue {
    NormalizedValue::new(v).expect("normalized")
}

fn bip(v: f32) -> BipolarValue {
    BipolarValue::new(v).expect("bipolar")
}

fn hz(v: f32) -> Hertz {
    Hertz::new(v).expect("hz")
}

fn ms(v: f32) -> Milliseconds {
    Milliseconds::new(v).expect("ms")
}

fn sec(v: f32) -> Seconds {
    Seconds::new(v).expect("seconds")
}

fn gain(v: f32) -> Gain {
    Gain::new(v).expect("gain")
}

/// Prepare a single node inside a minimal valid plan at `rate` so tests exercise the
/// exact production `prepare` + `initialize_history` + `NodeState::initial` path.
fn prepare_node(
    kind: IrNodeKind,
    rate: SampleRate,
    scope: ExecutionScope,
    layout: ChannelLayout,
) -> (PreparedNode, NodeState, Vec<f32>) {
    let mut b = GraphIr::builder();
    let src = NodeId::new(10);
    let src_kind = match layout {
        ChannelLayout::Mono => IrNodeKind::Silence,
        ChannelLayout::Stereo => IrNodeKind::Silence,
    };
    b = b.node(src, src_kind, scope).node(NODE, kind, scope).node(
        OUT,
        IrNodeKind::Output,
        ExecutionScope::Global,
    );
    // Connect a dummy source to any input ports only where needed; here we just need
    // `NODE` present in a valid graph or use `prepare` via a single-node plan.
    // Because voice/insert graphs vary in required inputs, compile with a minimal valid
    // connection to `OUT` when global, or drive directly via `NodeDeclaration::prepare`.
    let _ = b;
    // Build a minimal single-insert or single-voice plan via a tiny helper graph.
    let plan = match scope {
        ExecutionScope::Global => {
            let ir = GraphIr::builder()
                .node(src, IrNodeKind::Silence, ExecutionScope::Global)
                .node(NODE, kind, ExecutionScope::Global)
                .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (src, PortId::FIRST),
                    (NODE, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (NODE, PortId::FIRST),
                    (OUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .expect("global ir");
            let prof = HostProfile::harness(rate, FrameCount::new(64), layout).expect("profile");
            compile(&ir, &RenderConfig::new(prof))
                .into_plan()
                .expect("compile global")
        }
        ExecutionScope::Voice => {
            let vout = NodeId::new(3);
            let sum = NodeId::new(4);
            let ir = GraphIr::builder()
                .node(NODE, kind, ExecutionScope::Voice)
                .node(
                    vout,
                    IrNodeKind::VoiceOutput {
                        settings: perty_engine::output::VoiceOutputSettings {
                            level: perty_engine::quantities::Gain::UNITY,
                            pan: BipolarValue::CENTER,
                            mute: false,
                        },
                        limiting: OutputLimiting::Unbounded,
                        dither: false,
                    },
                    ExecutionScope::Voice,
                )
                .node(sum, IrNodeKind::Mix, ExecutionScope::Global)
                .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NODE, PortId::FIRST),
                    (vout, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (vout, PortId::FIRST),
                    (sum, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (sum, PortId::FIRST),
                    (OUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .expect("voice ir");
            let prof = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
                .expect("profile");
            compile(&ir, &RenderConfig::new(prof))
                .into_plan()
                .expect("compile voice")
        }
        _ => unreachable!(),
    };
    let prepared = *plan
        .prepared_nodes()
        .iter()
        .find(|p| {
            !matches!(
                p,
                PreparedNode::Silence
                    | PreparedNode::VoiceOutput { .. }
                    | PreparedNode::Mix
                    | PreparedNode::Copy
                    | PreparedNode::Gain { .. }
            )
        })
        .expect("prepared target node");
    let state = NodeState::initial(&prepared);
    let frames = kernels::history_frames(&prepared);
    let mul = if layout == ChannelLayout::Stereo && scope == ExecutionScope::Global {
        2
    } else {
        1
    };
    let history = vec![0.0_f32; frames * mul];
    (prepared, state, history)
}

fn prepare_node_with_table(
    kind: IrNodeKind,
    rate: SampleRate,
    scope: ExecutionScope,
    layout: ChannelLayout,
) -> (PreparedNode, NodeState, Box<[f32]>, Vec<f32>) {
    let (prepared, state, history) = prepare_node(kind, rate, scope, layout);
    let table = prepare_table(&prepared).expect("prepared derived table");
    (prepared, state, table, history)
}

fn prepare_voice_control_node(
    kind: IrNodeKind,
    rate: SampleRate,
) -> (PreparedNode, NodeState, Vec<f32>) {
    let amp = NodeId::new(5);
    let osc = NodeId::new(6);
    let vout = NodeId::new(3);
    let sum = NodeId::new(4);
    let ir = GraphIr::builder()
        .node(osc, IrNodeKind::Silence, ExecutionScope::Voice)
        .node(NODE, kind, ExecutionScope::Voice)
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(
            vout,
            IrNodeKind::VoiceOutput {
                settings: perty_engine::output::VoiceOutputSettings {
                    level: perty_engine::quantities::Gain::UNITY,
                    pan: BipolarValue::CENTER,
                    mute: false,
                },
                limiting: OutputLimiting::Unbounded,
                dither: false,
            },
            ExecutionScope::Voice,
        )
        .node(sum, IrNodeKind::Mix, ExecutionScope::Global)
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (osc, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NODE, PortId::FIRST),
            (amp, PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (vout, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (vout, PortId::FIRST),
            (sum, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (sum, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("voice control ir");
    let prof =
        HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo).expect("profile");
    let plan = compile(&ir, &RenderConfig::new(prof))
        .into_plan()
        .expect("compile voice control");
    let prepared = *plan
        .prepared_nodes()
        .iter()
        .find(|p| {
            !matches!(
                p,
                PreparedNode::Silence
                    | PreparedNode::Amplifier
                    | PreparedNode::VoiceOutput { .. }
                    | PreparedNode::Mix
                    | PreparedNode::Copy
                    | PreparedNode::Gain { .. }
            )
        })
        .expect("prepared control node");
    let state = NodeState::initial(&prepared);
    let history = vec![0.0_f32; kernels::history_frames(&prepared)];
    (prepared, state, history)
}

fn dft_mag_hann(samples: &[f32], freq_hz: f64, sr_hz: f64) -> f64 {
    let n = samples.len();
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in samples.iter().enumerate() {
        let w = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / n as f64).cos());
        let ang = std::f64::consts::TAU * freq_hz * i as f64 / sr_hz;
        re += f64::from(s) * w * ang.cos();
        im += f64::from(s) * w * ang.sin();
    }
    re.hypot(im)
}

fn find_peak_hz(samples: &[f32], lo_hz: f64, hi_hz: f64, step_hz: f64, sr_hz: f64) -> f64 {
    let mut best_f = lo_hz;
    let mut best_m = -1.0_f64;
    let mut f = lo_hz;
    while f <= hi_hz {
        let m = dft_mag_hann(samples, f, sr_hz);
        if m > best_m {
            best_m = m;
            best_f = f;
        }
        f += step_hz;
    }
    // Fine search around peak
    let fine_lo = (best_f - step_hz).max(lo_hz);
    let fine_hi = (best_f + step_hz).min(hi_hz);
    let fine_step = step_hz * 0.05;
    f = fine_lo;
    while f <= fine_hi {
        let m = dft_mag_hann(samples, f, sr_hz);
        if m > best_m {
            best_m = m;
            best_f = f;
        }
        f += fine_step;
    }
    best_f
}

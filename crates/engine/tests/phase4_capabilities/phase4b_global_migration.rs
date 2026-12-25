use super::*;
use perty_engine::{
    controller::BipolarValue,
    host::session::{
        SessionCommandCapacity, SessionLimits, SessionOutcome,
        transfer::{
            ContinuationLimits, SessionAudio, SessionControl, SessionTransferLimits,
            replacement::{
                PlanReplacementError, PlanReplacementKind, PlanReplacementOutcome, RunningEditMode,
                RunningReplacementRequest,
            },
        },
    },
    inserts::{
        BbdDelaySettings, ChorusSettings, ConvolverDecay, ConvolverSettings,
        CrossoverSplitterSettings, EnsembleChorusSettings, EqSettings, FftSizeOption,
        FlangerSettings, FrequencyShifterSettings, GranularFxSettings, ImpulseResponse,
        LimiterSettings, PhaseVocoderSettings, PhaserSettings, ReverbSettings, ReverseGateMode,
        ReverseGateReverbSettings, ReverseGateTrigger, ShimmerReverbSettings, SpectralBlurSettings,
        TransientShaperSettings, UnivibeSettings, VocoderSettings, WaveshaperCurve,
        WaveshaperSettings,
    },
    ir::{NoteProducerDeclaration, PlanDeclarations, parameters},
    plan::CompiledPlan,
    quantities::{
        Amplitude, BitDepth, CutoffFrequency, Decibels, EventCount, Gain, HeldNoteCount,
        Milliseconds, ParameterValue, PreparedBytes, RecordCount, Resonance, Seconds, Semitones,
        Velocity,
    },
    render::AudioBlockMut,
    schedule::{AdmittedCompiledStream, CompiledPayload, PlanEvent},
    time::SampleTime,
};

mod inserts;
use inserts::*;
mod running;
use running::*;
mod stopped;

const SRC: NodeId = NodeId::new(10);
const EXTRA_UP: NodeId = NodeId::new(15);
const INSERT: NodeId = NodeId::new(20);
const EXTRA_DOWN: NodeId = NodeId::new(25);
const TRIM: NodeId = NodeId::new(30);
const OUT: NodeId = NodeId::new(40);
const ENV: NodeId = NodeId::new(11);
const AMP: NodeId = NodeId::new(12);

fn profile(hz: f32) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(hz).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}

fn limits() -> SessionTransferLimits {
    SessionTransferLimits {
        session: SessionLimits {
            commands: SessionCommandCapacity::new(8).unwrap(),
            command_bytes: PreparedBytes::measured(256_000),
        },
        control_bytes: PreparedBytes::measured(256_000),
    }
}

fn witness_limits() -> ContinuationLimits {
    ContinuationLimits {
        maximum_transition_records: RecordCount::limit(4_096).unwrap(),
        maximum_stamped_events: EventCount::limit(4_096).unwrap(),
        witness_bytes: PreparedBytes::limit(256_000).unwrap(),
        transition_bytes: PreparedBytes::limit(256_000).unwrap(),
    }
}

fn collect(control: &mut SessionControl, audio: &mut SessionAudio) {
    while let Some(packet) = audio.take_completed() {
        let receipt = control.collect(packet).unwrap();
        assert!(matches!(receipt.outcome, SessionOutcome::Applied { .. }));
    }
}

fn render_stereo_zero_alloc(audio: &mut SessionAudio, frames: usize) -> Vec<u32> {
    let mut out = vec![0.0_f32; frames * 2];
    let mut offset = 0;
    while offset < frames {
        let n = 64.min(frames - offset);
        let block = AudioBlockMut::new(
            &mut out[offset * 2..(offset + n) * 2],
            n,
            ChannelLayout::Stereo,
        )
        .unwrap();
        let stats = allocation_counter::measure(|| {
            audio.render(block).unwrap();
        });
        assert_eq!(
            stats.count_total, 0,
            "audio render must perform zero heap allocations"
        );
        offset += n;
    }
    out.into_iter().map(f32::to_bits).collect()
}

fn build_insert_plan(
    kind: IrNodeKind,
    extra_upstream: bool,
    insert_id: NodeId,
    prof: HostProfile,
) -> CompiledPlan {
    let mut builder = GraphIr::builder()
        .node(
            SRC,
            IrNodeKind::Saw {
                frequency: Hertz::new(223.0).unwrap(),
                amplitude: Amplitude::new(0.65).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(insert_id, kind, ExecutionScope::Global)
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global);
    let upstream = if extra_upstream {
        builder = builder
            .node(
                EXTRA_UP,
                IrNodeKind::Gain {
                    factor: Gain::UNITY,
                },
                ExecutionScope::Global,
            )
            .connect(
                (SRC, PortId::FIRST),
                (EXTRA_UP, PortId::FIRST),
                SignalDomain::Audio,
            );
        EXTRA_UP
    } else {
        SRC
    };
    let ir = builder
        .connect(
            (upstream, PortId::FIRST),
            (insert_id, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (insert_id, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("insert graph ir");
    compile(&ir, &RenderConfig::new(prof))
        .into_plan()
        .expect("compile insert plan")
}

#[derive(Clone, Copy)]
enum StoppedSwapMode {
    Uninterrupted,
    CompatibleMigrated,
    /// Preserves `SRC` state bit-exact while giving the insert a fresh `NodeId` so only the
    /// insert starts fresh (isolating insert state from source phase).
    IsolateFreshInsert,
}

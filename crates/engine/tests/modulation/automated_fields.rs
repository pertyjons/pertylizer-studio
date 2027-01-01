//! Module fields that automation can move: the detune, the pulse width and the reverb mix.
use super::*;
use perty_engine::controller::BipolarValue;
use perty_engine::inserts::ReverbSettings;
use perty_engine::ir::ParameterId;
use perty_engine::node::NodeKindId;
use perty_engine::quantities::{Gain, MidiNote, PitchCents, Semitones, Velocity};
use perty_engine::voice::{
    AntiAliasMode, EnvelopeShaping, FmMode, OscillatorSettings, OscillatorUnisonCount, SidClock,
    SidFrequencyMask, SidFrequencyRegister, SidModel, SidOscillatorSettings, SidPulseWidthRegister,
    SidQuality, SidSeed, SidSequenceLength, SidSequenceRate, SidWaveformMask, VoiceNoiseSeed,
    Waveform,
};

fn part(value: f32) -> NormalizedValue {
    NormalizedValue::new(value).expect("normalized")
}

fn oscillator(cents: f32) -> IrNodeKind {
    IrNodeKind::Oscillator {
        settings: OscillatorSettings {
            waveform: Waveform::Sawtooth,
            frequency: hz(440.0),
            detune: PitchCents::ZERO,
            octave: Semitones::ZERO,
            pulse_width: part(0.5),
            level: Gain::UNITY,
            phase: NormalizedValue::ZERO,
            fm_mode: FmMode::Exponential,
            fm_amount: BipolarValue::ZERO,
            unison_voices: OscillatorUnisonCount::try_from(3).expect("voices"),
            unison_detune: PitchCents::new(cents).expect("cents"),
            unison_spread: NormalizedValue::ZERO,
            unison_phase_random: NormalizedValue::ZERO,
            cross_mod_amount: NormalizedValue::ZERO,
            anti_alias: AntiAliasMode::PolyBlep,
            glide_time: Seconds::ZERO,
            seed: VoiceNoiseSeed::from_identity(1),
        },
    }
}

fn sid(width: u32) -> IrNodeKind {
    IrNodeKind::SidOscillator {
        settings: SidOscillatorSettings {
            noise_seed: SidSeed::DEFAULT,
            freq_reg: SidFrequencyRegister::try_from(7493).expect("frequency"),
            pw_reg: SidPulseWidthRegister::try_from(width).expect("width"),
            seq_len: SidSequenceLength::DEFAULT,
            seq_rate: SidSequenceRate::DEFAULT,
            waveform_steps: [SidWaveformMask::DEFAULT; 16],
            seq_freq_mask: SidFrequencyMask::DEFAULT,
            frequency_steps: [SidFrequencyRegister::DEFAULT; 16],
            triangle: false,
            sawtooth: false,
            pulse: true,
            noise: false,
            track_pitch: false,
            test: false,
            ring_mod: false,
            hard_sync: false,
            model: SidModel::Mos6581,
            clock: SidClock::Pal,
            quality: SidQuality::Fast,
            dc_block: true,
            level: Gain::UNITY,
            glide_time: Seconds::ZERO,
            seq_loop: false,
        },
    }
}

fn reverb(mix: f32) -> IrNodeKind {
    IrNodeKind::Reverb {
        settings: ReverbSettings {
            room_size: part(0.5),
            pre_delay: Seconds::ZERO,
            damping: part(0.5),
            width: NormalizedValue::FULL,
            mix: part(mix),
            decay: part(0.5),
            diffusion: part(0.5),
            low_cut: hz(80.0),
        },
    }
}

const REVERB: NodeId = NodeId::new(40);

/// One held A4 through the voice source and the reverb, with one value written at the start.
fn rendered(
    source: IrNodeKind,
    reverb: IrNodeKind,
    write: Option<(NodeId, ParameterId, f32)>,
) -> Vec<f32> {
    let mut builder = GraphIr::builder()
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.1).expect("sec"),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(SOURCE, source, ExecutionScope::Voice)
        .node(REVERB, reverb, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (REVERB, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (REVERB, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            perty_engine::tuning::PreparedTuning::equal_temperament().expect("12tet"),
        )
        .declaring(common::compiled_notes(1));
    if let Some((node, parameter, _)) = write {
        builder = builder.moves(node, parameter);
    }
    let ir = builder.build().expect("valid");
    let config = perty_engine::compile::RenderConfig::new(profile(64, ChannelLayout::Stereo));
    let plan = perty_engine::compile::compile(&ir, &config)
        .into_plan()
        .expect("plan");
    let mut events = vec![OfflineEvent::new(
        SampleTime::ZERO,
        CompiledPayload::NoteOn {
            slot: plan.resolve_note(ENVELOPE).expect("gate"),
            key: MidiNote::new(69).expect("A4"),
            velocity: Velocity::FULL,
        },
    )];
    if let Some((node, parameter, value)) = write {
        let slot = plan.resolve_parameter(node, parameter).expect("slot");
        let value = ParameterValue::new(value).expect("value");
        events.push(OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::SetParameter { slot, value },
        ));
    }
    render_offline(plan, FrameCount::new(FRAMES), PlanPosition::ZERO, &events).expect("render")
}

/// A value that automation writes sounds exactly as the same value set in the module.
#[test]
fn an_automated_field_is_the_field_authored_at_that_value() {
    let dry = reverb(0.0);
    let reverb_mix = common::setting(NodeKindId::Reverb, "mix");
    let detune = common::setting(NodeKindId::Oscillator, "unison_detune");
    let pulse_width = common::setting(NodeKindId::SidOscillator, "pw_reg");
    let cases = [
        (
            [(oscillator(0.0), dry), (oscillator(20.0), dry)],
            (SOURCE, detune, 20.0),
        ),
        (
            [(sid(2048), dry), (sid(819), dry)],
            (SOURCE, pulse_width, 819.0),
        ),
        (
            [(sid(2048), dry), (sid(2048), reverb(0.6))],
            (REVERB, reverb_mix, 0.6),
        ),
    ];
    for ([from, to], write) in cases {
        let moved = rendered(from.0, from.1, Some(write));
        assert_eq!(bits(&moved), bits(&rendered(to.0, to.1, None)), "{write:?}");
        assert_ne!(
            bits(&moved),
            bits(&rendered(from.0, from.1, None)),
            "{write:?}"
        );
    }
}

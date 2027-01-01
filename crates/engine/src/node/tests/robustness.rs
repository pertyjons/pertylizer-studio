//! Kernels that stay finite and smooth.
use super::*;

#[test]
fn extreme_retained_grain_gain_and_vibrato_render_finite_audio_and_history() {
    use crate::time::{QuantumOffset, QuantumTimeline};
    use kernels::{InputBuffer, MAX_INPUTS, NodeIo, NodeState, TimedControl};
    let rate = SampleRate::DVD_QUALITY;
    for kind in every_kind() {
        let (node, kernel) = match kind {
            IrNodeKind::VoiceSynth { mut settings } => {
                settings.vibrato_rate = crate::quantities::Hertz::new(1.0).unwrap();
                settings.vibrato_depth = crate::quantities::PitchCents::new(240_000.0).unwrap();
                (
                    PreparedNode::VoiceSynth {
                        settings,
                        rate,
                        glide: crate::voice::PreparedPitchGlide::SNAP,
                    },
                    kernels::VOICE_SYNTH,
                )
            }
            IrNodeKind::GranularOsc { mut settings } => {
                settings.level = crate::quantities::Gain::new(f32::MAX).unwrap();
                settings.density = crate::quantities::NormalizedValue::MAX;
                (
                    PreparedNode::GranularOsc {
                        settings,
                        rate,
                        glide: crate::voice::PreparedPitchGlide::SNAP,
                    },
                    kernels::GRANULAR_OSC,
                )
            }
            _ => continue,
        };
        let mut state = NodeState::initial(&node);
        let mut history = vec![0.0; kernels::history_frames(&node)];
        assert!(initialize_history(&node, &mut history));
        if matches!(node, PreparedNode::GranularOsc { .. }) {
            let (table, slots) =
                history.split_at_mut(crate::voice::grain_table_samples(rate.as_f32()));
            table.fill(1.0);
            for slot in slots
                .as_chunks_mut::<{ crate::voice::GRAIN_RECORD_SAMPLES }>()
                .0
            {
                *slot = [0.0, 128.0, 256.0, 1.0, 1.0, 1.0, 0.0];
            }
        }
        let trigger = [TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_TRIGGER,
            crate::quantities::ParameterValue::ONE,
        )];
        let mut heard = false;
        for block in 0..256 {
            let mut out = [0.0; 64];
            kernel.run(
                &node,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut out,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    channels: crate::quantities::ChannelLayout::Mono,
                    history: &mut history,
                    timeline: QuantumTimeline::linear(None),
                    controls: if block == 0 { &trigger } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            assert!(out.iter().all(|v| v.is_finite()));
            heard |= out.iter().any(|v| *v != 0.0);
        }
        assert!(heard && history.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn stochastic_nodes_keep_their_instance_stream_across_a_reset() {
    use crate::{
        plan::VoiceInstanceIndex,
        time::{QuantumOffset, QuantumTimeline},
        voice::VoiceNoiseSeed,
    };
    use kernels::{ControlIndex, InputBuffer, MAX_INPUTS, NodeIo, NodeState, TimedControl};
    let low = VoiceNoiseSeed::from_identity(9);
    let high = VoiceNoiseSeed::from_identity((1_u64 << 48) | 9);
    assert_ne!(low, high);
    let rate = SampleRate::CD_QUALITY;
    for kind in every_kind() {
        let (node, kernel) = match kind {
            IrNodeKind::MechanicalNoise { mut settings } => {
                settings.seed = high;
                (
                    PreparedNode::MechanicalNoise { settings, rate },
                    kernels::MECHANICAL_NOISE,
                )
            }
            IrNodeKind::DriftGenerator { mut settings } => {
                settings.seed = high;
                (
                    PreparedNode::DriftGenerator { settings, rate },
                    kernels::DRIFT_GENERATOR,
                )
            }
            _ => continue,
        };
        let original = NodeState::initial(&node);
        let mut voice = original;
        voice.initialize_noise_instance(&node, VoiceInstanceIndex::measured(1));
        assert_ne!(voice, original);
        let fresh = voice;
        let render = |state: &mut NodeState, control| {
            kernel.run(
                &node,
                state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut [0.0; 8],
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    channels: crate::quantities::ChannelLayout::Mono,
                    history: &mut [],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[TimedControl::parameter(
                        QuantumOffset::ZERO,
                        control,
                        crate::quantities::ParameterValue::ONE,
                    )],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        };
        render(&mut voice, kernels::SAMPLER_TRIGGER);
        assert_ne!(voice, fresh);
        let mut reference = fresh;
        render(&mut reference, ControlIndex::RESET);
        render(&mut voice, ControlIndex::RESET);
        assert_eq!(voice, reference);
        let mut other = original;
        render(&mut other, ControlIndex::RESET);
        assert_ne!(voice, other);
    }
}

#[test]
fn all_stateful_voice_and_insert_kernels_survive_nonfinite_and_extreme_inputs() {
    use crate::time::{QuantumOffset, QuantumTimeline};
    use kernels::{InputBuffer, MAX_INPUTS, NodeIo, NodeState, TimedControl};

    let rate = SampleRate::DVD_QUALITY;
    let ir = crate::ir::GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Output,
            crate::ir::ExecutionScope::Global,
        )
        .build()
        .expect("minimal IR");

    let mut cases: Vec<(&'static str, IrNodeKind, ChannelLayout, bool)> = Vec::new();
    for mut kind in every_kind() {
        // Force 100% wet (`mix = FULL`) on every mix-bearing kernel so recovery cannot be
        // masked by dry passthrough if stateful wet processing latches after a fault.
        let (name, layout, require_recovery) = match &mut kind {
            IrNodeKind::Filter { .. } => ("Filter", ChannelLayout::Mono, true),
            IrNodeKind::LadderFilter { .. } => ("LadderFilter", ChannelLayout::Mono, true),
            IrNodeKind::BodyResonance { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("BodyResonance", ChannelLayout::Mono, true)
            }
            IrNodeKind::FormantFilter { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("FormantFilter", ChannelLayout::Mono, true)
            }
            IrNodeKind::EnvelopeFollower { .. } => ("EnvelopeFollower", ChannelLayout::Mono, true),
            IrNodeKind::Fooglers { .. } => ("Fooglers", ChannelLayout::Mono, true),
            IrNodeKind::BeatDetector { .. } => ("BeatDetector", ChannelLayout::Mono, true),
            IrNodeKind::PitchTracker { .. } => ("PitchTracker", ChannelLayout::Mono, false),
            IrNodeKind::SpatialPanner { .. } => ("SpatialPanner", ChannelLayout::Mono, true),
            IrNodeKind::Distortion { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("Distortion", ChannelLayout::Stereo, true)
            }
            IrNodeKind::HardClipDistortion { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("HardClipDistortion", ChannelLayout::Stereo, true)
            }
            IrNodeKind::TubeDistortion { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("TubeDistortion", ChannelLayout::Stereo, true)
            }
            IrNodeKind::FoldbackDistortion { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("FoldbackDistortion", ChannelLayout::Stereo, true)
            }
            IrNodeKind::BitcrushDistortion { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("BitcrushDistortion", ChannelLayout::Stereo, true)
            }
            IrNodeKind::VariableDistortion { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("VariableDistortion", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Delay { settings, .. } => {
                settings.mix = NormalizedValue::FULL;
                ("Delay", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Reverb { settings } => {
                settings.pre_delay = Seconds::ZERO;
                settings.mix = NormalizedValue::FULL;
                ("Reverb", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Eq { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Eq", ChannelLayout::Stereo, true)
            }
            IrNodeKind::TransientShaper { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("TransientShaper", ChannelLayout::Stereo, true)
            }
            IrNodeKind::CrossoverSplitter { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("CrossoverSplitter", ChannelLayout::Stereo, true)
            }
            IrNodeKind::FrequencyShifter { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("FrequencyShifter", ChannelLayout::Stereo, true)
            }
            IrNodeKind::ModalResonator { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("ModalResonator", ChannelLayout::Stereo, true)
            }
            IrNodeKind::BbdDelay { settings } => {
                settings.time = Seconds::new(0.01).unwrap();
                settings.mix = NormalizedValue::FULL;
                ("BbdDelay", ChannelLayout::Stereo, true)
            }
            IrNodeKind::ShimmerReverb { settings } => {
                settings.pre_delay = Seconds::ZERO;
                settings.mix = NormalizedValue::FULL;
                ("ShimmerReverb", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Vocoder { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Vocoder", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Phaser { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Phaser", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Univibe { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Univibe", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Flanger { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Flanger", ChannelLayout::Stereo, true)
            }
            IrNodeKind::EnsembleChorus { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("EnsembleChorus", ChannelLayout::Stereo, true)
            }
            IrNodeKind::TiltEq { mix, .. } => {
                *mix = NormalizedValue::FULL;
                ("TiltEq", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Compressor { .. } => ("Compressor", ChannelLayout::Stereo, true),
            IrNodeKind::Convolver { settings } => {
                settings.pre_delay = crate::quantities::Milliseconds::ZERO;
                settings.mix = NormalizedValue::FULL;
                ("Convolver", ChannelLayout::Stereo, true)
            }
            IrNodeKind::SpectralBlur { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("SpectralBlur", ChannelLayout::Stereo, true)
            }
            IrNodeKind::PhaseVocoder { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("PhaseVocoder", ChannelLayout::Stereo, true)
            }
            IrNodeKind::GranularFx { settings } => {
                settings.position = NormalizedValue::ZERO;
                settings.mix = NormalizedValue::FULL;
                ("GranularFx", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Waveshaper { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Waveshaper", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Limiter { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Limiter", ChannelLayout::Stereo, true)
            }
            IrNodeKind::Chorus { settings } => {
                settings.mix = NormalizedValue::FULL;
                ("Chorus", ChannelLayout::Stereo, true)
            }
            IrNodeKind::ReverseGateReverb { settings } => {
                settings.window = crate::quantities::Milliseconds::new(100.0).unwrap();
                settings.trigger = crate::inserts::ReverseGateTrigger::Threshold;
                settings.threshold = crate::quantities::Decibels::new(-40.0).unwrap();
                settings.mix = NormalizedValue::FULL;
                ("ReverseGateReverb", ChannelLayout::Stereo, true)
            }
            _ => continue,
        };
        cases.push((name, kind, layout, require_recovery));
    }
    assert!(
        cases.len() >= 38,
        "expected all 25+ stateful voice/insert kernels plus distortion modes"
    );

    let frames = 64;
    for (name, kind, layout, require_recovery) in cases {
        let channels = layout.channels();
        let sample_len = frames * channels;
        let mut sampler_maps = Vec::new();
        let mut ctx = PrepareContext {
            base_rate: rate,
            rate,
            ir: &ir,
            samples: &[],
            plan: crate::plan::PlanId::FILL,
            tuning: None,
            sampler_maps: &mut sampler_maps,
        };
        let prepared = prepare(NodeId::new(1), kind, &mut ctx)
            .unwrap_or_else(|e| panic!("prepare {name}: {e:?}"));
        let kernel = declaration(kind)
            .unwrap_or_else(|| panic!("declaration {name}"))
            .kernel;

        for fault in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e35_f32] {
            let mut state = NodeState::initial(&prepared);
            let mut history = vec![0.0_f32; kernels::history_frames(&prepared) * channels];
            assert!(initialize_history(&prepared, &mut history));

            let mut recovered_nonzero = false;
            let blocks = if matches!(name, "ReverseGateReverb" | "ShimmerReverb") {
                100
            } else {
                48
            };
            for block in 0..blocks {
                let mut in0 = vec![0.0_f32; sample_len];
                let mut in1 = vec![0.0_f32; sample_len];
                for f in 0..frames {
                    let t = (block * frames + f) as f32 / rate.as_f32();
                    let s0 = (t * std::f32::consts::TAU * 440.0).sin() * 0.5;
                    let s1 = (t * std::f32::consts::TAU * 220.0).sin() * 0.4;
                    for ch in 0..channels {
                        in0[f * channels + ch] = s0;
                        in1[f * channels + ch] = s1;
                    }
                }
                if block == 4 {
                    for ch in 0..channels {
                        in0[7 * channels + ch] = fault;
                        in1[7 * channels + ch] = fault;
                    }
                }
                let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
                inputs[0] = InputBuffer::Patched(&in0);
                inputs[1] = InputBuffer::Patched(&in1);

                let mut out = vec![0.0_f32; sample_len];
                let mut aux0 = vec![0.0_f32; sample_len];
                let mut aux1 = vec![0.0_f32; sample_len];
                let mut aux2 = vec![0.0_f32; sample_len];
                let controls = if block == 0 {
                    vec![
                        TimedControl::parameter(
                            QuantumOffset::ZERO,
                            kernels::SAMPLER_PITCH,
                            crate::quantities::ParameterValue::new(440.0).unwrap(),
                        ),
                        TimedControl::parameter(
                            QuantumOffset::ZERO,
                            kernels::SAMPLER_TRIGGER,
                            crate::quantities::ParameterValue::ONE,
                        ),
                    ]
                } else {
                    Vec::new()
                };
                kernel.run(
                    &prepared,
                    &mut state,
                    &mut NodeIo {
                        assignments: Default::default(),
                        auxiliary: [Some(&mut aux0), Some(&mut aux1), Some(&mut aux2)],
                        out: &mut out,
                        inputs,
                        channels: layout,
                        history: &mut history,
                        timeline: QuantumTimeline::linear(None),
                        controls: &controls,
                        slots: &[],
                        samples: &[],
                        scripts: Default::default(),
                        sampler_maps: Default::default(),
                    },
                );
                assert!(
                    out.iter().all(|v| v.is_finite()),
                    "{name} produced non-finite primary output after fault={fault:?} at block {block}"
                );
                assert!(
                    aux0.iter().all(|v| v.is_finite())
                        && aux1.iter().all(|v| v.is_finite())
                        && aux2.iter().all(|v| v.is_finite()),
                    "{name} produced non-finite auxiliary output after fault={fault:?} at block {block}"
                );
                assert!(
                    history.iter().all(|v| v.is_finite()),
                    "{name} retained non-finite history after fault={fault:?} at block {block}"
                );
                if block >= 8 {
                    recovered_nonzero |=
                        out.iter().any(|v| v.abs() > 1e-6) || aux0.iter().any(|v| v.abs() > 1e-6);
                }
            }
            if require_recovery {
                assert!(
                    recovered_nonzero,
                    "{name} failed to produce finite non-zero recovery after fault={fault:?}"
                );
            }
        }
    }
}

#[test]
fn spatial_panner_snaps_all_smoothers_on_cold_start_and_reset() {
    use crate::controller::BipolarValue;
    use crate::quantities::ParameterValue;
    use crate::time::{QuantumOffset, QuantumTimeline};
    use crate::voice::SpatialPannerSettings;
    use kernels::{InputBuffer, MAX_INPUTS, NodeIo, NodeState, TimedControl};

    let rate = SampleRate::DVD_QUALITY;
    let silent_settings = SpatialPannerSettings {
        x: BipolarValue::new(1.0).unwrap(),
        y: BipolarValue::CENTER,
        z: BipolarValue::CENTER,
        diffusion: NormalizedValue::new(0.5).unwrap(),
        er_level: NormalizedValue::ZERO,
        direct_level: NormalizedValue::ZERO,
        absorption: NormalizedValue::new(0.3).unwrap(),
        air_absorption: NormalizedValue::new(0.1).unwrap(),
        distance: NormalizedValue::FULL,
    };
    let node = PreparedNode::SpatialPanner {
        settings: silent_settings,
        rate,
    };
    let mut state = NodeState::initial(&node);
    let mut history = vec![0.0_f32; kernels::history_frames(&node)];
    assert!(initialize_history(&node, &mut history));

    let mut impulse = [0.0_f32; 64];
    impulse[0] = 1.0;
    let zeros = [0.0_f32; 64];
    for block in 0..32 {
        let mut out = [0.0_f32; 64];
        let mut left = [0.0_f32; 64];
        let mut right = [0.0_f32; 64];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(if block == 0 { &impulse } else { &zeros });
        kernels::SPATIAL_PANNER.run(
            &node,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut left), Some(&mut right), None],
                out: &mut out,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut history,
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        assert!(
            out.iter().all(|&v| v == 0.0)
                && left.iter().all(|&v| v == 0.0)
                && right.iter().all(|&v| v == 0.0),
            "SpatialPanner with er_level=0 and direct_level=0 leaked audio at block {block}"
        );
    }

    let direct_settings = SpatialPannerSettings {
        er_level: NormalizedValue::ZERO,
        direct_level: NormalizedValue::FULL,
        x: BipolarValue::new(1.0).unwrap(),
        distance: NormalizedValue::FULL,
        ..silent_settings
    };
    let node_direct = PreparedNode::SpatialPanner {
        settings: direct_settings,
        rate,
    };
    let run_blocks =
        |mut st: NodeState, mut hist: Vec<f32>, reset_first: bool| -> (Vec<f32>, Vec<f32>) {
            let mut all_l = Vec::new();
            let mut all_r = Vec::new();
            for block in 0..8 {
                let mut out = [0.0_f32; 64];
                let mut right = [0.0_f32; 64];
                let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
                inputs[0] = InputBuffer::Patched(if block == 0 { &impulse } else { &zeros });
                let reset_ev = [TimedControl::parameter(
                    QuantumOffset::ZERO,
                    kernels::ControlIndex::RESET,
                    ParameterValue::ONE,
                )];
                kernels::SPATIAL_PANNER.run(
                    &node_direct,
                    &mut st,
                    &mut NodeIo {
                        assignments: Default::default(),
                        auxiliary: [Some(&mut right), None, None],
                        out: &mut out,
                        inputs,
                        channels: ChannelLayout::Mono,
                        history: &mut hist,
                        timeline: QuantumTimeline::linear(None),
                        controls: if reset_first && block == 0 {
                            &reset_ev
                        } else {
                            &[]
                        },
                        slots: &[],
                        samples: &[],
                        scripts: Default::default(),
                        sampler_maps: Default::default(),
                    },
                );
                all_l.extend_from_slice(&out);
                all_r.extend_from_slice(&right);
            }
            (all_l, all_r)
        };

    let cold_state = NodeState::initial(&node_direct);
    let mut cold_hist = vec![0.0_f32; kernels::history_frames(&node_direct)];
    assert!(initialize_history(&node_direct, &mut cold_hist));
    let (cold_l, cold_r) = run_blocks(cold_state, cold_hist, false);

    let mut warm_state = NodeState::initial(&node_direct);
    let mut warm_hist = vec![0.0_f32; kernels::history_frames(&node_direct)];
    assert!(initialize_history(&node_direct, &mut warm_hist));
    let loud = [0.7_f32; 64];
    let cv_left = [-1.0_f32; 64];
    for _ in 0..8 {
        let mut out = [0.0_f32; 64];
        let mut left = [0.0_f32; 64];
        let mut right = [0.0_f32; 64];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&loud);
        inputs[1] = InputBuffer::Patched(&cv_left);
        kernels::SPATIAL_PANNER.run(
            &node_direct,
            &mut warm_state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut left), Some(&mut right), None],
                out: &mut out,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut warm_hist,
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let (reset_l, reset_r) = run_blocks(warm_state, warm_hist, true);
    assert_eq!(cold_l, reset_l, "post-RESET left must match cold start");
    assert_eq!(cold_r, reset_r, "post-RESET right must match cold start");
    let energy_l: f32 = cold_l.iter().map(|v| v * v).sum();
    let energy_r: f32 = cold_r.iter().map(|v| v * v).sum();
    assert!(
        energy_r > energy_l * 1.5,
        "hard-right SpatialPanner must pan immediately (L={energy_l}, R={energy_r})"
    );
}

#[test]
fn voice_synth_updates_block_norm_on_mid_quantum_vowel_cv() {
    use crate::quantities::ParameterValue;
    use crate::time::{QuantumOffset, QuantumTimeline};
    use crate::voice::VoiceSynthSettings;
    use kernels::{InputBuffer, MAX_INPUTS, NodeIo, NodeState, TimedControl};

    let rate = SampleRate::DVD_QUALITY;
    let settings = VoiceSynthSettings {
        vowel: NormalizedValue::ZERO,
        formant_shift: NormalizedValue::new(0.5).unwrap(),
        open_quotient: NormalizedValue::new(0.5).unwrap(),
        tilt: NormalizedValue::new(0.5).unwrap(),
        breathiness: NormalizedValue::ZERO,
        vibrato_rate: crate::quantities::Hertz::new(5.0).unwrap(),
        vibrato_depth: crate::quantities::PitchCents::ZERO,
        unison_voices: NormalizedValue::ZERO,
        unison_detune: crate::quantities::PitchCents::ZERO,
        unison_spread: NormalizedValue::ZERO,
        level: NormalizedValue::FULL,
    };
    let node = PreparedNode::VoiceSynth {
        settings,
        rate,
        glide: crate::voice::PreparedPitchGlide::SNAP,
    };
    let trigger = [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(220.0).unwrap(),
        ),
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_TRIGGER,
            ParameterValue::ONE,
        ),
    ];

    // Single 64-frame quantum where vowel_cv steps from 0.0 -> 1.0 at frame 32.
    let mut state_a = NodeState::initial(&node);
    let mut hist_a = vec![0.0_f32; kernels::history_frames(&node)];
    assert!(initialize_history(&node, &mut hist_a));
    let mut cv_step = [0.0_f32; 64];
    cv_step[32..].fill(1.0);
    let mut out_a = [0.0_f32; 64];
    let mut inputs_a = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs_a[1] = InputBuffer::Patched(&cv_step);
    kernels::VOICE_SYNTH.run(
        &node,
        &mut state_a,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out_a,
            inputs: inputs_a,
            channels: ChannelLayout::Mono,
            history: &mut hist_a,
            timeline: QuantumTimeline::linear(None),
            controls: &trigger,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );

    // Split one frame AFTER the CV transition (0..33 and 33..64): at frame 32 block 0
    // updates `state.vowel` to 0.5, so block 1 enters `block_start` with `state.vowel == 0.5`
    // and computes the exact target `block_norm`. On the old implementation (which left
    // `block_norm` stale after frame 32 in the unsplit quantum), frames 33..64 diverge.
    let mut state_b = NodeState::initial(&node);
    let mut hist_b = vec![0.0_f32; kernels::history_frames(&node)];
    assert!(initialize_history(&node, &mut hist_b));
    let mut out_b0 = [0.0_f32; 33];
    let mut out_b1 = [0.0_f32; 31];
    let mut inputs_b0 = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs_b0[1] = InputBuffer::Patched(&cv_step[..33]);
    kernels::VOICE_SYNTH.run(
        &node,
        &mut state_b,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out_b0,
            inputs: inputs_b0,
            channels: ChannelLayout::Mono,
            history: &mut hist_b,
            timeline: QuantumTimeline::linear(None),
            controls: &trigger,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    let mut inputs_b1 = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs_b1[1] = InputBuffer::Patched(&cv_step[33..]);
    kernels::VOICE_SYNTH.run(
        &node,
        &mut state_b,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out_b1,
            inputs: inputs_b1,
            channels: ChannelLayout::Mono,
            history: &mut hist_b,
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );

    assert!(out_a[33..].iter().any(|v| v.abs() > 1e-4));
    assert_eq!(
        &out_a[33..],
        &out_b1[..],
        "VoiceSynth mid-quantum vowel_cv must update block_norm immediately"
    );
}

#[test]
fn voice_amplifier_kernel_reads_in_place_cv_with_stereo_inlets() {
    let prepared = PreparedNode::VoiceAmplifier {
        settings: crate::voice::VoiceAmplifierSettings {
            level: crate::quantities::Gain::UNITY,
            pan: crate::controller::BipolarValue::ZERO,
        },
        gains: (1.0, 1.0),
        cv_bipolar: false,
    };
    let mut state = kernels::NodeState::initial(&prepared);
    let in_l = [0.8_f32; 4];
    let in_r = [0.2_f32; 4];
    // Preload `out` with CV = 0.5 and pass `InputBuffer::InPlace` on `AMPLIFIER_CONTROL`
    // to prove the kernel reads CV before overwriting `out` with `(l + r) * 0.5`.
    let mut out = [0.5_f32; 4];
    let mut out_l = [0.0_f32; 4];
    let mut out_r = [0.0_f32; 4];
    let mut hist = [];
    let mut inputs = [kernels::InputBuffer::Unpatched; kernels::MAX_INPUTS];
    inputs[usize::from(AMPLIFIER_CONTROL.as_raw())] = kernels::InputBuffer::InPlace;
    inputs[usize::from(AMPLIFIER_IN_L.as_raw())] = kernels::InputBuffer::Patched(&in_l);
    inputs[usize::from(AMPLIFIER_IN_R.as_raw())] = kernels::InputBuffer::Patched(&in_r);
    let mut io = kernels::NodeIo {
        assignments: Default::default(),
        auxiliary: [Some(&mut out_l), Some(&mut out_r), None],
        out: &mut out,
        inputs,
        channels: ChannelLayout::Mono,
        history: &mut hist,
        timeline: crate::time::QuantumTimeline::linear(None),
        controls: &[],
        slots: &[],
        samples: &[],
        scripts: Default::default(),
        sampler_maps: Default::default(),
    };
    kernels::voice_amplifier(&prepared, &mut state, &mut io);
    for frame in 0..4 {
        assert!((out_l[frame] - 0.4).abs() < 1e-6);
        assert!((out_r[frame] - 0.1).abs() < 1e-6);
        assert!((out[frame] - 0.25).abs() < 1e-6);
    }
}

#[test]
fn a_taken_amplifier_starts_at_the_level_of_its_new_note() {
    let prepared = |level| PreparedNode::VoiceAmplifier {
        settings: crate::voice::VoiceAmplifierSettings {
            level: crate::quantities::Gain::new(level).unwrap(),
            pan: crate::controller::BipolarValue::ZERO,
        },
        gains: (1.0, 1.0),
        cv_bipolar: false,
    };
    let play = |controls: &[kernels::TimedControl]| {
        let mut state = kernels::NodeState::initial(&prepared(0.25));
        let source = [1.0_f32; 64];
        let mut out = [0.0_f32; 64];
        for level in [0.25, 1.0] {
            let mut inputs = [kernels::InputBuffer::Unpatched; kernels::MAX_INPUTS];
            inputs[0] = kernels::InputBuffer::Patched(&source);
            let mut io = kernels::NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut out,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut [],
                timeline: crate::time::QuantumTimeline::linear(None),
                controls: if level == 1.0 { controls } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            };
            kernels::voice_amplifier(&prepared(level), &mut state, &mut io);
        }
        out
    };
    let reset = kernels::TimedControl::parameter(
        crate::time::QuantumOffset::new(10).unwrap(),
        ControlIndex::RESET,
        crate::quantities::ParameterValue::ZERO,
    );
    let (moved, taken) = (play(&[]), play(&[reset]));
    assert!(moved[10] < 0.5, "{}", moved[10]);
    assert_eq!(moved[63], 1.0);
    assert_eq!(moved[..10], taken[..10]);
    assert!(taken[10..].iter().all(|sample| *sample == 1.0));
}

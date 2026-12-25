//! Lowers effect nodes.
use super::*;

pub(super) fn parameter<T, E>(
    node: NodeId,
    field: &'static str,
    value: std::result::Result<T, E>,
) -> Result<T> {
    value.map_err(|_| unsupported(node, field))
}

fn map_waveshaper_curve(
    value: perty_project::choices::WaveshaperCurve,
) -> perty_engine::inserts::WaveshaperCurve {
    match value {
        perty_project::choices::WaveshaperCurve::SoftClip => {
            perty_engine::inserts::WaveshaperCurve::SoftClip
        }
        perty_project::choices::WaveshaperCurve::Asymmetric => {
            perty_engine::inserts::WaveshaperCurve::Asymmetric
        }
        perty_project::choices::WaveshaperCurve::Fold => {
            perty_engine::inserts::WaveshaperCurve::Fold
        }
        perty_project::choices::WaveshaperCurve::Chebyshev => {
            perty_engine::inserts::WaveshaperCurve::Chebyshev
        }
        perty_project::choices::WaveshaperCurve::SineFold => {
            perty_engine::inserts::WaveshaperCurve::SineFold
        }
        perty_project::choices::WaveshaperCurve::Quantize => {
            perty_engine::inserts::WaveshaperCurve::Quantize
        }
    }
}

fn map_reverse_gate_mode(
    value: perty_project::choices::ReverseGateMode,
) -> perty_engine::inserts::ReverseGateMode {
    match value {
        perty_project::choices::ReverseGateMode::Reverse => {
            perty_engine::inserts::ReverseGateMode::Reverse
        }
        perty_project::choices::ReverseGateMode::Gate => {
            perty_engine::inserts::ReverseGateMode::Gate
        }
        perty_project::choices::ReverseGateMode::Stutter => {
            perty_engine::inserts::ReverseGateMode::Stutter
        }
    }
}

fn map_reverse_gate_trigger(
    value: perty_project::choices::ReverseGateTrigger,
) -> perty_engine::inserts::ReverseGateTrigger {
    match value {
        perty_project::choices::ReverseGateTrigger::Periodic => {
            perty_engine::inserts::ReverseGateTrigger::Periodic
        }
        perty_project::choices::ReverseGateTrigger::Threshold => {
            perty_engine::inserts::ReverseGateTrigger::Threshold
        }
    }
}

fn map_impulse_response(
    value: perty_project::choices::ImpulseResponse,
) -> perty_engine::inserts::ImpulseResponse {
    match value {
        perty_project::choices::ImpulseResponse::Plate => {
            perty_engine::inserts::ImpulseResponse::Plate
        }
        perty_project::choices::ImpulseResponse::Room => {
            perty_engine::inserts::ImpulseResponse::Room
        }
        perty_project::choices::ImpulseResponse::Spring => {
            perty_engine::inserts::ImpulseResponse::Spring
        }
        perty_project::choices::ImpulseResponse::Hall => {
            perty_engine::inserts::ImpulseResponse::Hall
        }
    }
}

fn map_fft_size(
    value: perty_project::choices::FftSizeOption,
) -> perty_engine::inserts::FftSizeOption {
    match value {
        perty_project::choices::FftSizeOption::Fft512 => {
            perty_engine::inserts::FftSizeOption::Fft512
        }
        perty_project::choices::FftSizeOption::Fft1024 => {
            perty_engine::inserts::FftSizeOption::Fft1024
        }
        perty_project::choices::FftSizeOption::Fft2048 => {
            perty_engine::inserts::FftSizeOption::Fft2048
        }
        perty_project::choices::FftSizeOption::Fft4096 => {
            perty_engine::inserts::FftSizeOption::Fft4096
        }
    }
}

pub(in super::super) fn kind(
    node: &perty_project::graph::GraphNode,
) -> Result<(IrNodeKind, Option<&'static str>)> {
    Ok(match &node.definition {
        NodeDefinition::Waveshaper(fx) => (
            IrNodeKind::Waveshaper {
                settings: perty_engine::inserts::WaveshaperSettings {
                    curve: map_waveshaper_curve(fx.curve),
                    drive: unit(fx.drive.as_normalized().as_f32())?,
                    bias: parameter(
                        node.id,
                        "bias",
                        perty_engine::controller::BipolarValue::new(fx.bias.as_bipolar().as_f32()),
                    )?,
                    symmetry: parameter(
                        node.id,
                        "symmetry",
                        perty_engine::controller::BipolarValue::new(
                            fx.symmetry.as_bipolar().as_f32(),
                        ),
                    )?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                },
            },
            None,
        ),
        NodeDefinition::Phaser(fx) => (
            IrNodeKind::Phaser {
                settings: perty_engine::inserts::PhaserSettings {
                    rate: hz(fx.rate.as_hertz())?,
                    depth: unit(fx.depth.as_normalized().as_f32())?,
                    feedback: parameter(
                        node.id,
                        "feedback",
                        perty_engine::controller::BipolarValue::new(
                            fx.feedback.as_bipolar().as_f32(),
                        ),
                    )?,
                    center_freq: hz(fx.center_freq.as_hertz())?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                },
            },
            None,
        ),
        NodeDefinition::Univibe(fx) => (
            IrNodeKind::Univibe {
                settings: perty_engine::inserts::UnivibeSettings {
                    rate: hz(fx.rate.as_hertz())?,
                    depth: unit(fx.depth.as_normalized().as_f32())?,
                    feedback: unit(fx.feedback.as_normalized().as_f32())?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                },
            },
            None,
        ),
        NodeDefinition::Flanger(fx) => (
            IrNodeKind::Flanger {
                settings: perty_engine::inserts::FlangerSettings {
                    rate: hz(fx.rate.as_hertz())?,
                    depth: unit(fx.depth.as_normalized().as_f32())?,
                    feedback: parameter(
                        node.id,
                        "feedback",
                        perty_engine::controller::BipolarValue::new(
                            fx.feedback.as_bipolar().as_f32(),
                        ),
                    )?,
                    delay: ms(fx.delay.as_milliseconds())?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                },
            },
            None,
        ),
        NodeDefinition::EnsembleChorus(fx) => (
            IrNodeKind::EnsembleChorus {
                settings: perty_engine::inserts::EnsembleChorusSettings {
                    rate: hz(fx.rate.as_hertz())?,
                    depth: ms(fx.depth.as_milliseconds())?,
                    base_delay: ms(fx.base_delay.as_milliseconds())?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                    tone: unit(fx.tone.as_normalized().as_f32())?,
                    noise: unit(fx.noise.as_normalized().as_f32())?,
                    stereo_width: unit(fx.stereo_width.as_normalized().as_f32())?,
                    voices: perty_engine::inserts::NodeVoiceCount::new(fx.voices.as_u8()),
                },
            },
            None,
        ),
        NodeDefinition::TransientShaper(fx) => (
            IrNodeKind::TransientShaper {
                settings: perty_engine::inserts::TransientShaperSettings {
                    attack: db(fx.attack.as_decibels())?,
                    sustain: db(fx.sustain.as_decibels())?,
                    sensitivity: norm(fx.sensitivity.as_normalized())?,
                    window: ms(fx.window.as_milliseconds())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::CrossoverSplitter(fx) => (
            IrNodeKind::CrossoverSplitter {
                settings: perty_engine::inserts::CrossoverSplitterSettings {
                    frequency: hz(fx.frequency.as_hertz())?,
                    low_gain: norm(fx.low_gain.as_normalized())?,
                    high_gain: norm(fx.high_gain.as_normalized())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::FrequencyShifter(fx) => (
            IrNodeKind::FrequencyShifter {
                settings: perty_engine::inserts::FrequencyShifterSettings {
                    shift: hz(fx.shift.as_hertz())?,
                    mix: norm(fx.mix.as_normalized())?,
                    mode: norm(fx.mode.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::ModalResonator(fx) => (
            IrNodeKind::ModalResonator {
                settings: perty_engine::inserts::ModalResonatorSettings {
                    base_note: midi_note(fx.base_note.as_u8())?,
                    spread: norm(fx.spread.as_normalized())?,
                    modes: perty_engine::inserts::NodeVoiceCount::new(fx.modes.as_u8()),
                    decay: norm(fx.decay.as_normalized())?,
                    brightness: norm(fx.brightness.as_normalized())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::BbdDelay(fx) => (
            IrNodeKind::BbdDelay {
                settings: perty_engine::inserts::BbdDelaySettings {
                    time: sec(fx.time.as_seconds())?,
                    feedback: norm(fx.feedback.as_normalized())?,
                    tone: norm(fx.tone.as_normalized())?,
                    wow_flutter: norm(fx.wow_flutter.as_normalized())?,
                    clock_noise: norm(fx.clock_noise.as_normalized())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::Reverb(fx) => (
            IrNodeKind::Reverb {
                settings: perty_engine::inserts::ReverbSettings {
                    room_size: norm(fx.room_size.as_normalized())?,
                    pre_delay: sec(fx.pre_delay.as_seconds())?,
                    damping: norm(fx.damping.as_normalized())?,
                    width: norm(fx.width.as_normalized())?,
                    mix: norm(fx.mix.as_normalized())?,
                    decay: norm(fx.decay.as_normalized())?,
                    diffusion: norm(fx.diffusion.as_normalized())?,
                    low_cut: hz(fx.low_cut.as_hertz())?,
                },
            },
            None,
        ),
        NodeDefinition::Chorus(fx) => (
            IrNodeKind::Chorus {
                settings: perty_engine::inserts::ChorusSettings {
                    rate: hz(fx.rate.as_hertz())?,
                    depth: norm(fx.depth.as_normalized())?,
                    mix: norm(fx.mix.as_normalized())?,
                    voices: perty_engine::inserts::NodeVoiceCount::new(parameter(
                        node.id,
                        "voices",
                        u8::try_from(fx.voices.as_u32()),
                    )?),
                },
            },
            None,
        ),
        NodeDefinition::Eq(fx) => (
            IrNodeKind::Eq {
                settings: perty_engine::inserts::EqSettings {
                    low_frequency: hz(fx.low_frequency.as_hertz())?,
                    low_gain: db(fx.low_gain.as_decibels())?,
                    mid_frequency: hz(fx.mid_frequency.as_hertz())?,
                    mid_gain: db(fx.mid_gain.as_decibels())?,
                    mid_q: parameter(
                        node.id,
                        "mid_q",
                        perty_engine::quantities::Resonance::new(fx.mid_q.as_f32()),
                    )?,
                    high_frequency: hz(fx.high_frequency.as_hertz())?,
                    high_gain: db(fx.high_gain.as_decibels())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::Limiter(fx) => (
            IrNodeKind::Limiter {
                settings: perty_engine::inserts::LimiterSettings {
                    ceiling: db(fx.ceiling.as_decibels())?,
                    look_ahead: ms(fx.look_ahead.as_milliseconds())?,
                    release: ms(fx.release.as_milliseconds())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::ReverseGateReverb(fx) => (
            IrNodeKind::ReverseGateReverb {
                settings: perty_engine::inserts::ReverseGateReverbSettings {
                    window: ms(fx.window.as_milliseconds())?,
                    mode: map_reverse_gate_mode(fx.mode),
                    trigger: map_reverse_gate_trigger(fx.trigger),
                    threshold: db(fx.threshold.as_decibels())?,
                    gate_time: ms(fx.gate_time.as_milliseconds())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::GranularFx(fx) => (
            IrNodeKind::GranularFx {
                settings: perty_engine::inserts::GranularFxSettings {
                    buffer: sec(fx.buffer.as_seconds())?,
                    grain_size: ms(fx.grain_size.as_milliseconds())?,
                    density: norm(fx.density.as_normalized())?,
                    position: norm(fx.position.as_normalized())?,
                    pos_spread: norm(fx.pos_spread.as_normalized())?,
                    pitch_spread: norm(fx.pitch_spread.as_normalized())?,
                    pan_spread: norm(fx.pan_spread.as_normalized())?,
                    freeze: fx.freeze,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::ShimmerReverb(fx) => (
            IrNodeKind::ShimmerReverb {
                settings: perty_engine::inserts::ShimmerReverbSettings {
                    room_size: norm(fx.room_size.as_normalized())?,
                    decay: norm(fx.decay.as_normalized())?,
                    damping: norm(fx.damping.as_normalized())?,
                    pre_delay: sec(fx.pre_delay.as_seconds())?,
                    pitch: semi(fx.pitch.as_semitones())?,
                    shimmer: norm(fx.shimmer.as_normalized())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::Convolver(fx) => (
            IrNodeKind::Convolver {
                settings: perty_engine::inserts::ConvolverSettings {
                    ir_type: map_impulse_response(fx.ir_type),
                    mix: norm(fx.mix.as_normalized())?,
                    pre_delay: ms(fx.pre_delay.as_milliseconds())?,
                    decay: parameter(
                        node.id,
                        "decay",
                        perty_engine::inserts::ConvolverDecay::new(fx.decay.as_f32()),
                    )?,
                    brightness: norm(fx.brightness.as_normalized())?,
                    dynamic: norm(fx.dynamic.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::PhaseVocoder(fx) => (
            IrNodeKind::PhaseVocoder {
                settings: perty_engine::inserts::PhaseVocoderSettings {
                    fft_size: map_fft_size(fx.fft_size),
                    mix: norm(fx.mix.as_normalized())?,
                    freeze: fx.freeze,
                    pitch_shift: semi(fx.pitch_shift.as_semitones())?,
                },
            },
            None,
        ),
        NodeDefinition::SpectralBlur(fx) => (
            IrNodeKind::SpectralBlur {
                settings: perty_engine::inserts::SpectralBlurSettings {
                    fft_size: map_fft_size(fx.fft_size),
                    mix: norm(fx.mix.as_normalized())?,
                    freeze: fx.freeze,
                    blur_time: norm(fx.blur_time.as_normalized())?,
                    blur_freq: norm(fx.blur_freq.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::Vocoder(fx) => (
            IrNodeKind::Vocoder {
                settings: perty_engine::inserts::VocoderSettings {
                    order: norm(fx.order.as_normalized())?,
                    window_size: ms(fx.window_size.as_milliseconds())?,
                    mix: norm(fx.mix.as_normalized())?,
                },
            },
            None,
        ),
        NodeDefinition::MidSide(fx) => (
            IrNodeKind::MidSide {
                width: unit(fx.width.as_normalized().as_f32())?,
                mid_gain: parameter(
                    node.id,
                    "mid_gain",
                    perty_engine::quantities::Gain::new(
                        10.0_f32.powf(fx.mid_gain.as_decibels().as_f32() / 20.0),
                    ),
                )?,
                side_gain: parameter(
                    node.id,
                    "side_gain",
                    perty_engine::quantities::Gain::new(
                        10.0_f32.powf(fx.side_gain.as_decibels().as_f32() / 20.0),
                    ),
                )?,
                rotation: parameter(
                    node.id,
                    "rotation",
                    perty_engine::controller::BipolarValue::new(fx.rotation.as_bipolar().as_f32()),
                )?,
                mix: unit(fx.mix.as_normalized().as_f32())?,
            },
            None,
        ),
        NodeDefinition::TiltEq(fx) => (
            IrNodeKind::TiltEq {
                tilt: parameter(
                    node.id,
                    "tilt",
                    perty_engine::controller::BipolarValue::new(fx.tilt.as_bipolar().as_f32()),
                )?,
                center: parameter(
                    node.id,
                    "center_freq",
                    CutoffFrequency::new(fx.center_freq.as_hertz().as_f32()),
                )?,
                mix: unit(fx.mix.as_normalized().as_f32())?,
            },
            None,
        ),
        NodeDefinition::Distortion(fx) => {
            let drive = unit(fx.drive.as_normalized().as_f32())?;
            let tone = unit(fx.tone.as_normalized().as_f32())?;
            let mix = unit(fx.mix.as_normalized().as_f32())?;
            use perty_project::choices::DistortionMode;
            let kind = match fx.mode {
                DistortionMode::SoftClip => IrNodeKind::Distortion { drive, tone, mix },
                DistortionMode::HardClip => IrNodeKind::HardClipDistortion { drive, tone, mix },
                DistortionMode::Tube => IrNodeKind::TubeDistortion { drive, tone, mix },
                DistortionMode::Foldback => IrNodeKind::FoldbackDistortion { drive, tone, mix },
                DistortionMode::VariableClip => IrNodeKind::VariableDistortion { drive, tone, mix },
                DistortionMode::Bitcrush => IrNodeKind::BitcrushDistortion {
                    drive,
                    tone,
                    mix,
                    bit_depth: parameter(
                        node.id,
                        "bit_depth",
                        perty_engine::quantities::BitDepth::new(fx.bit_depth.as_f32()),
                    )?,
                },
            };
            let dormant = if fx.mode == DistortionMode::Bitcrush {
                None
            } else {
                Some("bit_depth")
            };
            (kind, dormant)
        }
        NodeDefinition::Delay(fx) => {
            let mode = match fx.mode {
                perty_project::choices::DelayMode::Mono => perty_engine::inserts::DelayMode::Mono,
                perty_project::choices::DelayMode::Stereo => {
                    perty_engine::inserts::DelayMode::Stereo
                }
                perty_project::choices::DelayMode::PingPong => {
                    perty_engine::inserts::DelayMode::PingPong
                }
            };
            (
                IrNodeKind::Delay {
                    mode,
                    sync_division: fx
                        .tempo_sync
                        .then(|| {
                            parameter(
                                node.id,
                                "sync_division",
                                perty_engine::quantities::BeatDivision::new(
                                    fx.sync_division.as_f32(),
                                ),
                            )
                        })
                        .transpose()?,
                    time_left: parameter(
                        node.id,
                        "time_left",
                        DelayTime::new(fx.time_left.as_seconds().as_f32()),
                    )?,
                    time_right: parameter(
                        node.id,
                        "time_right",
                        DelayTime::new(fx.time_right.as_seconds().as_f32()),
                    )?,
                    feedback: parameter(
                        node.id,
                        "feedback",
                        DelayFeedback::new(fx.feedback.as_normalized().as_f32()),
                    )?,
                    mix: unit(fx.mix.as_normalized().as_f32())?,
                    tone: unit(fx.high_cut_position.as_normalized().as_f32())?,
                },
                (!fx.tempo_sync).then_some("sync_division"),
            )
        }
        NodeDefinition::Compressor(fx) => {
            let cutoff = fx.sidechain_filter.as_hertz().as_f32();
            let (detector, dormant) = if fx.sidechain_enabled {
                (
                    CompressorDetector::External {
                        cutoff: parameter(
                            node.id,
                            "sidechain_filter",
                            CutoffFrequency::new(cutoff),
                        )?,
                    },
                    None,
                )
            } else {
                (CompressorDetector::Internal, Some("sidechain_filter"))
            };
            let settings = parameter(
                node.id,
                "compressor settings",
                CompressorSettings::new(
                    db(fx.threshold.as_decibels())?,
                    ratio(fx.ratio.as_ratio())?,
                    ms(fx.attack.as_milliseconds())?,
                    ms(fx.release.as_milliseconds())?,
                    db(fx.makeup.as_decibels())?,
                    unit(fx.mix.as_normalized().as_f32())?,
                    detector,
                ),
            )?;
            (IrNodeKind::Compressor { settings }, dormant)
        }
        NodeDefinition::Oscilloscope(_)
        | NodeDefinition::SpectrumAnalyzer(_)
        | NodeDefinition::LevelMeter(_) => (IrNodeKind::StereoMonitor, None),
        _ => return Err(unsupported(node.id, "effect node kind")),
    })
}

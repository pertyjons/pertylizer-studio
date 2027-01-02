//! Lowers effect nodes.
use super::*;
use perty_core::effects::DistortionMode;

pub(super) fn parameter<T, E>(
    node: NodeId,
    field: &'static str,
    value: std::result::Result<T, E>,
) -> Result<T> {
    value.map_err(|_| unsupported(node, field))
}

pub(in super::super) fn kind(
    node: &perty_project::graph::GraphNode,
    bank: &mut SamplerResourceBank,
    host: HostProfile,
) -> Result<(IrNodeKind, Option<&'static str>)> {
    Ok(match &node.definition {
        NodeDefinition::Waveshaper(fx) => (
            IrNodeKind::Waveshaper {
                settings: perty_engine::inserts::WaveshaperSettings {
                    curve: fx.curve,
                    drive: fx.drive.as_normalized(),
                    bias: fx.bias.as_bipolar(),
                    symmetry: fx.symmetry.as_bipolar(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Phaser(fx) => (
            IrNodeKind::Phaser {
                settings: perty_engine::inserts::PhaserSettings {
                    rate: fx.rate.as_hertz(),
                    depth: fx.depth.as_normalized(),
                    feedback: fx.feedback.as_bipolar(),
                    center_freq: fx.center_freq.as_hertz(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Univibe(fx) => (
            IrNodeKind::Univibe {
                settings: perty_engine::inserts::UnivibeSettings {
                    rate: fx.rate.as_hertz(),
                    depth: fx.depth.as_normalized(),
                    feedback: fx.feedback.as_normalized(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Flanger(fx) => (
            IrNodeKind::Flanger {
                settings: perty_engine::inserts::FlangerSettings {
                    rate: fx.rate.as_hertz(),
                    depth: fx.depth.as_normalized(),
                    feedback: fx.feedback.as_bipolar(),
                    delay: fx.delay.as_milliseconds(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::EnsembleChorus(fx) => (
            IrNodeKind::EnsembleChorus {
                settings: perty_engine::inserts::EnsembleChorusSettings {
                    rate: fx.rate.as_hertz(),
                    depth: fx.depth.as_milliseconds(),
                    base_delay: fx.base_delay.as_milliseconds(),
                    mix: fx.mix.as_normalized(),
                    tone: fx.tone.as_normalized(),
                    noise: fx.noise.as_normalized(),
                    stereo_width: fx.stereo_width.as_normalized(),
                    voices: perty_engine::inserts::NodeVoiceCount::new(fx.voices.as_u8()),
                },
            },
            None,
        ),
        NodeDefinition::TransientShaper(fx) => (
            IrNodeKind::TransientShaper {
                settings: perty_engine::inserts::TransientShaperSettings {
                    attack: fx.attack.as_decibels(),
                    sustain: fx.sustain.as_decibels(),
                    sensitivity: fx.sensitivity.as_normalized(),
                    window: fx.window.as_milliseconds(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::CrossoverSplitter(fx) => (
            IrNodeKind::CrossoverSplitter {
                settings: perty_engine::inserts::CrossoverSplitterSettings {
                    frequency: fx.frequency.as_hertz(),
                    low_gain: fx.low_gain.as_normalized(),
                    high_gain: fx.high_gain.as_normalized(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::FrequencyShifter(fx) => (
            IrNodeKind::FrequencyShifter {
                settings: perty_engine::inserts::FrequencyShifterSettings {
                    shift: checked(perty_engine::quantities::FrequencyOffset::new(
                        fx.shift.as_hertz().as_f32(),
                    ))?,
                    mix: fx.mix.as_normalized(),
                    mode: fx.mode,
                },
            },
            None,
        ),
        NodeDefinition::ModalResonator(fx) => (
            IrNodeKind::ModalResonator {
                settings: perty_engine::inserts::ModalResonatorSettings {
                    base_note: midi_note(fx.base_note.as_u8())?,
                    spread: fx.spread.as_normalized(),
                    modes: perty_engine::inserts::NodeVoiceCount::new(fx.modes.as_u8()),
                    decay: fx.decay.as_normalized(),
                    brightness: fx.brightness.as_normalized(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::BbdDelay(fx) => (
            IrNodeKind::BbdDelay {
                settings: perty_engine::inserts::BbdDelaySettings {
                    time: fx.time.as_seconds(),
                    feedback: fx.feedback.as_normalized(),
                    tone: fx.tone.as_normalized(),
                    wow_flutter: fx.wow_flutter.as_normalized(),
                    clock_noise: fx.clock_noise.as_normalized(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Reverb(fx) => (
            IrNodeKind::Reverb {
                settings: perty_engine::inserts::ReverbSettings {
                    room_size: fx.room_size.as_normalized(),
                    pre_delay: fx.pre_delay.as_seconds(),
                    damping: fx.damping.as_normalized(),
                    width: fx.width.as_normalized(),
                    mix: fx.mix.as_normalized(),
                    decay: fx.decay.as_normalized(),
                    diffusion: fx.diffusion.as_normalized(),
                    low_cut: fx.low_cut.as_hertz(),
                },
            },
            None,
        ),
        NodeDefinition::Chorus(fx) => (
            IrNodeKind::Chorus {
                settings: perty_engine::inserts::ChorusSettings {
                    rate: fx.rate.as_hertz(),
                    depth: fx.depth.as_normalized(),
                    mix: fx.mix.as_normalized(),
                    voices: perty_engine::inserts::NodeVoiceCount::new(parameter(
                        node.id,
                        "voices",
                        u8::try_from(fx.voices.as_u32()),
                    )?),
                },
            },
            None,
        ),
        NodeDefinition::Eq(fx) => {
            let mut bands = perty_engine::inserts::EqSettings::default().bands;
            for (dst, src) in bands.iter_mut().zip(&fx.bands) {
                *dst = perty_engine::inserts::EqBandSettings {
                    enabled: src.enabled,
                    shape: src.shape,
                    frequency: src.frequency.as_hertz(),
                    gain: src.gain.as_decibels(),
                    q: parameter(
                        node.id,
                        "q",
                        perty_engine::quantities::Resonance::new(src.q.as_f32()),
                    )?,
                };
            }
            (
                IrNodeKind::Eq {
                    settings: perty_engine::inserts::EqSettings {
                        bands,
                        output_trim: fx.output_trim.as_decibels(),
                    },
                },
                None,
            )
        }
        NodeDefinition::Limiter(fx) => (
            IrNodeKind::Limiter {
                settings: perty_engine::inserts::LimiterSettings {
                    ceiling: fx.ceiling.as_decibels(),
                    look_ahead: fx.look_ahead.as_milliseconds(),
                    release: fx.release.as_milliseconds(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::ReverseGateReverb(fx) => (
            IrNodeKind::ReverseGateReverb {
                settings: perty_engine::inserts::ReverseGateReverbSettings {
                    window: fx.window.as_milliseconds(),
                    mode: fx.mode,
                    trigger: fx.trigger,
                    threshold: fx.threshold.as_decibels(),
                    gate_time: fx.gate_time.as_milliseconds(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::GranularFx(fx) => (
            IrNodeKind::GranularFx {
                settings: perty_engine::inserts::GranularFxSettings {
                    buffer: fx.buffer.as_seconds(),
                    grain_size: fx.grain_size.as_milliseconds(),
                    density: fx.density.as_normalized(),
                    position: fx.position.as_normalized(),
                    pos_spread: fx.pos_spread.as_normalized(),
                    pitch_spread: fx.pitch_spread.as_normalized(),
                    pan_spread: fx.pan_spread.as_normalized(),
                    freeze: fx.freeze,
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::ShimmerReverb(fx) => (
            IrNodeKind::ShimmerReverb {
                settings: perty_engine::inserts::ShimmerReverbSettings {
                    room_size: fx.room_size.as_normalized(),
                    decay: fx.decay.as_normalized(),
                    damping: fx.damping.as_normalized(),
                    pre_delay: fx.pre_delay.as_seconds(),
                    pitch: fx.pitch.as_semitones(),
                    shimmer: fx.shimmer.as_normalized(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Convolver(fx) => {
            let source = match fx.source {
                perty_project::native::IrSource::Generated(ir_type) => {
                    perty_engine::inserts::ConvolverSource::Generated(ir_type)
                }
                perty_project::native::IrSource::Sample {
                    sample,
                    region,
                    normalize,
                } => {
                    let (sample_ref, channels, frames) = bank
                        .prepare_sample(sample, region, host, true)
                        .map_err(|source| Fault::Sampler {
                            node: node.id,
                            source,
                        })?;
                    perty_engine::inserts::ConvolverSource::Sample {
                        sample: sample_ref,
                        frames,
                        channels,
                        normalize,
                    }
                }
            };
            let dormant = (matches!(fx.source, perty_project::native::IrSource::Sample { .. })
                && fx.dynamic.as_normalized().as_f32() > 0.0)
                .then_some("dynamic");
            (
                IrNodeKind::Convolver {
                    settings: perty_engine::inserts::ConvolverSettings {
                        source,
                        mix: fx.mix.as_normalized(),
                        pre_delay: fx.pre_delay.as_milliseconds(),
                        decay: parameter(
                            node.id,
                            "decay",
                            perty_engine::inserts::ConvolverDecay::new(fx.decay.as_f32()),
                        )?,
                        brightness: fx.brightness.as_normalized(),
                        dynamic: fx.dynamic.as_normalized(),
                    },
                },
                dormant,
            )
        }
        NodeDefinition::PhaseVocoder(fx) => (
            IrNodeKind::PhaseVocoder {
                settings: perty_engine::inserts::PhaseVocoderSettings {
                    fft_size: fx.fft_size,
                    mix: fx.mix.as_normalized(),
                    freeze: fx.freeze,
                    pitch_shift: fx.pitch_shift.as_semitones(),
                },
            },
            None,
        ),
        NodeDefinition::SpectralBlur(fx) => (
            IrNodeKind::SpectralBlur {
                settings: perty_engine::inserts::SpectralBlurSettings {
                    fft_size: fx.fft_size,
                    mix: fx.mix.as_normalized(),
                    freeze: fx.freeze,
                    blur_time: fx.blur_time.as_normalized(),
                    blur_freq: fx.blur_freq.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Vocoder(fx) => (
            IrNodeKind::Vocoder {
                settings: perty_engine::inserts::VocoderSettings {
                    order: perty_engine::voice::StepCount::new(fx.order.as_u8()),
                    window_size: fx.window_size.as_milliseconds(),
                    mix: fx.mix.as_normalized(),
                    sidechain_enabled: matches!(
                        fx.detector_source,
                        perty_project::document::DetectorSource::External(_)
                    ),
                },
            },
            None,
        ),
        NodeDefinition::MidSide(fx) => (
            IrNodeKind::MidSide {
                settings: perty_engine::inserts::MidSideSettings {
                    width: fx.width.as_normalized(),
                    mid_gain: fx.mid_gain.as_decibels(),
                    side_gain: fx.side_gain.as_decibels(),
                    rotation: fx.rotation.as_bipolar(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::TiltEq(fx) => (
            IrNodeKind::TiltEq {
                settings: perty_engine::inserts::TiltEqSettings {
                    tilt: fx.tilt.as_bipolar(),
                    center_freq: fx.center_freq.as_hertz(),
                    mix: fx.mix.as_normalized(),
                },
            },
            None,
        ),
        NodeDefinition::Distortion(fx) => {
            let kind = IrNodeKind::Distortion {
                mode: fx.mode,
                settings: perty_engine::inserts::DistortionSettings {
                    drive: fx.drive.as_normalized(),
                    tone: fx.tone.as_normalized(),
                    mix: fx.mix.as_normalized(),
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
        NodeDefinition::Delay(fx) => (
            IrNodeKind::Delay {
                mode: fx.mode,
                sync_division: fx
                    .tempo_sync
                    .then(|| {
                        parameter(
                            node.id,
                            "sync_division",
                            perty_engine::quantities::BeatDivision::new(fx.sync_division.as_f32()),
                        )
                    })
                    .transpose()?,
                settings: perty_engine::inserts::DelaySettings {
                    time_left: fx.time_left.as_seconds(),
                    time_right: fx.time_right.as_seconds(),
                    feedback: fx.feedback.as_normalized(),
                    mix: fx.mix.as_normalized(),
                    high_cut: fx.high_cut.as_hertz(),
                },
            },
            (!fx.tempo_sync).then_some("sync_division"),
        ),
        NodeDefinition::AudioUtility(fx) => (
            IrNodeKind::AudioUtility {
                settings: perty_engine::inserts::AudioUtilitySettings {
                    gain: fx.gain.as_decibels(),
                    invert_left: fx.invert_left,
                    invert_right: fx.invert_right,
                    swap_lr: fx.swap_lr,
                    channel_mode: fx.channel_mode,
                    dc_block: fx.dc_block,
                },
            },
            None,
        ),
        NodeDefinition::Compressor(fx) => {
            let external = matches!(
                fx.detector_source,
                perty_project::document::DetectorSource::External(_)
            );
            (
                IrNodeKind::Compressor {
                    settings: perty_engine::inserts::CompressorSettings {
                        threshold: fx.threshold.as_decibels(),
                        ratio: fx.ratio.as_ratio(),
                        knee: fx.knee.as_decibels(),
                        detector: fx.detector,
                        attack: fx.attack.as_milliseconds(),
                        release: fx.release.as_milliseconds(),
                        makeup: fx.makeup.as_decibels(),
                        mix: fx.mix.as_normalized(),
                        sidechain_enabled: external,
                        sidechain_filter: fx.sidechain_filter.as_hertz(),
                    },
                },
                None,
            )
        }
        NodeDefinition::NoiseGate(fx) => {
            let external = matches!(
                fx.detector_source,
                perty_project::document::DetectorSource::External(_)
            );
            (
                IrNodeKind::NoiseGate {
                    settings: perty_engine::inserts::NoiseGateSettings {
                        threshold: fx.threshold.as_decibels(),
                        range: fx.range.as_decibels(),
                        attack: fx.attack.as_milliseconds(),
                        hold: fx.hold.as_milliseconds(),
                        release: fx.release.as_milliseconds(),
                        hysteresis: fx.hysteresis.as_decibels(),
                        sidechain_enabled: external,
                    },
                },
                None,
            )
        }
        NodeDefinition::Oscilloscope(_)
        | NodeDefinition::SpectrumAnalyzer(_)
        | NodeDefinition::LevelMeter(_) => (IrNodeKind::StereoMonitor, None),
        _ => return Err(unsupported(node.id, "effect node kind")),
    })
}

//! Explicit, deliberately bounded saved native DSP subset; no value clamping.
use super::*;
use perty_engine::{output::OutputLimiting, voice as ev};

pub(super) fn wavetable_kind(
    value: &perty_project::native::WavetableOscillatorDefinition,
    source: perty_engine::voice::WavetableSource,
) -> IrNodeKind {
    IrNodeKind::Wavetable {
        settings: perty_engine::voice::WavetableSettings {
            source,
            level: value.level.as_gain(),
            position: value.position.as_normalized(),
            warp_mode: value.warp_mode,
            warp_amount: value.warp_amount.as_normalized(),
            glide_time: value.glide_time.as_seconds(),
            detune: value.detune.as_cents(),
            octave: value.octave,
        },
    }
}

pub(super) fn granular_osc_kind(
    value: &perty_project::native::GranularOscDefinition,
    source: perty_engine::voice::GrainSourceKind,
) -> IrNodeKind {
    IrNodeKind::GranularOsc {
        settings: perty_engine::voice::GranularOscSettings {
            grain_size: value.grain_size.as_milliseconds(),
            density: value.density.as_normalized(),
            position: value.position.as_normalized(),
            pos_spread: value.pos_spread.as_normalized(),
            pitch_spread: value.pitch_spread.as_normalized(),
            pan_spread: value.pan_spread.as_normalized(),
            freeze: value.freeze,
            window: value.window,
            source,
            level: value.level.as_gain(),
            glide_time: value.glide_time.as_seconds(),
            pitch_tracking: value.pitch_tracking,
            direction: value.direction,
            scan_rate: value.scan_rate.as_gain(),
        },
    }
}

pub(super) fn kind(
    node: &perty_project::graph::GraphNode,
    transport: Option<&perty_project::transport::Transport>,
) -> Result<Option<IrNodeKind>> {
    Ok(Some(match &node.definition {
        NodeDefinition::BodyResonance(value) => IrNodeKind::BodyResonance {
            settings: perty_engine::voice::BodyResonanceSettings {
                freq: value.freq.as_hertz(),
                resonance: value.resonance.as_normalized(),
                size: value.size.as_normalized(),
                bright: value.bright.as_normalized(),
                mix: value.mix.as_normalized(),
            },
        },
        NodeDefinition::CombFilter(value) => IrNodeKind::CombFilter {
            settings: ev::CombFilterSettings {
                frequency: value.frequency.as_hertz(),
                key_tracking: value.key_tracking.as_normalized(),
                polarity: value.polarity,
                feedback: value.feedback.as_normalized(),
                damping: value.damping.as_normalized(),
                feedforward: value.feedforward.as_normalized(),
                mix: value.mix.as_normalized(),
            },
        },
        NodeDefinition::FmSynth(value) => IrNodeKind::FmSynth {
            settings: ev::FmSynthSettings {
                algorithm: value.algorithm,
                feedback: value.feedback.as_normalized(),
                index: value.index.as_gain(),
                index_velocity: value.index_velocity.as_normalized(),
                level: value.level.as_normalized(),
                glide_time: value.glide_time.as_seconds(),
                ops: value.ops.each_ref().map(|op| ev::FmOperatorSettings {
                    ratio: op.ratio.as_ratio(),
                    detune: op.detune.as_cents(),
                    level: op.level.as_normalized(),
                    waveform: op.waveform,
                    attack: op.attack.as_seconds(),
                    decay: op.decay.as_seconds(),
                    sustain: op.sustain.as_normalized(),
                    release: op.release.as_seconds(),
                }),
            },
        },
        NodeDefinition::VectorMixer(value) => IrNodeKind::VectorMixer {
            settings: ev::VectorMixerSettings {
                x: value.x.as_bipolar(),
                y: value.y.as_bipolar(),
            },
        },
        NodeDefinition::LadderFilter(value) => IrNodeKind::LadderFilter {
            settings: perty_engine::voice::LadderFilterSettings {
                cutoff: value.cutoff.as_hertz(),
                resonance: value.resonance.as_normalized(),
                drive: value.drive.as_gain(),
            },
        },
        NodeDefinition::FormantFilter(value) => IrNodeKind::FormantFilter {
            settings: perty_engine::voice::FormantFilterSettings {
                vowel: value.vowel.as_normalized(),
                cutoff: value.cutoff.as_hertz(),
                resonance: value.resonance.as_normalized(),
                mix: value.mix.as_normalized(),
            },
        },
        NodeDefinition::DriftGenerator(value) => IrNodeKind::DriftGenerator {
            settings: perty_engine::voice::DriftGeneratorSettings {
                seed: perty_engine::voice::VoiceNoiseSeed::new(value.seed.as_u32()),
                rate: value.rate.as_hertz(),
                depth: value.depth.as_normalized(),
                smoothness: value.smoothness.as_normalized(),
            },
        },
        NodeDefinition::SubOscillator(value) => IrNodeKind::SubOscillator {
            settings: perty_engine::voice::SubOscillatorSettings {
                waveform: value.waveform,
                octave: value.octave,
                level: value.level.as_gain(),
                glide_time: value.glide_time.as_seconds(),
            },
        },
        NodeDefinition::AdditiveOsc(value) => IrNodeKind::AdditiveOsc {
            settings: perty_engine::voice::AdditiveOscSettings {
                tilt: value.tilt.as_normalized(),
                odd_even: value.odd_even.as_normalized(),
                brightness: value.brightness.as_normalized(),
                stretch: value.stretch.as_normalized(),
                randomize: value.randomize.as_normalized(),
                level: value.level.as_normalized(),
                glide_time: value.glide_time.as_seconds(),
            },
        },
        NodeDefinition::AmFormant(value) => IrNodeKind::AmFormant {
            settings: perty_engine::voice::AmFormantSettings {
                vowel: value.vowel.as_normalized(),
                carrier_ratio: value.carrier_ratio.as_ratio(),
                depth: value.depth.as_normalized(),
                level: value.level.as_normalized(),
            },
        },
        NodeDefinition::RingMod(value) => IrNodeKind::RingMod {
            settings: perty_engine::voice::RingModSettings {
                carrier_freq: value.carrier_freq.as_hertz(),
                carrier_wave: value.carrier_wave,
                mix: value.mix.as_normalized(),
                freq_ratio: value.freq_ratio.as_ratio(),
                key_track: value.key_track.as_normalized(),
            },
        },
        NodeDefinition::Mixer(value) => IrNodeKind::Mixer {
            settings: ev::MixerSettings {
                input_levels: value.input_levels.map(|v| v.as_gain()),
                master: value.master.as_gain(),
                mute: value.mute,
                limiter_enabled: value.limiter_enabled,
            },
        },
        NodeDefinition::Noise(value) => IrNodeKind::Noise {
            settings: ev::NoiseSettings {
                color: value.noise_type,
                level: value.level.as_gain(),
                seed: ev::VoiceNoiseSeed::from_identity(node.id.as_u64()),
            },
        },
        NodeDefinition::WavetableOscillator(value) => match value.source {
            perty_project::native::WavetableSource::Bank(bank) => {
                wavetable_kind(value, ev::WavetableSource::Bank(bank))
            }
            perty_project::native::WavetableSource::Sample { .. } => return Ok(None),
        },
        NodeDefinition::Mseg(value) => {
            let slot = |slot: perty_project::native::MsegSegmentSlot| {
                ev::MsegSlot::new(slot.as_u8()).map_err(|_| unsupported(node.id, "segment slot"))
            };
            let segments = value.segments().each_ref().map(|seg| ev::MsegSegment {
                time: seg.time.as_seconds(),
                level: seg.level.as_normalized(),
                curve: seg.curve.as_bipolar(),
            });
            IrNodeKind::Mseg {
                settings: ev::MsegSettings {
                    segments,
                    active: ev::StepCount::new(value.active_count().as_u8()),
                    sustain: slot(value.sustain_segment())?,
                    loop_start: slot(value.loop_start())?,
                    loop_end: slot(value.loop_end())?,
                    loop_enabled: value.loop_enabled(),
                    time_scale: ev::EnvelopeTimeScale::new(value.time_scale().as_f32())
                        .map_err(|_| unsupported(node.id, "time_scale"))?,
                },
            }
        }
        NodeDefinition::AudioInput(value) => IrNodeKind::AudioInput {
            settings: ev::AudioInputSettings {
                level: value.level.as_gain(),
            },
        },
        NodeDefinition::SignalMonitor(_) => IrNodeKind::Monitor,
        NodeDefinition::MechanicalNoise(value) => IrNodeKind::MechanicalNoise {
            settings: perty_engine::voice::MechanicalNoiseSettings {
                seed: perty_engine::voice::VoiceNoiseSeed::from_identity(node.id.as_u64()),
                noise_type: value.noise_type,
                duration: value.duration.as_milliseconds(),
                cutoff: value.cutoff.as_hertz(),
                vel_sens: value.vel_sens.as_normalized(),
                level: value.level.as_gain(),
            },
        },
        NodeDefinition::KineticModulator(value) => IrNodeKind::KineticModulator {
            settings: perty_engine::voice::KineticModulatorSettings {
                duration: value.duration.as_seconds(),
                curve: value.curve,
                overshoot: value.overshoot.as_normalized(),
                loop_mode: value.loop_mode,
                bipolar: value.bipolar,
                retrigger: value.retrigger,
            },
        },
        NodeDefinition::Fooglers(value) => IrNodeKind::Fooglers {
            settings: perty_engine::voice::FooglersSettings {
                tap1: value.tap1.as_normalized(),
                tap2: value.tap2.as_normalized(),
                feedback: value.feedback.as_normalized(),
                damping: value.damping.as_normalized(),
                level: value.level.as_normalized(),
            },
        },
        NodeDefinition::LaSynth(value) => IrNodeKind::LaSynth {
            settings: perty_engine::voice::LaSynthSettings {
                attack_type: value.attack_type,
                attack_time: value.attack_time.as_milliseconds(),
                attack_level: value.attack_level.as_normalized(),
                x_fade_time: value.x_fade_time.as_milliseconds(),
                brightness: value.brightness.as_normalized(),
            },
        },
        NodeDefinition::PadSynth(value) => IrNodeKind::PadSynth {
            settings: perty_engine::voice::PadSynthSettings {
                bandwidth: value.bandwidth.as_normalized(),
                tilt: value.tilt.as_normalized(),
                detune: value.detune.as_normalized(),
                base_freq: value.base_freq.as_hertz(),
                level: value.level.as_normalized(),
            },
        },
        NodeDefinition::ChaoticOsc(value) => IrNodeKind::ChaoticOsc {
            settings: perty_engine::voice::ChaoticOscSettings {
                system: value.system,
                rate: value.rate.as_hertz(),
                chaos: value.chaos.as_normalized(),
                depth: value.depth.as_normalized(),
            },
        },
        NodeDefinition::MathOscillator(value) => IrNodeKind::MathOscillator {
            settings: perty_engine::voice::MathOscillatorSettings {
                algorithm: value.algorithm,
                frequency: value.frequency.as_hertz(),
                param_a: value.param_a.as_normalized(),
                param_b: value.param_b.as_normalized(),
                param_c: value.param_c.as_normalized(),
                level: value.level.as_gain(),
                glide_time: value.glide_time.as_seconds(),
            },
        },
        NodeDefinition::BeatDetector(value) => IrNodeKind::BeatDetector {
            settings: perty_engine::voice::BeatDetectorSettings {
                sensitivity: value.sensitivity.as_normalized(),
                filter_freq: value.filter_freq.as_hertz(),
                hold_time: value.hold_time.as_milliseconds(),
            },
        },
        NodeDefinition::PitchTracker(value) => IrNodeKind::PitchTracker {
            settings: perty_engine::voice::PitchTrackerSettings {
                sensitivity: value.sensitivity.as_normalized(),
                min_freq: value.min_freq.as_hertz(),
                max_freq: value.max_freq.as_hertz(),
                smoothing: value.smoothing.as_normalized(),
            },
        },
        NodeDefinition::KeyboardPanner(value) => IrNodeKind::KeyboardPanner {
            settings: perty_engine::voice::KeyboardPannerSettings {
                spread: value.spread.as_normalized(),
                center: midi_note(value.center.as_u8())?,
                curve: value.curve.as_bipolar(),
                invert: value.invert,
            },
        },
        NodeDefinition::FractalOsc(value) => IrNodeKind::FractalOsc {
            settings: perty_engine::voice::FractalOscSettings {
                roughness: value.roughness.as_normalized(),
                spacing: value.spacing.as_normalized(),
                dispersion: value.dispersion.as_normalized(),
                spread: value.spread.as_normalized(),
                level: value.level.as_normalized(),
                glide_time: value.glide_time.as_seconds(),
            },
        },
        NodeDefinition::Euclidean(value) => IrNodeKind::Euclidean {
            settings: perty_engine::voice::EuclideanSettings {
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                steps: ev::StepCount::new(value.steps.as_u8()),
                pulses: ev::StepCount::new(value.pulses.as_u8()),
                rotation: ev::StepCount::new(value.rotation.as_u8()),
                swing: value.swing.as_normalized(),
            },
        },
        NodeDefinition::RandomGates(value) => IrNodeKind::RandomGates {
            settings: perty_engine::voice::RandomGatesSettings {
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                density: value.density.as_normalized(),
                seed: perty_engine::voice::VoiceNoiseSeed::new(value.seed.as_u32()),
                burst: value.burst.as_normalized(),
                gate_len: value.gate_len.as_normalized(),
            },
        },
        NodeDefinition::TuringMachine(value) => IrNodeKind::TuringMachine {
            settings: perty_engine::voice::TuringMachineSettings {
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                mutation: value.mutation.as_normalized(),
                range: value.range.as_normalized(),
                scale: value.scale,
                length: ev::StepCount::new(value.length.as_u8()),
            },
        },
        NodeDefinition::GranularOsc(value) => match value.source {
            perty_project::native::GranularSource::Waveform(wf) => {
                granular_osc_kind(value, ev::GrainSourceKind::Waveform(wf))
            }
            perty_project::native::GranularSource::Sample { .. } => return Ok(None),
        },
        NodeDefinition::VocalTract(value) => IrNodeKind::VocalTract {
            settings: perty_engine::voice::VocalTractSettings {
                tongue: value.tongue.as_normalized(),
                constriction: value.constriction.as_normalized(),
                lips: value.lips.as_normalized(),
                length: value.length.as_normalized(),
                nasality: value.nasality.as_normalized(),
                breathiness: value.breathiness.as_normalized(),
                level: value.level.as_normalized(),
            },
        },
        NodeDefinition::SpatialPanner(value) => IrNodeKind::SpatialPanner {
            settings: perty_engine::voice::SpatialPannerSettings {
                x: value.x.as_bipolar(),
                y: value.y.as_bipolar(),
                z: value.z.as_bipolar(),
                diffusion: value.diffusion.as_normalized(),
                er_level: value.er_level.as_normalized(),
                direct_level: value.direct_level.as_normalized(),
                absorption: value.absorption.as_normalized(),
                air_absorption: value.air_absorption.as_normalized(),
                distance: value.distance.as_normalized(),
            },
        },
        NodeDefinition::Fof(value) => IrNodeKind::Fof {
            settings: perty_engine::voice::FofSettings {
                vowel: value.vowel.as_normalized(),
                formant_shift: value.formant_shift.as_normalized(),
                skirt: value.skirt.as_normalized(),
                bandwidth: value.bandwidth.as_normalized(),
                breathiness: value.breathiness.as_normalized(),
                vibrato_rate: value.vibrato_rate.as_hertz(),
                vibrato_depth: value.vibrato_depth.as_cents(),
                unison_voices: perty_engine::voice::StepCount::new(value.unison_voices.as_u8()),
                unison_detune: value.unison_detune.as_cents(),
                unison_spread: value.unison_spread.as_normalized(),
                level: value.level.as_normalized(),
            },
        },
        NodeDefinition::VoiceSynth(value) => IrNodeKind::VoiceSynth {
            settings: perty_engine::voice::VoiceSynthSettings {
                vowel: value.vowel.as_normalized(),
                formant_shift: value.formant_shift.as_normalized(),
                breathiness: value.breathiness.as_normalized(),
                open_quotient: value.open_quotient.as_normalized(),
                tilt: value.tilt.as_normalized(),
                vibrato_rate: value.vibrato_rate.as_hertz(),
                vibrato_depth: value.vibrato_depth.as_cents(),
                unison_voices: perty_engine::voice::StepCount::new(value.unison_voices.as_u8()),
                unison_detune: value.unison_detune.as_cents(),
                unison_spread: value.unison_spread.as_normalized(),
                level: value.level.as_normalized(),
            },
        },
        NodeDefinition::SidOscillator(value) => IrNodeKind::SidOscillator {
            settings: perty_engine::voice::SidOscillatorSettings {
                noise_seed: value.noise_seed,
                freq_reg: value.freq_reg,
                pw_reg: value.pw_reg,
                seq_len: value.seq_len,
                seq_rate: value.seq_rate,
                waveform_steps: value.waveform_steps,
                seq_freq_mask: value.seq_freq_mask,
                frequency_steps: value.frequency_steps,
                triangle: value.triangle,
                sawtooth: value.sawtooth,
                pulse: value.pulse,
                noise: value.noise,
                track_pitch: value.track_pitch,
                test: value.test,
                ring_mod: value.ring_mod,
                hard_sync: value.hard_sync,
                model: value.model,
                clock: value.clock,
                quality: value.quality,
                dc_block: value.dc_block,
                level: value.level.as_gain(),
                glide_time: value.glide_time.as_seconds(),
                seq_loop: value.seq_loop,
            },
        },
        NodeDefinition::EnvelopeFollower(value) => IrNodeKind::EnvelopeFollower {
            settings: perty_engine::voice::EnvelopeFollowerSettings {
                attack: value.attack.as_milliseconds(),
                release: value.release.as_milliseconds(),
                sensitivity: value.sensitivity.as_normalized(),
            },
        },
        NodeDefinition::Oscillator(osc) => {
            let unison_voices = ev::OscillatorUnisonCount::try_from(osc.unison_voices.as_u32())
                .map_err(|_| unsupported(node.id, "unison_voices"))?;
            IrNodeKind::Oscillator {
                settings: ev::OscillatorSettings {
                    waveform: osc.waveform,
                    frequency: osc.frequency.as_hertz(),
                    detune: osc.detune.as_cents(),
                    octave: osc.octave.as_semitones(),
                    pulse_width: osc.pulse_width.as_normalized(),
                    level: osc.level.as_gain(),
                    phase: osc.phase.as_normalized(),
                    fm_mode: osc.fm_mode,
                    fm_amount: osc.fm_amount.as_bipolar(),
                    unison_voices,
                    unison_detune: osc.unison_detune.as_cents(),
                    unison_spread: osc.unison_spread.as_normalized(),
                    unison_phase_random: osc.unison_phase_random.as_normalized(),
                    cross_mod_amount: osc.cross_mod_amount.as_normalized(),
                    anti_alias: osc.anti_alias,
                    glide_time: osc.glide_time.as_seconds(),
                    seed: ev::VoiceNoiseSeed::from_identity(node.id.as_u64()),
                },
            }
        }
        NodeDefinition::Filter(filter) => IrNodeKind::MultimodeFilter {
            settings: ev::MultimodeFilterSettings {
                mode: filter.mode,
                model: filter.model,
                cutoff: filter.cutoff.as_hertz(),
                resonance: filter.resonance.as_normalized(),
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::ZERO,
                key_tracking: filter.key_tracking.as_normalized(),
                drive: filter.drive.as_gain(),
                envelope_amount: filter.envelope_amount.as_bipolar(),
                cutoff_mod: filter.cutoff_mod.as_bipolar(),
                morph: filter.morph.as_normalized(),
            },
        },
        NodeDefinition::Lfo(lfo) => {
            use perty_engine::ir::{LfoPolarity, LfoSeed, LfoTempoSync};
            use perty_engine::quantities::BeatDivision;
            let division = checked(BeatDivision::new(lfo.sync_division.as_f32()))?;
            let tempo_sync = if lfo.tempo_sync {
                let tempo = match transport {
                    Some(transport) => clock_tempo(transport)?,
                    None => return Err(unsupported(node.id, "tempo_sync")),
                };
                Some(LfoTempoSync::new(tempo, division))
            } else {
                None
            };
            // Native V2 Stage 6 (maintainer decision 2026-12-09): `lfo.retrigger` governs
            // voice assignment restart (`false` = free-running, `true` = restart on note
            // assignment; external retrigger gate cables remain Stage 8).
            IrNodeKind::Lfo {
                restart_on_assignment: lfo.retrigger,
                waveform: lfo.waveform,
                rate: lfo.rate.as_hertz(),
                depth: lfo.depth.as_normalized(),
                phase_offset: checked(perty_engine::quantities::PhaseOffset::new(
                    lfo.phase.as_f32(),
                ))?,
                polarity: LfoPolarity::Bipolar,
                tempo_sync,
                seed: Some(LfoSeed::new(lfo.seed.as_u32())),
            }
        }
        NodeDefinition::SlewLimiter(value) => IrNodeKind::SlewLimiter {
            settings: ev::SlewLimiterSettings {
                rise: value.rise.as_milliseconds(),
                fall: value.fall.as_milliseconds(),
                link: value.link,
                shape: value.shape,
            },
        },
        NodeDefinition::SampleHold(value) => IrNodeKind::SampleHold {
            settings: ev::SampleHoldSettings {
                source: value.source,
                mode: value.mode,
                slew: value.slew.as_milliseconds(),
                seed: ev::VoiceNoiseSeed::new(value.seed.as_u32()),
            },
        },
        NodeDefinition::ClockDivider(value) => IrNodeKind::ClockDivider {
            settings: ev::ClockDividerSettings {
                factor: ev::StepCount::new(value.factor.as_u8()),
                phase: ev::StepCount::new(value.phase.as_u8()),
                pulse_width: value.pulse_width.as_normalized(),
            },
        },
        NodeDefinition::Attenuverter(value) => IrNodeKind::Attenuverter {
            settings: ev::AttenuverterSettings {
                scale: value.scale.as_gain(),
                offset: value.offset.as_bipolar(),
                clamp: value.clamp,
            },
        },
        NodeDefinition::StereoOutput(output) => IrNodeKind::VoiceOutput {
            settings: perty_engine::output::VoiceOutputSettings {
                level: output.level.as_gain(),
                pan: output.pan.as_bipolar(),
                mute: output.mute,
            },
            limiting: if output.limiter_enabled {
                OutputLimiting::SoftKnee
            } else {
                OutputLimiting::HardClamp
            },
            dither: output.dither,
        },
        _ => return Err(unsupported(node.id, "node kind")),
    }))
}

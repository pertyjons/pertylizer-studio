//! Explicit, deliberately bounded saved native DSP subset; no value clamping.
mod choices;
use super::*;
use choices::{
    map_chaotic_system, map_easing_curve, map_filter_mode, map_filter_model, map_grain_source,
    map_grain_window, map_kinetic_loop_mode, map_math_algo, map_mechanical_noise_type,
    map_oscillator_anti_alias, map_oscillator_fm_mode, map_oscillator_waveform, map_polarity,
    map_sid_clock, map_sid_model, map_sid_quality, map_sub_osc_octave, map_sub_osc_waveform,
    map_turing_scale, map_waveform,
};
use perty_engine::{output::OutputLimiting, quantities::Hertz, voice as ev};
use perty_project::choices::{AntiAliasMode, FilterMode, FilterModel, FmMode, Waveform};

pub(super) fn kind(
    node: &perty_project::graph::GraphNode,
    transport: Option<&perty_project::transport::Transport>,
) -> Result<Option<IrNodeKind>> {
    Ok(Some(match &node.definition {
        NodeDefinition::BodyResonance(value) => IrNodeKind::BodyResonance {
            settings: perty_engine::voice::BodyResonanceSettings {
                freq: hz(value.freq.as_hertz())?,
                resonance: norm(value.resonance.as_normalized())?,
                size: norm(value.size.as_normalized())?,
                bright: norm(value.bright.as_normalized())?,
                mix: norm(value.mix.as_normalized())?,
            },
        },
        NodeDefinition::VectorMixer(value) => IrNodeKind::VectorMixer {
            x: bipolar(value.x.as_bipolar())?,
            y: bipolar(value.y.as_bipolar())?,
        },
        NodeDefinition::LadderFilter(value) => IrNodeKind::LadderFilter {
            settings: perty_engine::voice::LadderFilterSettings {
                cutoff: hz(value.cutoff.as_hertz())?,
                resonance: norm(value.resonance.as_normalized())?,
                drive: gain(value.drive.as_gain())?,
            },
        },
        NodeDefinition::FormantFilter(value) => IrNodeKind::FormantFilter {
            settings: perty_engine::voice::FormantFilterSettings {
                vowel: norm(value.vowel.as_normalized())?,
                cutoff: hz(value.cutoff.as_hertz())?,
                resonance: norm(value.resonance.as_normalized())?,
                mix: norm(value.mix.as_normalized())?,
            },
        },
        NodeDefinition::DriftGenerator(value) => IrNodeKind::DriftGenerator {
            settings: perty_engine::voice::DriftGeneratorSettings {
                seed: perty_engine::voice::VoiceNoiseSeed::from_identity(node.id.as_u64()),
                rate: hz(value.rate.as_hertz())?,
                depth: norm(value.depth.as_normalized())?,
                smoothness: norm(value.smoothness.as_normalized())?,
            },
        },
        NodeDefinition::SubOscillator(value) => IrNodeKind::SubOscillator {
            settings: perty_engine::voice::SubOscillatorSettings {
                waveform: map_sub_osc_waveform(value.waveform),
                octave: map_sub_osc_octave(value.octave),
                level: gain(value.level.as_gain())?,
                glide_time: sec(value.glide_time.as_seconds())?,
            },
        },
        NodeDefinition::AdditiveOsc(value) => IrNodeKind::AdditiveOsc {
            settings: perty_engine::voice::AdditiveOscSettings {
                tilt: norm(value.tilt.as_normalized())?,
                odd_even: norm(value.odd_even.as_normalized())?,
                brightness: norm(value.brightness.as_normalized())?,
                stretch: norm(value.stretch.as_normalized())?,
                randomize: norm(value.randomize.as_normalized())?,
                level: norm(value.level.as_normalized())?,
                glide_time: sec(value.glide_time.as_seconds())?,
            },
        },
        NodeDefinition::AmFormant(value) => IrNodeKind::AmFormant {
            settings: perty_engine::voice::AmFormantSettings {
                vowel: norm(value.vowel.as_normalized())?,
                carrier_ratio: norm(value.carrier_ratio.as_normalized())?,
                depth: norm(value.depth.as_normalized())?,
                level: norm(value.level.as_normalized())?,
            },
        },
        NodeDefinition::RingMod(value) => IrNodeKind::RingMod {
            settings: perty_engine::voice::RingModSettings {
                carrier_freq: hz(value.carrier_freq.as_hertz())?,
                carrier_wave: map_waveform(value.carrier_wave),
                mix: norm(value.mix.as_normalized())?,
                freq_ratio: norm(value.freq_ratio.as_normalized())?,
                key_track: norm(value.key_track.as_normalized())?,
            },
        },
        NodeDefinition::Mixer(value) => IrNodeKind::Mixer {
            settings: ev::MixerSettings {
                input_levels: value.input_levels.map(|v| v.as_gain()),
                master: gain(value.master.as_gain())?,
                mute: value.mute,
                limiter_enabled: value.limiter_enabled,
            },
        },
        NodeDefinition::Noise(value) => IrNodeKind::Noise {
            settings: ev::NoiseSettings {
                color: match value.noise_type {
                    perty_project::choices::NoiseType::White => ev::NoiseColor::White,
                    perty_project::choices::NoiseType::Pink => ev::NoiseColor::Pink,
                    perty_project::choices::NoiseType::Brown => ev::NoiseColor::Brown,
                    perty_project::choices::NoiseType::Blue => ev::NoiseColor::Blue,
                    perty_project::choices::NoiseType::Violet => ev::NoiseColor::Violet,
                    perty_project::choices::NoiseType::Lfsr => ev::NoiseColor::Lfsr,
                    perty_project::choices::NoiseType::Chip => ev::NoiseColor::Chip,
                },
                level: gain(value.level.as_gain())?,
                seed: ev::VoiceNoiseSeed::from_identity(node.id.as_u64()),
            },
        },
        NodeDefinition::WavetableOscillator(value) => IrNodeKind::Wavetable {
            settings: ev::WavetableSettings {
                bank: match value.table {
                    perty_project::choices::WavetableSelect::Basic => ev::WaveBank::Basic,
                    perty_project::choices::WavetableSelect::Harmonics => ev::WaveBank::Harmonics,
                    perty_project::choices::WavetableSelect::Pwm => ev::WaveBank::Pwm,
                    perty_project::choices::WavetableSelect::Formant => ev::WaveBank::Formant,
                    perty_project::choices::WavetableSelect::Digital => ev::WaveBank::Digital,
                    perty_project::choices::WavetableSelect::Warm => ev::WaveBank::Warm,
                },
                level: value.level.as_gain(),
                position: value.position.as_normalized(),
                glide_time: value.glide_time.as_seconds(),
                detune: value.detune.as_cents(),
                octave: checked(perty_engine::quantities::Semitones::new(
                    (f64::from(value.octave.as_i32()) * 12.0) as f32,
                ))?,
            },
        },
        NodeDefinition::Mseg(value) => {
            let slot = |slot: perty_project::native::MsegSegmentSlot| {
                ev::MsegSlot::new(slot.as_u8()).map_err(|_| unsupported(node.id, "segment slot"))
            };
            let segments = value.segments().each_ref().map(|seg| ev::MsegSegment {
                time: seg.time.as_seconds(),
                target: seg.level.as_normalized(),
                curve: BipolarValue::saturating(seg.curve.as_f32()),
            });
            IrNodeKind::Mseg {
                settings: ev::MsegSettings {
                    segments,
                    active: ev::StepCount::new(value.active_count().as_u8()),
                    sustain: slot(value.sustain_segment())?,
                    loop_start: slot(value.loop_start())?,
                    loop_end: slot(value.loop_end())?,
                    loop_enabled: value.loop_enabled(),
                    scale: ev::EnvelopeTimeScale::new(value.time_scale().as_f32())
                        .map_err(|_| unsupported(node.id, "time_scale"))?,
                },
            }
        }
        NodeDefinition::AudioInput(value) => IrNodeKind::AudioInput {
            settings: value.level.as_gain(),
        },
        NodeDefinition::SignalMonitor(_) => IrNodeKind::Monitor,
        NodeDefinition::MechanicalNoise(value) => IrNodeKind::MechanicalNoise {
            settings: perty_engine::voice::MechanicalNoiseSettings {
                seed: perty_engine::voice::VoiceNoiseSeed::from_identity(node.id.as_u64()),
                noise_type: map_mechanical_noise_type(value.noise_type),
                duration: ms(value.duration.as_milliseconds())?,
                cutoff: hz(value.cutoff.as_hertz())?,
                vel_sens: norm(value.vel_sens.as_normalized())?,
                level: gain(value.level.as_gain())?,
            },
        },
        NodeDefinition::KineticModulator(value) => IrNodeKind::KineticModulator {
            settings: perty_engine::voice::KineticModulatorSettings {
                duration: sec(value.duration.as_seconds())?,
                curve: map_easing_curve(value.curve),
                overshoot: norm(value.overshoot.as_normalized())?,
                loop_mode: map_kinetic_loop_mode(value.loop_mode),
                bipolar: value.bipolar,
                retrigger: value.retrigger,
            },
        },
        NodeDefinition::Fooglers(value) => IrNodeKind::Fooglers {
            settings: perty_engine::voice::FooglersSettings {
                tap1: norm(value.tap1.as_normalized())?,
                tap2: norm(value.tap2.as_normalized())?,
                feedback: norm(value.feedback.as_normalized())?,
                damping: norm(value.damping.as_normalized())?,
                level: norm(value.level.as_normalized())?,
            },
        },
        NodeDefinition::LaSynth(value) => IrNodeKind::LaSynth {
            settings: perty_engine::voice::LaSynthSettings {
                attack_type: norm(value.attack_type.as_normalized())?,
                attack_time: ms(value.attack_time.as_milliseconds())?,
                attack_level: norm(value.attack_level.as_normalized())?,
                x_fade_time: ms(value.x_fade_time.as_milliseconds())?,
                brightness: norm(value.brightness.as_normalized())?,
            },
        },
        NodeDefinition::PadSynth(value) => IrNodeKind::PadSynth {
            settings: perty_engine::voice::PadSynthSettings {
                bandwidth: norm(value.bandwidth.as_normalized())?,
                tilt: norm(value.tilt.as_normalized())?,
                detune: norm(value.detune.as_normalized())?,
                base_freq: hz(value.base_freq.as_hertz())?,
                level: norm(value.level.as_normalized())?,
            },
        },
        NodeDefinition::ChaoticOsc(value) => IrNodeKind::ChaoticOsc {
            settings: perty_engine::voice::ChaoticOscSettings {
                system: map_chaotic_system(value.system),
                rate: hz(value.rate.as_hertz())?,
                chaos: norm(value.chaos.as_normalized())?,
                depth: norm(value.depth.as_normalized())?,
            },
        },
        NodeDefinition::MathOscillator(value) => IrNodeKind::MathOscillator {
            settings: perty_engine::voice::MathOscillatorSettings {
                algorithm: map_math_algo(value.algorithm),
                frequency: hz(value.frequency.as_hertz())?,
                param_a: norm(value.param_a.as_normalized())?,
                param_b: norm(value.param_b.as_normalized())?,
                param_c: norm(value.param_c.as_normalized())?,
                level: gain(value.level.as_gain())?,
                glide_time: sec(value.glide_time.as_seconds())?,
            },
        },
        NodeDefinition::BeatDetector(value) => IrNodeKind::BeatDetector {
            settings: perty_engine::voice::BeatDetectorSettings {
                sensitivity: norm(value.sensitivity.as_normalized())?,
                filter_freq: hz(value.filter_freq.as_hertz())?,
                hold_time: ms(value.hold_time.as_milliseconds())?,
            },
        },
        NodeDefinition::PitchTracker(value) => IrNodeKind::PitchTracker {
            settings: perty_engine::voice::PitchTrackerSettings {
                sensitivity: norm(value.sensitivity.as_normalized())?,
                min_freq: hz(value.min_freq.as_hertz())?,
                max_freq: hz(value.max_freq.as_hertz())?,
                smoothing: norm(value.smoothing.as_normalized())?,
            },
        },
        NodeDefinition::KeyboardPanner(value) => IrNodeKind::KeyboardPanner {
            settings: perty_engine::voice::KeyboardPannerSettings {
                spread: norm(value.spread.as_normalized())?,
                center: midi_note(value.center.as_u8())?,
                curve: bipolar(value.curve.as_bipolar())?,
                invert: map_polarity(value.invert),
            },
        },
        NodeDefinition::FractalOsc(value) => IrNodeKind::FractalOsc {
            settings: perty_engine::voice::FractalOscSettings {
                roughness: norm(value.roughness.as_normalized())?,
                spacing: norm(value.spacing.as_normalized())?,
                dispersion: norm(value.dispersion.as_normalized())?,
                spread: norm(value.spread.as_normalized())?,
                level: norm(value.level.as_normalized())?,
                glide_time: sec(value.glide_time.as_seconds())?,
            },
        },
        NodeDefinition::Euclidean(value) => IrNodeKind::Euclidean {
            settings: perty_engine::voice::EuclideanSettings {
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                steps: ev::StepCount::new(value.steps.as_u8()),
                pulses: ev::StepCount::new(value.pulses.as_u8()),
                rotation: ev::StepCount::new(value.rotation.as_u8()),
                swing: norm(value.swing.as_normalized())?,
            },
        },
        NodeDefinition::RandomGates(value) => IrNodeKind::RandomGates {
            settings: perty_engine::voice::RandomGatesSettings {
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                density: norm(value.density.as_normalized())?,
                seed: perty_engine::voice::VoiceNoiseSeed::new(value.seed.as_u32()),
                burst: norm(value.burst.as_normalized())?,
                gate_len: norm(value.gate_len.as_normalized())?,
            },
        },
        NodeDefinition::TuringMachine(value) => IrNodeKind::TuringMachine {
            settings: perty_engine::voice::TuringMachineSettings {
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                mutation: norm(value.mutation.as_normalized())?,
                range: norm(value.range.as_normalized())?,
                scale: map_turing_scale(value.scale),
                length: ev::StepCount::new(value.length.as_u8()),
            },
        },
        NodeDefinition::GranularOsc(value) => IrNodeKind::GranularOsc {
            settings: perty_engine::voice::GranularOscSettings {
                grain_size: ms(value.grain_size.as_milliseconds())?,
                density: norm(value.density.as_normalized())?,
                position: norm(value.position.as_normalized())?,
                pos_spread: norm(value.pos_spread.as_normalized())?,
                pitch_spread: norm(value.pitch_spread.as_normalized())?,
                pan_spread: norm(value.pan_spread.as_normalized())?,
                freeze: value.freeze,
                window: map_grain_window(value.window),
                source: map_grain_source(value.source),
                level: gain(value.level.as_gain())?,
                glide_time: sec(value.glide_time.as_seconds())?,
            },
        },
        NodeDefinition::VocalTract(value) => IrNodeKind::VocalTract {
            settings: perty_engine::voice::VocalTractSettings {
                tongue: norm(value.tongue.as_normalized())?,
                constriction: norm(value.constriction.as_normalized())?,
                lips: norm(value.lips.as_normalized())?,
                length: norm(value.length.as_normalized())?,
                nasality: norm(value.nasality.as_normalized())?,
                breathiness: norm(value.breathiness.as_normalized())?,
                level: norm(value.level.as_normalized())?,
            },
        },
        NodeDefinition::SpatialPanner(value) => IrNodeKind::SpatialPanner {
            settings: perty_engine::voice::SpatialPannerSettings {
                x: bipolar(value.x.as_bipolar())?,
                y: bipolar(value.y.as_bipolar())?,
                z: bipolar(value.z.as_bipolar())?,
                diffusion: norm(value.diffusion.as_normalized())?,
                er_level: norm(value.er_level.as_normalized())?,
                direct_level: norm(value.direct_level.as_normalized())?,
                absorption: norm(value.absorption.as_normalized())?,
                air_absorption: norm(value.air_absorption.as_normalized())?,
                distance: norm(value.distance.as_normalized())?,
            },
        },
        NodeDefinition::Fof(value) => IrNodeKind::Fof {
            settings: perty_engine::voice::FofSettings {
                vowel: norm(value.vowel.as_normalized())?,
                formant_shift: norm(value.formant_shift.as_normalized())?,
                skirt: norm(value.skirt.as_normalized())?,
                bandwidth: norm(value.bandwidth.as_normalized())?,
                breathiness: norm(value.breathiness.as_normalized())?,
                vibrato_rate: hz(value.vibrato_rate.as_hertz())?,
                vibrato_depth: cents(value.vibrato_depth.as_cents())?,
                unison_voices: norm(value.unison_voices.as_normalized())?,
                unison_detune: cents(value.unison_detune.as_cents())?,
                unison_spread: norm(value.unison_spread.as_normalized())?,
                level: norm(value.level.as_normalized())?,
            },
        },
        NodeDefinition::VoiceSynth(value) => IrNodeKind::VoiceSynth {
            settings: perty_engine::voice::VoiceSynthSettings {
                vowel: norm(value.vowel.as_normalized())?,
                formant_shift: norm(value.formant_shift.as_normalized())?,
                breathiness: norm(value.breathiness.as_normalized())?,
                open_quotient: norm(value.open_quotient.as_normalized())?,
                tilt: norm(value.tilt.as_normalized())?,
                vibrato_rate: hz(value.vibrato_rate.as_hertz())?,
                vibrato_depth: cents(value.vibrato_depth.as_cents())?,
                unison_voices: norm(value.unison_voices.as_normalized())?,
                unison_detune: cents(value.unison_detune.as_cents())?,
                unison_spread: norm(value.unison_spread.as_normalized())?,
                level: norm(value.level.as_normalized())?,
            },
        },
        NodeDefinition::SidOscillator(value) => IrNodeKind::SidOscillator {
            settings: perty_engine::voice::SidOscillatorSettings {
                noise_seed: ev::SidNoiseSeed::new(value.noise_seed.as_u32())
                    .map_err(|_| unsupported(node.id, "noise_seed"))?,
                freq_reg: ev::SidFrequencyRegister::try_from(value.freq_reg.as_u32())
                    .map_err(|_| unsupported(node.id, "freq_reg"))?,
                pw_reg: ev::SidPulseWidthRegister::try_from(value.pw_reg.as_u32())
                    .map_err(|_| unsupported(node.id, "pw_reg"))?,
                seq_len: ev::SidSequenceLength::try_from(value.seq_len.as_u8())
                    .map_err(|_| unsupported(node.id, "seq_len"))?,
                seq_rate: ev::SidSequenceRate::try_from(value.seq_rate.as_u8())
                    .map_err(|_| unsupported(node.id, "seq_rate"))?,
                waveform_steps: {
                    let mut steps = [ev::SidWaveformMask::DEFAULT; 16];
                    for (dst, src) in steps.iter_mut().zip(value.waveform_steps) {
                        *dst = ev::SidWaveformMask::try_from(src.as_u8())
                            .map_err(|_| unsupported(node.id, "waveform_steps"))?;
                    }
                    steps
                },
                seq_freq_mask: ev::SidFrequencyMask::try_from(value.seq_freq_mask.as_u32())
                    .map_err(|_| unsupported(node.id, "seq_freq_mask"))?,
                frequency_steps: {
                    let mut steps = [ev::SidFrequencyRegister::DEFAULT; 16];
                    for (dst, src) in steps.iter_mut().zip(value.frequency_steps) {
                        *dst = ev::SidFrequencyRegister::try_from(src.as_u32())
                            .map_err(|_| unsupported(node.id, "frequency_steps"))?;
                    }
                    steps
                },
                triangle: value.triangle,
                sawtooth: value.sawtooth,
                pulse: value.pulse,
                noise: value.noise,
                track_pitch: value.track_pitch,
                test: value.test,
                ring_mod: value.ring_mod,
                hard_sync: value.hard_sync,
                model: map_sid_model(value.model),
                clock: map_sid_clock(value.clock),
                quality: map_sid_quality(value.quality),
                dc_block: value.dc_block,
                level: gain(value.level.as_gain())?,
                glide_time: sec(value.glide_time.as_seconds())?,
                seq_loop: value.seq_loop,
            },
        },
        NodeDefinition::EnvelopeFollower(value) => IrNodeKind::EnvelopeFollower {
            settings: perty_engine::voice::EnvelopeFollowerSettings {
                attack: ms(value.attack.as_milliseconds())?,
                release: ms(value.release.as_milliseconds())?,
                sensitivity: norm(value.sensitivity.as_normalized())?,
            },
        },
        NodeDefinition::Oscillator(osc) => {
            let unison_voices = ev::OscillatorUnisonCount::try_from(osc.unison_voices.as_u32())
                .map_err(|_| unsupported(node.id, "unison_voices"))?;
            IrNodeKind::Oscillator {
                settings: ev::OscillatorSettings {
                    waveform: map_oscillator_waveform(osc.waveform),
                    frequency: hz(osc.frequency.as_hertz())?,
                    detune: cents(osc.detune.as_cents())?,
                    octave: checked(perty_engine::quantities::Semitones::new(
                        osc.octave.as_semitones().as_f32(),
                    ))?,
                    pulse_width: norm(osc.pulse_width.as_normalized())?,
                    level: gain(osc.level.as_gain())?,
                    phase: norm(osc.phase.as_normalized())?,
                    fm_mode: map_oscillator_fm_mode(osc.fm_mode),
                    fm_amount: bipolar(osc.fm_amount.as_bipolar())?,
                    unison_voices,
                    unison_detune: cents(osc.unison_detune.as_cents())?,
                    unison_spread: norm(osc.unison_spread.as_normalized())?,
                    unison_phase_random: norm(osc.unison_phase_random.as_normalized())?,
                    cross_mod_amount: norm(osc.cross_mod_amount.as_normalized())?,
                    anti_alias: map_oscillator_anti_alias(osc.anti_alias),
                    glide_time: sec(osc.glide_time.as_seconds())?,
                    seed: ev::VoiceNoiseSeed::from_identity(node.id.as_u64()),
                },
            }
        }
        NodeDefinition::Filter(filter) => IrNodeKind::MultimodeFilter {
            settings: ev::MultimodeFilterSettings {
                mode: map_filter_mode(filter.mode),
                model: map_filter_model(filter.model),
                cutoff: hz(filter.cutoff.as_hertz())?,
                resonance: norm(filter.resonance.as_normalized())?,
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::ZERO,
                key_tracking: norm(filter.key_tracking.as_normalized())?,
                drive: gain(filter.drive.as_gain())?,
                envelope_amount: bipolar(filter.envelope_amount.as_bipolar())?,
                cutoff_mod: bipolar(filter.cutoff_mod.as_bipolar())?,
                morph: norm(filter.morph.as_normalized())?,
            },
        },
        NodeDefinition::Lfo(lfo) => {
            use perty_engine::ir::{LfoPolarity, LfoSeed, LfoTempoSync, LfoWaveform};
            use perty_engine::quantities::BeatDivision;
            let waveform = match lfo.waveform {
                perty_project::choices::LfoWaveform::Sine => LfoWaveform::Sine,
                perty_project::choices::LfoWaveform::Triangle => LfoWaveform::Triangle,
                perty_project::choices::LfoWaveform::Sawtooth => LfoWaveform::Sawtooth,
                perty_project::choices::LfoWaveform::Square => LfoWaveform::Square,
                perty_project::choices::LfoWaveform::SampleAndHold => LfoWaveform::SampleAndHold,
                perty_project::choices::LfoWaveform::SmoothRandom => LfoWaveform::SmoothRandom,
            };
            let division = checked(BeatDivision::new(lfo.sync_division.as_f32()))?;
            let tempo_sync = if lfo.tempo_sync {
                let tempo = match transport {
                    Some(transport) => clock_tempo(transport, node.id)?,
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
                waveform,
                rate: checked(Hertz::new(lfo.rate.as_hertz().as_f32()))?,
                depth: unit(lfo.depth.as_normalized().as_f32())?,
                phase_offset: checked(perty_engine::quantities::PhaseOffset::new(
                    lfo.phase.as_f32(),
                ))?,
                polarity: LfoPolarity::Bipolar,
                tempo_sync,
                seed: Some(LfoSeed::from_identity(node.id.as_u64())),
            }
        }
        NodeDefinition::StereoOutput(output) => IrNodeKind::VoiceOutput {
            master: unit(output.level.as_gain().as_f32())?,
            pan: pan(output.pan.as_f32())?,
            muted: output.mute,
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

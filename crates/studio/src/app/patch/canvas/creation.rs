//! Construct module payloads from the native parameter register.
use crate::document::Error;
use perty_project::{
    authoring::{
        operations::{NativeNodeFactory as Factory, SampleMapTarget, SamplerParameters},
        parameter_domains,
    },
    graph::SamplerDefinition,
    identity::SampleMapId,
    sampling::UnitValue,
    scripts::ScriptDomain,
};
use serde_json::{Value, json};

pub(in crate::app) fn factory(kind: &str, map: Option<SampleMapId>) -> Result<Factory, Error> {
    build(kind, map, None)
}

/// Assign a distinct deterministic seed from `ordinal` for stochastic modules created from the UI
/// so two added Drift Generators, random LFOs, or Sample & Hold modules do not move identically.
pub(in crate::app) fn seed_factory(factory: &mut Factory, ordinal: u64) {
    let seed = perty_project::native::GateSeed::new((ordinal as u32).max(1));
    match factory {
        Factory::DriftGenerator(d) => d.seed = seed,
        Factory::Lfo(l) => l.seed = seed,
        Factory::SampleHold(s) => s.seed = seed,
        _ => {}
    }
}

/// Same per-instance seeding for Mod Grid hosted modules created from the palette.
pub(in crate::app) fn seed_mod_config(
    config: &mut perty_project::mod_grid::ModGridConfig,
    ordinal: u64,
) {
    let seed = perty_project::native::GateSeed::new((ordinal as u32).max(1));
    if let perty_project::mod_grid::ModGridConfig::Module { definition, .. } = config {
        match definition.as_mut() {
            perty_project::graph::NodeDefinition::DriftGenerator(d) => d.seed = seed,
            perty_project::graph::NodeDefinition::Lfo(l) => l.seed = seed,
            perty_project::graph::NodeDefinition::SampleHold(s) => s.seed = seed,
            _ => {}
        }
    }
}

/// An effect that passes only its own sound, if it can mix in the sound it gets.
pub(in crate::app) fn wet(kind: &str) -> Result<Factory, Error> {
    let full = serde_json::to_value(UnitValue::MAX)?;
    build(kind, None, Some(("/mix", full)))
}

/// `set` replaces one default, in a module that has the field.
fn build(
    kind: &str,
    map: Option<SampleMapId>,
    set: Option<(&str, Value)>,
) -> Result<Factory, Error> {
    match kind {
        "script" => {
            return Ok(Factory::Script {
                domain: ScriptDomain::Control,
                source: crate::scripting::script::STARTER.to_owned().into(),
                reserve_names: crate::scripting::script::check(
                    perty_script::completion::Dialect::Control,
                    crate::scripting::script::STARTER,
                )
                .parameters,
            });
        }
        "mod_matrix" => return Ok(Factory::ModMatrix),
        _ => {}
    }

    let mut config = json!({});
    for field in parameter_domains::fields(kind) {
        for position in 0..field.entries() {
            let value = match field.default_at(position) {
                _ if let Some((path, value)) = &set
                    && *path == field.path =>
                {
                    value.clone()
                }
                Some(token) => serde_json::from_str(token)?,
                None if kind == "sampler" && field.path == "/map" => serde_json::to_value(
                    map.ok_or("Sampler requires a sample map in this project")?,
                )?,
                None => return Err(format!("Missing default for {kind}{}", field.path).into()),
            };
            let Some((list, member)) = field.path.split_once("/*") else {
                config[&field.path[1..]] = value;
                continue;
            };
            let list = &mut config[&list[1..]];
            if list.is_null() {
                *list = vec![Value::Null; field.entries()].into();
            }
            let entry = &mut list[position];
            if let Some(member) = member.strip_prefix('/') {
                entry[member] = value;
            } else {
                *entry = value;
            }
        }
    }
    // Decode from text so native numeric types see the exact JSON tokens.
    let encoded = config.to_string();
    macro_rules! typed {
        ($($key:literal => $variant:ident),*) => {
            match kind {
                $($key => Factory::$variant(serde_json::from_str(&encoded)?),)*
                "mseg" => Factory::Mseg(serde_json::from_str(&encoded)?),
                "sampler" => {
                    let s: SamplerDefinition = serde_json::from_str(&encoded)?;
                    Factory::Sampler { map: SampleMapTarget::Existing(s.map), parameters: SamplerParameters {
                        pitch_tracking: s.pitch_tracking, level: s.level, play_mode: s.play_mode,
                        direction: s.direction, velocity_sensitivity: s.velocity_sensitivity,
                        fine_tune: s.fine_tune, start_offset: s.start_offset,
                    }}
                }
                _ => return Err(format!("Unknown module type {kind}").into()),
            }
        };
    }
    Ok(typed! {
        "oscillator" => Oscillator,
        "amplifier" => Amplifier,
        "level_meter" => LevelMeter,
        "oscilloscope" => Oscilloscope,
        "signal_monitor" => SignalMonitor,
        "spectrum_analyzer" => SpectrumAnalyzer,
        "audio_input" => AudioInput,
        "audio_utility" => AudioUtility,
        "attenuverter" => Attenuverter,
        "clock_divider" => ClockDivider,
        "sample_hold" => SampleHold,
        "slew_limiter" => SlewLimiter,
        "chorus" => Chorus,
        "compressor" => Compressor,
        "noise_gate" => NoiseGate,
        "delay" => Delay,
        "waveshaper" => Waveshaper,
        "phaser" => Phaser,
        "univibe" => Univibe,
        "flanger" => Flanger,
        "ensemble_chorus" => EnsembleChorus,
        "transient_shaper" => TransientShaper,
        "crossover_splitter" => CrossoverSplitter,
        "frequency_shifter" => FrequencyShifter,
        "modal_resonator" => ModalResonator,
        "bbd_delay" => BbdDelay,
        "reverse_gate_reverb" => ReverseGateReverb,
        "granular_fx" => GranularFx,
        "shimmer_reverb" => ShimmerReverb,
        "vocoder" => Vocoder,
        "sub_oscillator" => SubOscillator,
        "additive_osc" => AdditiveOsc,
        "am_formant" => AmFormant,
        "mechanical_noise" => MechanicalNoise,
        "ring_mod" => RingMod,
        "ladder_filter" => LadderFilter,
        "formant_filter" => FormantFilter,
        "comb_filter" => CombFilter,
        "body_resonance" => BodyResonance,
        "envelope_follower" => EnvelopeFollower,
        "drift_generator" => DriftGenerator,
        "beat_detector" => BeatDetector,
        "chaotic_osc" => ChaoticOsc,
        "convolver" => Convolver,
        "euclidean" => Euclidean,
        "fof" => Fof,
        "fm_synth" => FmSynth,
        "fooglers" => Fooglers,
        "fractal_osc" => FractalOsc,
        "granular_osc" => GranularOsc,
        "keyboard_panner" => KeyboardPanner,
        "kinetic_modulator" => KineticModulator,
        "la_synth" => LaSynth,
        "math_oscillator" => MathOscillator,
        "pad_synth" => PadSynth,
        "phase_vocoder" => PhaseVocoder,
        "pitch_tracker" => PitchTracker,
        "random_gates" => RandomGates,
        "sid_oscillator" => SidOscillator,
        "spatial_panner" => SpatialPanner,
        "spectral_blur" => SpectralBlur,
        "turing_machine" => TuringMachine,
        "vector_mixer" => VectorMixer,
        "vocal_tract" => VocalTract,
        "voice_synth" => VoiceSynth,
        "mid_side" => MidSide,
        "tilt_eq" => TiltEq,
        "distortion" => Distortion,
        "envelope" => Envelope,
        "eq" => Eq,
        "filter" => Filter,
        "lfo" => Lfo,
        "limiter" => Limiter,
        "mixer" => Mixer,
        "noise" => Noise,
        "reverb" => Reverb,
        "stereo_output" => StereoOutput,
        "wavetable_oscillator" => WavetableOscillator
    })
}

#[cfg(test)]
mod tests;

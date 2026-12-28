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
                    ScriptDomain::Control,
                    crate::scripting::script::STARTER,
                )
                .parameters,
            });
        }
        "mod_matrix" => return Ok(Factory::ModMatrix(Default::default())),
        _ => {}
    }

    let mut config = json!({});
    for field in parameter_domains::fields(kind) {
        let value = match field.default_value {
            _ if let Some((path, value)) = &set
                && *path == field.path =>
            {
                value.clone()
            }
            Some(token) => serde_json::from_str(token)?,
            None if kind == "sampler" && field.path == "/map" => {
                serde_json::to_value(map.ok_or("Sampler requires a sample map in this project")?)?
            }
            None => return Err(format!("Missing default for {kind}{}", field.path).into()),
        };
        let mut parts = field.path.trim_start_matches('/').split('/');
        let name = parts.next().ok_or("Missing field name")?;
        if let Some(index) = parts.next() {
            let index: usize = index.parse()?;
            let array = config
                .as_object_mut()
                .ok_or("Invalid configuration")?
                .entry(name)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or("Invalid array")?;
            if array.len() <= index {
                array.resize(index + 1, Value::Null);
            }
            if let Some(member) = parts.next() {
                if kind == "mseg" {
                    array[index]["slot"] = json!(index);
                }
                array[index][member] = value;
            } else {
                array[index] = value;
            }
        } else {
            config[name] = value;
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
        "chorus" => Chorus,
        "compressor" => Compressor,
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
        "body_resonance" => BodyResonance,
        "envelope_follower" => EnvelopeFollower,
        "drift_generator" => DriftGenerator,
        "beat_detector" => BeatDetector,
        "chaotic_osc" => ChaoticOsc,
        "convolver" => Convolver,
        "euclidean" => Euclidean,
        "fof" => Fof,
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

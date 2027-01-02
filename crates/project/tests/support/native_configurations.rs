//! Shared authored cases, including values outside initial V1 execution subsets.
use perty_core::{
    effects::{DelayMode, DistortionMode},
    filter::{FilterMode, FilterModel},
    modulation::LfoWaveform,
    oscillator::{NoiseType, WavetableSelect},
};
use serde_json::{Value, json};
pub fn cases() -> Vec<(&'static str, Value)> {
    let segments: Vec<_> = (0..16)
        .map(|slot| {
            json!({"time":f64::from(slot)*0.125,"level":f64::from(slot)/16.0,"curve":(f64::from(slot)-8.0)/8.0})
        })
        .collect();
    vec![
        (
            "beat_detector",
            json!({"sensitivity": 0.5, "filter_freq": 150.0, "hold_time": 50.0}),
        ),
        (
            "chaotic_osc",
            json!({"system": "Rossler", "rate": 1.0, "chaos": 0.5, "depth": 1.0}),
        ),
        (
            "convolver",
            json!({"source": {"generated": "Plate"}, "mix": 0.30000001192092896, "pre_delay": 0.0, "decay": 1.0, "brightness": 0.800000011920929, "dynamic": 0.0}),
        ),
        (
            "euclidean",
            json!({"steps": 16, "pulses": 4, "rotation": 0, "swing": 0.0}),
        ),
        (
            "fof",
            json!({"vowel": 0.0, "formant_shift": 0.5, "skirt": 0.30000001192092896, "bandwidth": 0.5, "breathiness": 0.0, "vibrato_rate": 5.5, "vibrato_depth": 0.0, "unison_voices": 1, "unison_detune": 15.0, "unison_spread": 0.699999988079071, "level": 0.800000011920929}),
        ),
        (
            "fooglers",
            json!({"tap1": 0.30000001192092896, "tap2": 0.699999988079071, "feedback": 0.800000011920929, "damping": 0.30000001192092896, "level": 0.5}),
        ),
        (
            "fractal_osc",
            json!({"roughness": 0.5, "spacing": 0.10999999940395355, "dispersion": 0.0, "spread": 0.5, "level": 1.0, "glide_time": 0.0}),
        ),
        (
            "granular_osc",
            json!({"grain_size": 50.0, "density": 0.5, "position": 0.0, "pos_spread": 0.10000000149011612, "pitch_spread": 0.0, "pan_spread": 0.0, "freeze": false, "window": "Hann", "source": {"waveform": "Saw"}, "level": 1.0, "glide_time": 0.0, "pitch_tracking": true, "direction": "Forward", "scan_rate": 1.0}),
        ),
        (
            "keyboard_panner",
            json!({"spread": 0.5, "center": 60, "curve": 0.0, "invert": "Normal"}),
        ),
        (
            "kinetic_modulator",
            json!({"duration": 0.5, "curve": "CubicOut", "overshoot": 0.5, "loop_mode": "OneShot", "bipolar": false, "retrigger": true}),
        ),
        (
            "la_synth",
            json!({"attack_type": "Click", "attack_time": 30.0, "attack_level": 0.699999988079071, "x_fade_time": 50.0, "brightness": 0.5}),
        ),
        (
            "math_oscillator",
            json!({"algorithm": "SineFM", "frequency": 440.0, "param_a": 0.5, "param_b": 0.5, "param_c": 0.5, "level": 1.0, "glide_time": 0.0}),
        ),
        (
            "pad_synth",
            json!({"bandwidth": 0.4000000059604645, "tilt": 0.5, "detune": 0.0, "base_freq": 261.6300048828125, "level": 0.800000011920929}),
        ),
        (
            "phase_vocoder",
            json!({"pitch_shift": 0.0, "freeze": false, "fft_size": "Fft1024", "mix": 1.0}),
        ),
        (
            "pitch_tracker",
            json!({"sensitivity": 0.5, "min_freq": 50.0, "max_freq": 2000.0, "smoothing": 0.30000001192092896}),
        ),
        (
            "random_gates",
            json!({"density": 0.5, "seed": 42, "burst": 0.10000000149011612, "gate_len": 0.5}),
        ),
        (
            "sid_oscillator",
            json!({"noise_seed": 8388607, "triangle": false, "sawtooth": true, "pulse": false, "noise": false, "freq_reg": 0, "track_pitch": true, "pw_reg": 2048, "test": false, "ring_mod": false, "hard_sync": false, "model": "Mos6581", "clock": "Pal", "quality": "Fast", "dc_block": true, "level": 1.0, "glide_time": 0.0, "seq_len": 0, "seq_rate": 1, "seq_loop": false, "waveform_steps": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "seq_freq_mask": 0, "frequency_steps": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}),
        ),
        (
            "spatial_panner",
            json!({"x": 0.0, "y": 0.4000000059604645, "z": 0.0, "diffusion": 0.30000001192092896, "er_level": 0.4000000059604645, "direct_level": 1.0, "absorption": 0.4000000059604645, "air_absorption": 0.10000000149011612, "distance": 1.0}),
        ),
        (
            "spectral_blur",
            json!({"fft_size": "Fft1024", "blur_time": 0.699999988079071, "blur_freq": 0.30000001192092896, "freeze": false, "mix": 1.0}),
        ),
        (
            "turing_machine",
            json!({"mutation": 0.5, "range": 0.5, "scale": "Chromatic", "length": 16}),
        ),
        ("vector_mixer", json!({"x": 0.0, "y": 0.0})),
        (
            "vocal_tract",
            json!({"tongue": 0.5, "constriction": 0.30000001192092896, "lips": 0.5, "length": 0.5, "nasality": 0.0, "breathiness": 0.10000000149011612, "level": 0.800000011920929}),
        ),
        (
            "voice_synth",
            json!({"vowel": 0.0, "formant_shift": 0.5, "breathiness": 0.0, "open_quotient": 0.5, "tilt": 0.0, "vibrato_rate": 5.5, "vibrato_depth": 0.0, "unison_voices": 1, "unison_detune": 15.0, "unison_spread": 0.699999988079071, "level": 0.800000011920929}),
        ),
        ("level_meter", json!({"peak_hold":1.5})),
        (
            "oscilloscope",
            json!({"time_scale":0.125,"gain":2.5,"trigger_level":0.375,"initially_frozen":true}),
        ),
        (
            "signal_monitor",
            json!({"time_scale":0.25,"gain":0.5,"trigger_level":0.625,"initially_frozen":false}),
        ),
        (
            "mid_side",
            json!({"width":0.65,"mid_gain":0.0,"side_gain":2.0,"rotation":0.15,"mix":0.8}),
        ),
        (
            "waveshaper",
            json!({"curve": "SineFold", "drive": 0.65, "bias": -0.1, "symmetry": 0.3, "mix": 0.7}),
        ),
        (
            "phaser",
            json!({"rate": 0.45, "depth": 0.8, "feedback": -0.4, "center_freq": 1234.5, "mix": 0.65}),
        ),
        (
            "univibe",
            json!({"rate": 1.2, "depth": 0.85, "feedback": 0.6, "mix": 0.75}),
        ),
        (
            "flanger",
            json!({"rate": 1.1, "depth": 0.8, "feedback": -0.55, "delay": 2.3, "mix": 0.7}),
        ),
        (
            "ensemble_chorus",
            json!({"rate": 0.65, "depth": 1.7, "base_delay": 15.0, "mix": 0.7, "tone": 0.67, "noise": 0.2, "stereo_width": 0.75, "voices": 2}),
        ),
        (
            "transient_shaper",
            json!({"attack": 0.0, "sustain": 0.0, "sensitivity": 1.0, "window": 10.0, "mix": 0.65}),
        ),
        (
            "crossover_splitter",
            json!({"frequency": 1000.0, "low_gain": 1.0, "high_gain": 1.0, "mix": 0.65}),
        ),
        (
            "frequency_shifter",
            json!({"shift": 0.0, "mix": 0.65, "mode": "Up"}),
        ),
        (
            "modal_resonator",
            json!({"base_note": 60, "spread": 0.30000001192092896, "modes": 8, "decay": 0.6000000238418579, "brightness": 0.5, "mix": 0.65}),
        ),
        (
            "bbd_delay",
            json!({"time": 0.30000001192092896, "feedback": 0.5, "tone": 0.5, "wow_flutter": 0.30000001192092896, "clock_noise": 0.20000000298023224, "mix": 0.65}),
        ),
        (
            "reverse_gate_reverb",
            json!({"window": 600.0, "mode": "Reverse", "trigger": "Periodic", "threshold": -24.0, "gate_time": 120.0, "mix": 0.65}),
        ),
        (
            "granular_fx",
            json!({"buffer": 2.0, "grain_size": 40.0, "density": 0.6000000238418579, "position": 0.5, "pos_spread": 0.30000001192092896, "pitch_spread": 0.20000000298023224, "pan_spread": 0.5, "freeze": false, "mix": 0.65}),
        ),
        (
            "shimmer_reverb",
            json!({"room_size": 0.6000000238418579, "decay": 0.699999988079071, "damping": 0.4000000059604645, "pre_delay": 0.0, "pitch": 12.0, "shimmer": 0.3499999940395355, "mix": 0.65}),
        ),
        (
            "vocoder",
            json!({"order": 16, "window_size": 20.0, "mix": 0.65, "detector_source": "internal"}),
        ),
        (
            "sub_oscillator",
            json!({"waveform": "Square", "octave": "MinusOne", "level": 0.5, "glide_time": 3.5}),
        ),
        (
            "additive_osc",
            json!({"tilt": 0.5, "odd_even": 0.5, "brightness": 0.699999988079071, "stretch": 0.0, "randomize": 0.10000000149011612, "level": 1.0, "glide_time": 4.75}),
        ),
        (
            "am_formant",
            json!({"vowel": 0.0, "carrier_ratio": 1.0, "depth": 0.800000011920929, "level": 0.800000011920929}),
        ),
        (
            "mechanical_noise",
            json!({"noise_type": "KeyDown", "duration": 150, "cutoff": 12000, "vel_sens": 0.5, "level": 1.25}),
        ),
        (
            "ring_mod",
            json!({"carrier_freq": 440.0, "carrier_wave": "Sine", "mix": 0.5, "freq_ratio": 1.0, "key_track": 0.0}),
        ),
        (
            "ladder_filter",
            json!({"cutoff": 1000.0, "resonance": 0.0, "drive": 4.75}),
        ),
        (
            "formant_filter",
            json!({"vowel": 0.0, "cutoff": 1000.0, "resonance": 0.5, "mix": 1.0}),
        ),
        (
            "body_resonance",
            json!({"freq": 2200, "resonance": 0.5, "size": 0.5, "bright": 0.5, "mix": 0.30000001192092896}),
        ),
        (
            "envelope_follower",
            json!({"attack": 5.0, "release": 50.0, "sensitivity": 0.5}),
        ),
        (
            "drift_generator",
            json!({"rate": 0.20000000298023224, "depth": 0.5, "smoothness": 0.699999988079071, "seed": 42}),
        ),
        ("spectrum_analyzer", json!({"gain":1.75})),
        (
            "tilt_eq",
            json!({"tilt":-0.625,"center_freq":1234.5,"mix":0.75}),
        ),
        ("audio_input", json!({"level":0.25})),
        (
            "audio_utility",
            json!({"gain":-3.0,"invert_left":true,"invert_right":false,"swap_lr":true,"channel_mode":"Mono","dc_block":true}),
        ),
        (
            "chorus",
            json!({"rate":0.25,"depth":0.75,"mix":0.5,"voices":9}),
        ),
        (
            "compressor",
            json!({"threshold":-18.5,"ratio":64.0,"knee":6.0,"detector":"Rms","attack":0.0,"release":12.5,"makeup":-3.25,"mix":0.75,"detector_source":"internal","sidechain_filter":173.5}),
        ),
        (
            "noise_gate",
            json!({"threshold":-36.0,"range":60.0,"attack":2.5,"hold":40.0,"release":150.0,"hysteresis":6.0,"detector_source":"internal"}),
        ),
        (
            "slew_limiter",
            json!({"rise":25.0,"fall":80.0,"link":false,"shape":"Linear"}),
        ),
        (
            "sample_hold",
            json!({"source":"Noise","mode":"SampleAndHold","slew":5.0,"seed":99}),
        ),
        (
            "clock_divider",
            json!({"factor":4,"phase":1,"pulse_width":0.25}),
        ),
        (
            "attenuverter",
            json!({"scale":-1.5,"offset":0.25,"clamp":true}),
        ),
        (
            "comb_filter",
            json!({"frequency":330.0,"key_tracking":0.5,"polarity":"Inverted","feedback":0.85,"damping":0.4,"feedforward":0.25,"mix":0.75}),
        ),
        (
            "fm_synth",
            json!({
                "algorithm": "Stack",
                "feedback": 0.35,
                "index": 4.5,
                "index_velocity": 0.6,
                "level": 0.9,
                "glide_time": 0.05,
                "ops": [
                    {"ratio": 1.0, "detune": 0.0, "level": 1.0, "waveform": "Sine", "attack": 0.005, "decay": 0.4, "sustain": 0.8, "release": 0.25},
                    {"ratio": 2.0, "detune": 3.5, "level": 0.7, "waveform": "Triangle", "attack": 0.002, "decay": 0.3, "sustain": 0.2, "release": 0.2},
                    {"ratio": 1.5, "detune": -5.0, "level": 0.5, "waveform": "Sine", "attack": 0.01, "decay": 0.5, "sustain": 0.6, "release": 0.3},
                    {"ratio": 3.0, "detune": 7.0, "level": 0.4, "waveform": "Triangle", "attack": 0.001, "decay": 0.2, "sustain": 0.1, "release": 0.15}
                ]
            }),
        ),
        (
            "delay",
            json!({"mode":DelayMode::default(),"time_left":8.0,"time_right":0.0,"feedback":0.99,"mix":0.375,"high_cut":3200.0,"tempo_sync":true,"sync_division":0.0625}),
        ),
        (
            "distortion",
            json!({"mode":DistortionMode::default(),"drive":0.125,"tone":0.375,"mix":0.75,"bit_depth":12.75}),
        ),
        (
            "envelope",
            json!({"attack":0.0,"decay":0.125,"sustain":0.625,"release":0.25,"time_scale":0.005,"attack_curve":-0.875,"decay_curve":0.125,"release_curve":0.75,"velocity_sensitivity":0.375}),
        ),
        (
            "eq",
            json!({
                "bands": [
                    {"enabled": true, "shape": "LowCut24", "frequency": 35.0, "gain": 0.0, "q": 0.75},
                    {"enabled": true, "shape": "LowShelf", "frequency": 90.5, "gain": -7.25, "q": 0.75},
                    {"enabled": true, "shape": "Bell", "frequency": 1234.5, "gain": 2.25, "q": 2.5},
                    {"enabled": false, "shape": "Notch", "frequency": 3000.0, "gain": 0.0, "q": 4.0},
                    {"enabled": true, "shape": "HighShelf", "frequency": 12345.5, "gain": -1.75, "q": 0.75},
                    {"enabled": false, "shape": "HighCut12", "frequency": 18000.0, "gain": 0.0, "q": 0.75}
                ],
                "output_trim": -1.5
            }),
        ),
        (
            "filter",
            json!({"mode":FilterMode::default(),"cutoff":1234.5,"resonance":0.625,"key_tracking":0.375,"drive":1.75,"envelope_amount":-0.875,"cutoff_mod":0.125,"model":FilterModel::default(),"morph":0.75}),
        ),
        (
            "lfo",
            json!({"waveform":LfoWaveform::default(),"rate":0.0,"depth":0.625,"phase":0.875,"tempo_sync":true,"sync_division":8.0,"retrigger":false,"seed":42}),
        ),
        (
            "limiter",
            json!({"ceiling":-2.25,"look_ahead":8.5,"release":0.0,"mix":0.875}),
        ),
        (
            "mixer",
            json!({"input_levels":[-1.5,-0.25,0.0,0.125,0.25,0.5,1.0,3.0],"master":2.5,"mute":true,"limiter_enabled":false}),
        ),
        (
            "mseg",
            json!({"active_count":2,"sustain_segment":15,"loop_start":15,"loop_end":0,"loop_enabled":true,"time_scale":32.0,"segments":segments}),
        ),
        (
            "noise",
            json!({"noise_type":NoiseType::default(),"level":0.375}),
        ),
        (
            "reverb",
            json!({"room_size":0.125,"pre_delay":0.0625,"damping":0.25,"width":0.375,"mix":0.5,"decay":0.625,"diffusion":0.75,"low_cut":123.5}),
        ),
        (
            "stereo_output",
            json!({"level":0.875,"pan":-0.375,"mute":true,"limiter_enabled":false,"dither":true}),
        ),
        (
            "wavetable_oscillator",
            json!({"source": {"bank": WavetableSelect::default()}, "position": 0.875, "warp_mode": "None", "warp_amount": 0.0, "detune": -0.0, "octave": 7, "level": 0.625, "glide_time": 0.375}),
        ),
    ]
}

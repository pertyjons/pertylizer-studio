//! Filters, levels, positions, and what listens at the end of a patch.
use super::{ModulePresentation, table::modules};

pub(super) static MODULES: &[ModulePresentation] = modules! {
    Patch;
    "filter" Filter "Filter" / "Filter"
    "Shapes the spectrum of an audio signal around its cutoff frequency."
    ["filter", "cutoff", "resonance"] {
        Primary "" {
            "model" "Model" / "Model" "Select the filter design.";
            "mode" "Mode" / "Mode" "Select the frequency response.";
            "cutoff" "Cutoff" / "Cutoff" "Frequency at which the filter response changes.";
            "resonance" "Resonance" / "Resonance" "Emphasize frequencies near cutoff.";
            "drive" "Drive" / "Drive" "Input gain multiplier.";
            "morph" "Morph" / "Morph" "Position within the authored filter morph range.";
        }
        Primary "Cutoff modulation" {
            "key_tracking" "Key tracking" / "Key track" "Amount of pitch tracking applied to cutoff.";
            "envelope_amount" "Envelope amount" / "Envelope" "Signed envelope contribution to cutoff.";
            "cutoff_mod" "Cutoff CV amount" / "Cutoff CV" "Signed modulation amount for the authored cutoff connection.";
        }
    }
    "ladder_filter" Filter "Ladder filter" / "Ladder"
    "Filters with a resonant ladder design."
    ["filter", "ladder", "moog"] {
        Primary "" {
            "cutoff" "Cutoff" / "Cutoff" "Frequency above which the signal is reduced.";
            "resonance" "Resonance" / "Resonance" "Emphasize frequencies near cutoff.";
            "drive" "Drive" / "Drive" "Input gain. Above 100% the signal saturates.";
        }
    }
    "formant_filter" Filter "Formant filter" / "Formant"
    "Shapes the signal like a vowel."
    ["filter", "formant", "vocal"] {
        Primary "" {
            "vowel" "Vowel" / "Vowel" "Position between the vowels A, E, I, O and U.";
            "cutoff" "Cutoff" / "Cutoff" "Scales the formant frequencies.";
            "resonance" "Resonance" / "Resonance" "Sharpness of the formants.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "comb_filter" Filter "Comb filter" / "Comb"
    "Tuned fractional-delay feedback comb filter for metallic resonance and plucked coloration."
    ["filter", "comb", "resonator", "karplus", "flanger"] {
        Primary "" {
            "frequency" "Frequency" / "Freq" "Fundamental resonant frequency of the comb delay.";
            "feedback" "Feedback" / "Feedback" "Feedback amount (strictly below 100% for stability).";
            "damping" "Damping" / "Damp" "High-frequency lowpass damping inside the feedback loop.";
            "polarity" "Polarity" / "Polarity" "Positive excites all harmonics; negative excites odd harmonics.";
            "feedforward" "Feedforward" / "FF" "Feedforward comb blend for notch and flanger coloration.";
            "key_tracking" "Key tracking" / "Key track" "Tracks the played note frequency across the keyboard.";
            "mix" "Mix" / "Mix" "Balance between dry input and comb output.";
        }
    }
    "body_resonance" Filter "Body resonance" / "Body"
    "Adds the resonance of an instrument's body."
    ["body", "resonance", "soundboard", "piano"] {
        Primary "" {
            "freq" "Frequency" / "Frequency" "Main resonant frequency.";
            "resonance" "Resonance" / "Resonance" "Sharpness of the resonance.";
            "size" "Size" / "Size" "Size of the body.";
            "bright" "Brightness" / "Brightness" "Brightness of the resonance.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "amplifier" Mixer "Amplifier" / "Amplifier"
    "Sets the level and position of a voice, with control by an envelope."
    ["amplifier", "vca", "level"] {
        Primary "" {
            "level" "Level" / "Level" "Output level. 100% is unchanged.";
            "pan" "Pan" / "Pan" "Stereo position.";
            "cv_bipolar" "Bipolar CV" / "Bipolar CV" "Let negative control values invert the signal.";
        }
    }
    "mixer" Mixer "Mixer" / "Mixer"
    "Sums up to eight inputs."
    ["mixer", "sum"] {
        Primary "" {
            "master" "Master level" / "Master" "Level of the sum.";
            "mute" "Mute" / "Mute" "Silence the output.";
            "limiter_enabled" "Limiter" / "Limiter" "Soft-limit the summed signal with a tanh curve.";
            "input_levels/*" "Input level" / "Level" "Level of this input.";
        }
    }
    "vector_mixer" Mixer "Vector mixer" / "Vector"
    "Crossfades four inputs from one position."
    ["vector", "mixer", "crossfade"] {
        Primary "" {
            "x" "X" / "X" "Position from left to right.";
            "y" "Y" / "Y" "Position from bottom to top.";
        }
    }
    "keyboard_panner" Spatial "Keyboard panner" / "Key panner"
    "Places each note in the stereo field by its key."
    ["panner", "stereo", "piano"] {
        Primary "" {
            "center" "Center note" / "Center" "MIDI note placed in the middle.";
            "spread" "Spread" / "Spread" "Width of the stereo field.";
            "curve" "Curve" / "Curve" "Bend of the position across the keys.";
            "invert" "Invert" / "Invert" "Swap left and right.";
        }
    }
    "spatial_panner" Spatial "Spatial panner" / "Spatial"
    "Places a voice in a room around the listener."
    ["panner", "spatial", "binaural", "reflections"] {
        Primary "Position" {
            "x" "X" / "X" "Offset from left to right.";
            "y" "Y" / "Y" "Offset from behind to in front.";
            "z" "Z" / "Z" "Offset from below to above.";
            "distance" "Distance" / "Distance" "How much of the offset applies.";
        }
        Primary "Level" {
            "direct_level" "Direct level" / "Direct" "Level of the direct sound.";
            "er_level" "Reflection level" / "Reflections" "Level of the early reflections.";
        }
        Advanced "Room" {
            "absorption" "Wall absorption" / "Absorption" "How much the walls absorb.";
            "air_absorption" "Air absorption" / "Air" "How much distance dulls the sound.";
            "diffusion" "Diffusion" / "Diffusion" "How much the reflections scatter.";
        }
    }
    "stereo_output" Output "Stereo output" / "Output"
    "Sends the voice out of the patch."
    ["output", "master", "stereo"] {
        Primary "" {
            "level" "Level" / "Level" "Output level.";
            "pan" "Pan" / "Pan" "Stereo position.";
            "mute" "Mute" / "Mute" "Silence the output.";
            "limiter_enabled" "Limiter" / "Limiter" "Limit the output softly.";
            "dither" "Dither" / "Dither" "Round to 24 bits and shape the error.";
        }
    }
    @Channel "level_meter" Analysis "Level meter" / "Meter"
    "Shows the level of a signal."
    ["meter", "level"] {
        Primary "" {
            "peak_hold" "Peak hold" / "Peak hold" "How long a peak stays shown.";
        }
    }
    @Channel "oscilloscope" Analysis "Oscilloscope" / "Scope"
    "Shows the waveform of a signal."
    ["scope", "waveform"] {
        Primary "" {
            "gain" "Gain" / "Gain" "Vertical zoom.";
            "time_scale" "Time scale" / "Time" "Horizontal zoom.";
            "trigger_level" "Trigger level" / "Trigger" "Level the display starts at.";
            "initially_frozen" "Start frozen" / "Start frozen" "Open with the display stopped.";
        }
    }
    "signal_monitor" Analysis "Signal monitor" / "Monitor"
    "Shows the waveform of a signal that passes through it."
    ["scope", "monitor"] {
        Primary "" {
            "gain" "Gain" / "Gain" "Vertical zoom.";
            "time_scale" "Time scale" / "Time" "Horizontal zoom.";
            "trigger_level" "Trigger level" / "Trigger" "Level the display starts at.";
            "initially_frozen" "Start frozen" / "Start frozen" "Open with the display stopped.";
        }
    }
    @Channel "spectrum_analyzer" Analysis "Spectrum analyzer" / "Spectrum"
    "Shows the spectrum of a signal."
    ["spectrum", "fft"] {
        Primary "" {
            "gain" "Gain" / "Gain" "Vertical zoom.";
        }
    }
};

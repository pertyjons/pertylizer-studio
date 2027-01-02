//! Effects for a channel, a return or the master.
use super::{ModulePresentation, table::modules};

pub(super) static MODULES: &[ModulePresentation] = modules! {
    Channel;
    "delay" Effect "Delay" / "Delay"
    "Repeats the signal, with a time for each channel."
    ["delay", "echo", "time"] {
        Primary "" {
            "mode" "Mode" / "Mode" "How the repeats move between the channels.";
            "time_left" "Left time" / "Left" "Delay of the left channel.";
            "time_right" "Right time" / "Right" "Delay of the right channel.";
            "feedback" "Feedback" / "Feedback" "How much of each repeat is repeated.";
            "high_cut" "Tone" / "Tone" "Cutoff frequency of the high cut on the repeats.";
            "mix" "Mix" / "Mix" "Balance between the input and the repeats.";
        }
        Advanced "Tempo" {
            "tempo_sync" "Tempo sync" / "Tempo sync" "Take the time from the tempo and the division.";
            "sync_division" "Sync division" / "Division" "Time between repeats in units of 1/64 beat when tempo sync is on.";
        }
    }
    "bbd_delay" Effect "BBD delay" / "BBD delay"
    "Repeats the signal like an analog bucket-brigade delay."
    ["delay", "analog", "time"] {
        Primary "" {
            "time" "Time" / "Time" "Time between repeats.";
            "feedback" "Feedback" / "Feedback" "How much of each repeat is repeated.";
            "tone" "Tone" / "Tone" "Brightness of the repeats.";
            "mix" "Mix" / "Mix" "Balance between the input and the repeats.";
        }
        Advanced "Character" {
            "wow_flutter" "Wow and flutter" / "Wow/flutter" "Depth of the analog wobble.";
            "clock_noise" "Clock noise" / "Clock noise" "Amount of clock noise.";
        }
    }
    "reverb" Effect "Reverb" / "Reverb"
    "Places the signal in a room."
    ["reverb", "space"] {
        Primary "" {
            "room_size" "Room size" / "Size" "Size of the room.";
            "decay" "Decay" / "Decay" "Length of the tail.";
            "damping" "Damping" / "Damping" "How quickly high frequencies die away.";
            "mix" "Mix" / "Mix" "Balance between the input and the room.";
        }
        Advanced "Detail" {
            "pre_delay" "Pre-delay" / "Pre-delay" "Time before the room is heard.";
            "diffusion" "Diffusion" / "Diffusion" "Density of the tail.";
            "low_cut" "Low cut" / "Low cut" "Frequency below which the tail is reduced.";
            "width" "Width" / "Width" "Stereo width of the tail.";
        }
    }
    "shimmer_reverb" Effect "Shimmer reverb" / "Shimmer"
    "Places the signal in a room whose tail rises in pitch."
    ["reverb", "shimmer"] {
        Primary "" {
            "room_size" "Room size" / "Size" "Size of the room.";
            "decay" "Decay" / "Decay" "Length of the tail.";
            "damping" "Damping" / "Damping" "How quickly high frequencies die away.";
            "mix" "Mix" / "Mix" "Balance between the input and the room.";
        }
        Primary "Shimmer" {
            "shimmer" "Shimmer" / "Amount" "How much of the tail is shifted in pitch.";
            "pitch" "Pitch" / "Pitch" "Shift of the tail in semitones.";
            "pre_delay" "Pre-delay" / "Pre-delay" "Time before the room is heard.";
        }
    }
    "reverse_gate_reverb" Effect "Reverse/gate reverb" / "Rev gate"
    "Captures the signal and plays it back reversed, gated or stuttered."
    ["reverse", "gate", "reverb"] {
        Primary "" {
            "mode" "Mode" / "Mode" "How the capture is played back.";
            "trigger" "Trigger" / "Trigger" "What starts a capture.";
            "window" "Window" / "Window" "Length of the capture.";
            "gate_time" "Gate time" / "Gate" "Length of the playback's envelope.";
            "threshold" "Threshold" / "Threshold" "Level that triggers a capture.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "convolver" Effect "Convolver" / "Convolver"
    "Places the signal in a generated or sampled impulse response."
    ["reverb", "convolution", "ir", "sample"] {
        Primary "" {
            "source" "Impulse response" / "Source" "Generated space or project WAV impulse response.";
            "decay" "Decay" / "Decay" "Trims the length of the response.";
            "brightness" "Brightness" / "Brightness" "High-frequency content of the response.";
            "pre_delay" "Pre-delay" / "Pre-delay" "Time before the response is heard.";
            "dynamic" "Dynamic" / "Dynamic" "How much loudness changes the response.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "granular_fx" Effect "Granular cloud" / "Granular FX"
    "Turns the signal into a cloud of grains."
    ["granular", "cloud"] {
        Primary "Grains" {
            "buffer" "Buffer" / "Buffer" "Length of the recording grains are cut from.";
            "position" "Position" / "Position" "How far back in the recording grains are read.";
            "grain_size" "Grain size" / "Size" "Length of each grain.";
            "density" "Density" / "Density" "How often grains start.";
            "mix" "Mix" / "Mix" "Balance between the input and the cloud.";
            "freeze" "Freeze" / "Freeze" "Stop recording and keep the buffer.";
        }
        Advanced "Variation" {
            "pos_spread" "Position spread" / "Position" "Random offset of each grain's position.";
            "pitch_spread" "Pitch spread" / "Pitch" "Random pitch variation of each grain.";
            "pan_spread" "Pan spread" / "Pan" "Random stereo position of each grain.";
        }
    }
    "chorus" Effect "Chorus" / "Chorus"
    "Thickens the signal with moving copies."
    ["chorus", "modulation"] {
        Primary "" {
            "rate" "Rate" / "Rate" "Speed of the movement.";
            "depth" "Depth" / "Depth" "Depth of the movement.";
            "voices" "Voices" / "Voices" "Number of copies.";
            "mix" "Mix" / "Mix" "Balance between the input and the copies.";
        }
    }
    "ensemble_chorus" Effect "Ensemble chorus" / "Ensemble"
    "Thickens the signal like an analog string ensemble."
    ["chorus", "ensemble", "analog"] {
        Primary "" {
            "rate" "Rate" / "Rate" "Speed of the movement.";
            "depth" "Depth" / "Depth" "Depth of the movement.";
            "voices" "Voices" / "Voices" "Number of copies.";
            "mix" "Mix" / "Mix" "Balance between the input and the copies.";
        }
        Advanced "Character" {
            "base_delay" "Base delay" / "Base delay" "Delay the movement is centered on.";
            "tone" "Tone" / "Tone" "Brightness of the copies.";
            "noise" "Noise" / "Noise" "Amount of clock noise.";
            "stereo_width" "Stereo width" / "Width" "Stereo width of the result.";
        }
    }
    "flanger" Effect "Flanger" / "Flanger"
    "Sweeps a comb filter through the signal."
    ["flanger", "modulation"] {
        Primary "" {
            "rate" "Rate" / "Rate" "Speed of the sweep.";
            "depth" "Depth" / "Depth" "Depth of the sweep.";
            "delay" "Delay" / "Delay" "Delay the sweep is centered on.";
            "feedback" "Feedback" / "Feedback" "Emphasis of the comb.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "phaser" Effect "Phaser" / "Phaser"
    "Sweeps notches through the signal."
    ["phaser", "modulation"] {
        Primary "" {
            "rate" "Rate" / "Rate" "Speed of the sweep.";
            "depth" "Depth" / "Depth" "Depth of the sweep.";
            "center_freq" "Center frequency" / "Center" "Frequency the sweep is centered on.";
            "feedback" "Feedback" / "Feedback" "Emphasis of the notches.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "univibe" Effect "Univibe" / "Univibe"
    "Sweeps the signal like a photocell phaser."
    ["univibe", "phaser", "modulation"] {
        Primary "" {
            "rate" "Rate" / "Rate" "Speed of the sweep.";
            "depth" "Depth" / "Depth" "Depth of the sweep.";
            "feedback" "Feedback" / "Feedback" "Emphasis of the sweep.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "distortion" Effect "Distortion" / "Distortion"
    "Distorts the signal with a selected algorithm."
    ["distortion", "overdrive"] {
        Primary "" {
            "mode" "Algorithm" / "Algorithm" "How the signal is distorted.";
            "drive" "Drive" / "Drive" "Amount of distortion.";
            "tone" "Tone" / "Tone" "Brightness after the distortion.";
            "bit_depth" "Bit depth" / "Bit depth" "Resolution of the bitcrush algorithm.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "waveshaper" Effect "Waveshaper" / "Waveshaper"
    "Bends the signal along a selected curve."
    ["waveshaper", "distortion"] {
        Primary "" {
            "curve" "Curve" / "Curve" "Curve the signal is bent along.";
            "drive" "Drive" / "Drive" "Gain before the curve.";
            "bias" "Bias" / "Bias" "Offset before the curve.";
            "symmetry" "Symmetry" / "Symmetry" "Balance between the positive and negative halves.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "audio_utility" Effect "Audio utility" / "Utility"
    "Adjusts gain, polarity, channel routing and DC offset."
    ["utility", "gain", "phase", "mono"] {
        Primary "" {
            "gain" "Gain" / "Gain" "Clean output level adjustment in decibels.";
            "channel_mode" "Channel mode" / "Channels" "How left and right channels are routed.";
            "invert_left" "Invert left" / "Inv L" "Flips the polarity of the left channel.";
            "invert_right" "Invert right" / "Inv R" "Flips the polarity of the right channel.";
            "swap_lr" "Swap L/R" / "Swap" "Exchanges the left and right channels.";
            "dc_block" "DC block" / "DC" "Removes sub-audible DC offset with a 10 Hz high-pass filter.";
        }
    }
    "compressor" Effect "Compressor" / "Compressor"
    "Evens out the dynamics of the signal."
    ["compressor", "dynamics"] {
        Primary "" {
            "threshold" "Threshold" / "Threshold" "Level above which the signal is reduced.";
            "ratio" "Ratio" / "Ratio" "How strongly the signal is reduced.";
            "knee" "Knee" / "Knee" "Width of the soft transition around the threshold.";
            "detector" "Detector" / "Detector" "Whether the level detector tracks instantaneous peaks or RMS energy.";
            "attack" "Attack" / "Attack" "How fast the reduction sets in.";
            "release" "Release" / "Release" "How fast the reduction lets go.";
            "makeup" "Makeup gain" / "Makeup" "Gain after the reduction.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
        Advanced "Sidechain" {
            "detector_source" "Detector source" / "Source" "Audio signal that drives the compressor detector.";
            "sidechain_filter" "Detector filter" / "Filter" "High-pass cutoff on the detector signal (20 Hz disables).";
        }
    }
    "noise_gate" Effect "Noise gate" / "Gate"
    "Attenuates the signal when it falls below a threshold."
    ["gate", "noise", "dynamics"] {
        Primary "" {
            "threshold" "Threshold" / "Threshold" "Level above which the gate opens.";
            "range" "Range" / "Range" "Maximum attenuation applied when the gate is closed.";
            "attack" "Attack" / "Attack" "How fast the gate opens.";
            "hold" "Hold" / "Hold" "Time the gate stays open after falling below the close threshold.";
            "release" "Release" / "Release" "How fast the gate closes.";
            "hysteresis" "Hysteresis" / "Hysteresis" "Margin below the threshold before the gate begins to close.";
        }
        Advanced "Sidechain" {
            "detector_source" "Detector source" / "Source" "Audio signal that keys the noise gate.";
        }
    }
    "limiter" Effect "Limiter" / "Limiter"
    "Keeps the signal below a ceiling."
    ["limiter", "dynamics"] {
        Primary "" {
            "ceiling" "Ceiling" / "Ceiling" "Highest output level.";
            "look_ahead" "Look-ahead" / "Look-ahead" "How far ahead peaks are found.";
            "release" "Release" / "Release" "How fast the reduction lets go.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "transient_shaper" Effect "Transient shaper" / "Transient"
    "Shapes the attack and the body of the signal separately."
    ["transient", "dynamics", "drums"] {
        Primary "" {
            "attack" "Attack" / "Attack" "Gain of the attack.";
            "sustain" "Sustain" / "Sustain" "Gain of the body and the tail.";
            "window" "Window" / "Window" "How fast attacks are detected.";
            "sensitivity" "Sensitivity" / "Sensitivity" "Strength of the whole effect.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "eq" Effect "Parametric EQ" / "EQ"
    "Six-band parametric equalizer with selectable filter shapes."
    ["eq", "filter"] {
        Primary "" {
            "output_trim" "Output trim" / "Output" "Overall gain trim after all six bands.";
        }
        Primary "Bands" {
            "bands/*/enabled" "Band enabled" / "On" "Turns this band on or off.";
            "bands/*/shape" "Band shape" / "Shape" "Filter topology of this band.";
            "bands/*/frequency" "Band frequency" / "Freq" "Center or corner frequency of this band.";
            "bands/*/gain" "Band gain" / "Gain" "Boost or cut of this band in decibels.";
            "bands/*/q" "Band Q" / "Q" "Sharpness or resonance of this band.";
        }
    }
    "tilt_eq" Effect "Tilt EQ" / "Tilt EQ"
    "Tilts the balance between low and high frequencies."
    ["eq", "tilt"] {
        Primary "" {
            "tilt" "Tilt" / "Tilt" "Negative is darker, positive is brighter.";
            "center_freq" "Center frequency" / "Center" "Frequency the balance tilts around.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "crossover_splitter" Effect "Crossover splitter" / "Crossover"
    "Splits the signal in two bands with separate gains."
    ["filter", "crossover"] {
        Primary "" {
            "frequency" "Crossover frequency" / "Frequency" "Frequency between the bands.";
            "low_gain" "Low gain" / "Low" "Gain of the low band.";
            "high_gain" "High gain" / "High" "Gain of the high band.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "mid_side" Effect "Mid/side" / "Mid/side"
    "Adjusts the middle and the sides of a stereo signal."
    ["stereo", "width"] {
        Primary "" {
            "mid_gain" "Mid gain" / "Mid" "Gain of the middle.";
            "side_gain" "Side gain" / "Side" "Gain of the sides.";
            "width" "Width" / "Width" "Stereo width.";
            "rotation" "Rotation" / "Rotation" "Rotation of the stereo field.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "frequency_shifter" Effect "Frequency shifter" / "Freq shift"
    "Shifts every frequency by the same number of hertz."
    ["frequency", "shifter", "spectral"] {
        Primary "" {
            "mode" "Mode" / "Mode" "Direction of the shift.";
            "shift" "Shift" / "Shift" "Amount of the shift.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "modal_resonator" Effect "Modal resonator" / "Modal"
    "Rings a bank of tuned resonators."
    ["resonator", "modal"] {
        Primary "" {
            "base_note" "Base note" / "Base note" "MIDI note of the lowest resonator.";
            "modes" "Modes" / "Modes" "Number of resonators.";
            "spread" "Spread" / "Spread" "How far the resonators are from harmonic.";
            "decay" "Decay" / "Decay" "How long the resonators ring.";
            "brightness" "Brightness" / "Brightness" "Strength of the high resonators.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
    "phase_vocoder" Effect "Phase vocoder" / "Phase voc"
    "Shifts the pitch of the signal or freezes its spectrum."
    ["spectral", "pitch", "freeze"] {
        Primary "" {
            "fft_size" "FFT size" / "FFT size" "Larger sizes resolve frequencies better.";
            "pitch_shift" "Pitch shift" / "Pitch" "Shift of the pitch.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
            "freeze" "Freeze" / "Freeze" "Hold the current spectrum.";
        }
    }
    "spectral_blur" Effect "Spectral blur" / "Blur"
    "Smears the signal across time and frequency."
    ["spectral", "blur"] {
        Primary "" {
            "fft_size" "FFT size" / "FFT size" "Larger sizes resolve frequencies better.";
            "blur_time" "Time blur" / "Time" "How much the signal is smeared over time.";
            "blur_freq" "Frequency blur" / "Frequency" "How much the signal is smeared over frequency.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
            "freeze" "Freeze" / "Freeze" "Hold the current spectrum.";
        }
    }
    "vocoder" Effect "LPC vocoder" / "Vocoder"
    "Filters the stereo carrier with an analyzed modulator spectrum."
    ["vocoder", "lpc", "spectral", "sidechain"] {
        Primary "" {
            "order" "Order" / "Order" "Detail of the analyzed spectrum.";
            "window_size" "Window size" / "Window" "Length of the analysis.";
            "detector_source" "Modulator source" / "Modulator" "Audio signal that drives the vocoder modulator analysis.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
        }
    }
};

//! Sources of sound.
use super::{ModulePresentation, table::modules};

pub(super) static MODULES: &[ModulePresentation] = modules! {
    Patch;
    "oscillator" Oscillator "Oscillator" / "Oscillator"
    "Generates a pitched waveform with unison, frequency modulation and glide."
    ["oscillator", "source", "unison", "fm"] {
        Primary "" {
            "waveform" "Waveform" / "Waveform" "Shape of one cycle.";
            "frequency" "Frequency" / "Frequency" "Frequency at the reference note.";
            "octave" "Transpose" / "Transpose" "Coarse tuning in semitones.";
            "detune" "Detune" / "Detune" "Fine tuning in cents.";
            "pulse_width" "Pulse width" / "Pulse width" "Share of the cycle a pulse spends high.";
            "level" "Level" / "Level" "Output level.";
            "phase" "Start phase" / "Phase" "Where in the cycle a note starts.";
        }
        Advanced "Unison" {
            "unison_voices" "Unison voices" / "Voices" "Number of stacked voices. One turns unison off.";
            "unison_detune" "Unison detune" / "Detune" "Pitch spread across the voices.";
            "unison_spread" "Unison spread" / "Spread" "Stereo spread across the voices.";
            "unison_phase_random" "Unison phase" / "Phase" "How much each voice's start phase is randomized.";
        }
        Advanced "Modulation" {
            "fm_mode" "FM mode" / "FM mode" "Whether frequency modulation follows pitch or hertz.";
            "fm_amount" "FM amount" / "FM" "Signed scaling of the frequency modulation input.";
            "cross_mod_amount" "Cross modulation" / "Cross mod" "Amount of cross modulation.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
            "anti_alias" "Anti-aliasing" / "Anti-alias" "How the waveform's edges are band-limited.";
        }
    }
    "math_oscillator" Oscillator "Math oscillator" / "Math osc"
    "Generates a waveform from a selected mathematical algorithm."
    ["oscillator", "math", "chaos", "fm"] {
        Primary "" {
            "algorithm" "Algorithm" / "Algorithm" "Formula that produces the waveform.";
            "param_a" "Parameter A" / "A" "First parameter. Its effect depends on the algorithm.";
            "param_b" "Parameter B" / "B" "Second parameter. Its effect depends on the algorithm.";
            "param_c" "Parameter C" / "C" "Third parameter. Its effect depends on the algorithm.";
            "frequency" "Frequency" / "Frequency" "Frequency at the reference note.";
            "level" "Level" / "Level" "Output level.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
    }
    "sub_oscillator" Oscillator "Sub oscillator" / "Sub osc"
    "Reinforces the bass with a waveform below the played note."
    ["oscillator", "sub", "bass"] {
        Primary "" {
            "waveform" "Waveform" / "Waveform" "Shape of one cycle.";
            "octave" "Octave" / "Octave" "How far below the played note it sounds.";
            "level" "Level" / "Level" "Output level.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
    }
    "wavetable_oscillator" Oscillator "Wavetable oscillator" / "Wavetable"
    "Scans through a built-in bank or custom PCM wavetable with band-limited warping."
    ["oscillator", "wavetable", "source", "sample"] {
        Primary "" {
            "source" "Source" / "Source" "Built-in wavetable bank or custom PCM wavetable.";
            "position" "Position" / "Position" "Where in the wavetable to read.";
            "warp_mode" "Warp mode" / "Warp" "Phase or amplitude warp applied to the cycle.";
            "warp_amount" "Warp amount" / "Amount" "Depth of the selected warp mode.";
            "octave" "Octave" / "Octave" "Transposition in octaves.";
            "detune" "Detune" / "Detune" "Fine tuning in cents.";
            "level" "Level" / "Level" "Output level.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
    }
    "noise" Oscillator "Noise" / "Noise"
    "Generates noise with a selected spectral color."
    ["noise", "source", "texture", "percussion"] {
        Primary "" {
            "noise_type" "Color" / "Color" "Spectral balance of the noise.";
            "level" "Level" / "Level" "Output level.";
        }
    }
    "additive_osc" Oscillator "Additive oscillator" / "Additive"
    "Builds a tone from a series of harmonics."
    ["oscillator", "additive", "spectral"] {
        Primary "Spectrum" {
            "brightness" "Brightness" / "Brightness" "Strength of the high harmonics.";
            "tilt" "Tilt" / "Tilt" "How quickly the harmonics fall away.";
            "odd_even" "Odd/even" / "Odd/even" "Balance between odd and even harmonics.";
            "stretch" "Stretch" / "Stretch" "How far the harmonics are pulled out of tune.";
            "randomize" "Randomize" / "Randomize" "Randomness of the harmonics' phases at note start.";
        }
        Primary "Output" {
            "level" "Level" / "Level" "Output level.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
    }
    "fractal_osc" Oscillator "Fractal oscillator" / "Fractal"
    "Builds a self-similar waveform from partials at a fixed ratio."
    ["oscillator", "fractal", "additive", "stereo"] {
        Primary "Spectrum" {
            "spacing" "Spacing" / "Spacing" "Frequency ratio between neighbouring partials.";
            "roughness" "Roughness" / "Roughness" "Strength of the higher partials.";
            "dispersion" "Dispersion" / "Dispersion" "Phase offset between partials.";
        }
        Primary "Output" {
            "spread" "Stereo spread" / "Spread" "Stereo separation of odd and even partials.";
            "level" "Level" / "Level" "Output level.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
    }
    "pad_synth" Oscillator "PADsynth" / "PADsynth"
    "Generates a wide, slowly moving pad from spread harmonics."
    ["oscillator", "pad", "padsynth"] {
        Primary "" {
            "base_freq" "Base frequency" / "Base" "Frequency the waveform is generated for.";
            "bandwidth" "Bandwidth" / "Bandwidth" "How far each harmonic is spread.";
            "tilt" "Tilt" / "Tilt" "How quickly the harmonics fall away.";
            "detune" "Detune" / "Detune" "Random frequency shift of each harmonic.";
            "level" "Level" / "Level" "Output level.";
        }
    }
    "granular_osc" Oscillator "Granular oscillator" / "Granular"
    "Builds a texture from many short grains of a waveform or project sample."
    ["oscillator", "granular", "texture", "sample"] {
        Primary "Grains" {
            "source" "Source" / "Source" "Built-in waveform or project sample grains are cut from.";
            "window" "Window" / "Window" "Loudness shape of each grain.";
            "grain_size" "Grain size" / "Size" "Length of each grain.";
            "density" "Density" / "Density" "How often grains start.";
            "position" "Position" / "Position" "Where in the source grains are read.";
            "level" "Level" / "Level" "Output level.";
            "freeze" "Freeze" / "Freeze" "Stop reading forward through the source.";
        }
        Advanced "Playback" {
            "pitch_tracking" "Pitch tracking" / "Track pitch" "Follow the played note instead of fixed root speed.";
            "direction" "Direction" / "Direction" "Playback direction of each grain.";
            "scan_rate" "Scan rate" / "Scan" "Speed and direction the playhead scans through the source.";
        }
        Advanced "Variation" {
            "pos_spread" "Position spread" / "Position" "Random offset of each grain's position.";
            "pitch_spread" "Pitch spread" / "Pitch" "Random pitch variation of each grain.";
            "pan_spread" "Pan spread" / "Pan" "Random stereo position of each grain.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
    }
    "sid_oscillator" Oscillator "SID oscillator" / "SID"
    "Generates the waveforms of the MOS 6581 and 8580 sound chips."
    ["oscillator", "sid", "chiptune", "c64"] {
        Primary "Waveform" {
            "triangle" "Triangle" / "Triangle" "Include the triangle waveform.";
            "sawtooth" "Sawtooth" / "Sawtooth" "Include the sawtooth waveform.";
            "pulse" "Pulse" / "Pulse" "Include the pulse waveform.";
            "noise" "Noise" / "Noise" "Include the noise waveform.";
            "pw_reg" "Pulse width register" / "Pulse width" "Raw pulse width. 2048 is a square wave.";
            "level" "Level" / "Level" "Output level.";
        }
        Primary "Pitch" {
            "track_pitch" "Track pitch" / "Track pitch" "Follow the played note. When off, the frequency register applies.";
            "freq_reg" "Frequency register" / "Frequency" "Raw frequency used when pitch tracking is off.";
            "glide_time" "Glide time" / "Glide" "Time taken to move between notes.";
        }
        Advanced "Chip" {
            "model" "Chip model" / "Model" "Chip whose waveforms and output curve are used.";
            "clock" "Clock" / "Clock" "Clock standard that maps the register to pitch.";
            "quality" "Quality" / "Quality" "How the chip clock is converted to the sample rate.";
            "ring_mod" "Ring modulation" / "Ring mod" "Let the ring input fold the triangle.";
            "hard_sync" "Hard sync" / "Hard sync" "Restart the cycle from the sync input.";
            "test" "Test" / "Test" "Hold the oscillator at zero and reload the noise.";
            "dc_block" "DC block" / "DC block" "Remove the constant offset of combined waveforms.";
            "noise_seed" "Noise seed" / "Noise seed" "State the noise generator starts from.";
        }
        Advanced "Sequence" {
            "seq_len" "Sequence length" / "Length" "Number of waveform steps. Zero turns the sequence off.";
            "seq_rate" "Sequence rate" / "Rate" "Driver frames each step lasts.";
            "seq_freq_mask" "Frequency mask" / "Freq mask" "Bit mask of the steps that set their own frequency.";
            "seq_loop" "Loop sequence" / "Loop" "Repeat the sequence instead of holding its last step.";
            "waveform_steps/*" "Step waveform" / "Waveform" "Waveform bits: 1 triangle, 2 sawtooth, 4 pulse, 8 noise.";
            "frequency_steps/*" "Step frequency" / "Frequency" "Frequency register for this step.";
        }
    }
    "la_synth" Oscillator "LA synth" / "LA synth"
    "Crossfades a generated attack into a sustained input."
    ["synthesis", "transient", "attack"] {
        Primary "" {
            "attack_type" "Attack type" / "Type" "Kind of transient.";
            "attack_time" "Attack time" / "Time" "Length of the transient.";
            "attack_level" "Attack level" / "Level" "Level of the transient.";
            "brightness" "Brightness" / "Brightness" "Brightness of the transient.";
            "x_fade_time" "Crossfade time" / "Crossfade" "Time taken to fade from the transient to the input.";
        }
    }
    "am_formant" Oscillator "AM formant" / "AM formant"
    "Generates vocal tones by amplitude modulation."
    ["formant", "vocal", "am"] {
        Primary "" {
            "vowel" "Vowel" / "Vowel" "Position between the vowels A, E, I, O and U.";
            "carrier_ratio" "Carrier ratio" / "Carrier" "Scales the formant frequencies.";
            "depth" "Depth" / "Depth" "Depth of the amplitude modulation.";
            "level" "Level" / "Level" "Output level.";
        }
    }
    "fof" Oscillator "FOF voice" / "FOF"
    "Sings with formant grains, alone or as a choir."
    ["voice", "vocal", "formant", "choir"] {
        Primary "Voice" {
            "vowel" "Vowel" / "Vowel" "Position between the vowels A, E, I, O and U.";
            "formant_shift" "Formant shift" / "Formant" "Length of the vocal tract. Higher is shorter and brighter.";
            "bandwidth" "Bandwidth" / "Bandwidth" "Width of the formants. 50% is natural.";
            "skirt" "Skirt" / "Skirt" "Softness of each grain's attack.";
            "breathiness" "Breathiness" / "Breath" "Amount of breath noise.";
            "level" "Level" / "Level" "Output level.";
        }
        Advanced "Vibrato" {
            "vibrato_rate" "Vibrato rate" / "Rate" "Speed of the vibrato.";
            "vibrato_depth" "Vibrato depth" / "Depth" "Pitch depth of the vibrato.";
        }
        Advanced "Choir" {
            "unison_voices" "Choir voices" / "Voices" "Number of singers.";
            "unison_detune" "Choir detune" / "Detune" "Pitch spread across the singers.";
            "unison_spread" "Choir spread" / "Spread" "Stereo width of the choir.";
        }
    }
    "voice_synth" Oscillator "Voice synth" / "Voice"
    "Sings with a glottal source and formants, alone or as a choir."
    ["voice", "vocal", "formant", "choir"] {
        Primary "Voice" {
            "vowel" "Vowel" / "Vowel" "Position between the vowels A, E, I, O and U.";
            "formant_shift" "Formant shift" / "Formant" "Length of the vocal tract. Higher is shorter and brighter.";
            "open_quotient" "Open quotient" / "Openness" "Low is pressed, high is soft and breathy.";
            "tilt" "Tilt" / "Tilt" "Low is bright, high is dark.";
            "breathiness" "Breathiness" / "Breath" "Amount of breath noise.";
            "level" "Level" / "Level" "Output level.";
        }
        Advanced "Vibrato" {
            "vibrato_rate" "Vibrato rate" / "Rate" "Speed of the vibrato.";
            "vibrato_depth" "Vibrato depth" / "Depth" "Pitch depth of the vibrato.";
        }
        Advanced "Choir" {
            "unison_voices" "Choir voices" / "Voices" "Number of singers.";
            "unison_detune" "Choir detune" / "Detune" "Pitch spread across the singers.";
            "unison_spread" "Choir spread" / "Spread" "Stereo width of the choir.";
        }
    }
    "vocal_tract" Oscillator "Vocal tract" / "Vocal tract"
    "Models a voice as a tube shaped by tongue, lips and nose."
    ["voice", "vocal", "waveguide", "physical"] {
        Primary "Articulation" {
            "tongue" "Tongue" / "Tongue" "Where the tube narrows, from throat to lips.";
            "constriction" "Constriction" / "Constriction" "How much the tube narrows.";
            "lips" "Lips" / "Lips" "Lip opening, from rounded to spread.";
            "nasality" "Nasality" / "Nasality" "How far the passage to the nose is open.";
        }
        Primary "Voice" {
            "length" "Tract length" / "Length" "From a short tract to a long, bass one.";
            "breathiness" "Breathiness" / "Breath" "Amount of breath noise.";
            "level" "Level" / "Level" "Output level.";
        }
    }
    "fm_synth" Oscillator "FM synth" / "FM synth"
    "Four-operator phase-modulation synthesizer with eight topologies and Op 4 feedback."
    ["fm", "pm", "dx", "operators", "synth"] {
        Primary "" {
            "algorithm" "Algorithm" / "Algo" "Selects which operators modulate each other and which feed the output.";
            "index" "Modulation index" / "Index" "Global phase-modulation depth in radians.";
            "feedback" "Op 4 feedback" / "Feedback" "Self-modulation amount on Operator 4.";
            "index_velocity" "Index velocity" / "Vel → Idx" "How strongly note velocity scales modulation index.";
            "level" "Output level" / "Output" "Master output level.";
            "glide_time" "Glide" / "Glide" "Portamento glide time between notes.";
        }
        Primary "Operators" {
            "ops/*/ratio" "Ratio" / "Ratio" "Harmonic frequency multiplier relative to note pitch.";
            "ops/*/detune" "Detune" / "Detune" "Fine pitch offset in cents.";
            "ops/*/level" "Operator level" / "Level" "Operator output or modulation level.";
            "ops/*/waveform" "Waveform" / "Wave" "Operator oscillator waveform.";
            "ops/*/attack" "Attack" / "Attack" "Operator envelope attack time.";
            "ops/*/decay" "Decay" / "Decay" "Operator envelope decay time.";
            "ops/*/sustain" "Sustain" / "Sustain" "Operator envelope sustain level.";
            "ops/*/release" "Release" / "Release" "Operator envelope release time.";
        }
    }
    "fooglers" Oscillator "Fooglers" / "Fooglers"
    "Makes unusual tones from a very short delay line."
    ["physical", "experimental", "delay"] {
        Primary "" {
            "tap1" "Tap 1" / "Tap 1" "First read position in the delay line.";
            "tap2" "Tap 2" / "Tap 2" "Second read position in the delay line.";
            "feedback" "Feedback" / "Feedback" "How long the tone sustains.";
            "damping" "Damping" / "Damping" "How quickly high frequencies die away.";
            "level" "Level" / "Level" "Output level.";
        }
    }
    "mechanical_noise" Oscillator "Mechanical noise" / "Mech noise"
    "Adds key clicks and other sounds of a mechanical action."
    ["noise", "mechanical", "click", "piano"] {
        Primary "" {
            "noise_type" "Type" / "Type" "Kind of mechanical sound.";
            "duration" "Duration" / "Duration" "Length of the burst.";
            "cutoff" "Cutoff" / "Cutoff" "Cutoff of the noise filter.";
            "level" "Level" / "Level" "Output level.";
            "vel_sens" "Velocity sensitivity" / "Velocity" "How much velocity affects the level.";
        }
    }
    "ring_mod" Oscillator "Ring modulator" / "Ring mod"
    "Multiplies the input with an internal carrier."
    ["ring", "modulation", "metallic"] {
        Primary "" {
            "carrier_wave" "Carrier wave" / "Carrier" "Waveform of the carrier.";
            "carrier_freq" "Carrier frequency" / "Frequency" "Frequency of the carrier.";
            "freq_ratio" "Frequency ratio" / "Ratio" "Multiplies the carrier frequency.";
            "mix" "Mix" / "Mix" "Balance between the input and the result.";
            "key_track" "Key tracking" / "Key track" "Let the carrier follow the played note.";
        }
    }
    "sampler" Sampler "Sampler" / "Sampler"
    "Plays recorded samples as an instrument."
    ["sampler", "source", "sample"] {
        Primary "" {
            "map" "Sample map" / "Sample map" "Samples and the keys that play them.";
            "play_mode" "Play mode" / "Mode" "How the sample responds to a held and released key.";
            "direction" "Direction" / "Direction" "Direction the sample is read in.";
            "level" "Level" / "Level" "Output level.";
            "start_offset" "Start offset" / "Start" "Where in the sample playback starts.";
            "fine_tune" "Fine tune" / "Fine tune" "Fine tuning in cents.";
            "velocity_sensitivity" "Velocity sensitivity" / "Velocity" "How much velocity affects the level.";
            "pitch_tracking" "Pitch tracking" / "Pitch tracking" "Follow the played note.";
        }
    }
    "audio_input" Sampler "Audio input" / "Audio input"
    "Brings a live recording input into the patch."
    ["input", "source", "live"] {
        Primary "" {
            "level" "Level" / "Level" "Input level.";
        }
    }
};

//! Sources of control signals.
use super::{ModulePresentation, table::modules};

pub(super) static MODULES: &[ModulePresentation] = modules! {
    Patch;
    "envelope" Envelope "Envelope" / "Envelope"
    "Shapes a note over time with attack, decay, sustain and release."
    ["envelope", "adsr"] {
        Primary "" {
            "attack" "Attack" / "Attack" "Time from silence to peak.";
            "decay" "Decay" / "Decay" "Time from peak to the sustain level.";
            "sustain" "Sustain" / "Sustain" "Level held while the key is down.";
            "release" "Release" / "Release" "Time from key release to silence.";
        }
        Advanced "Curves" {
            "attack_curve" "Attack curve" / "Attack" "Bend of the attack.";
            "decay_curve" "Decay curve" / "Decay" "Bend of the decay.";
            "release_curve" "Release curve" / "Release" "Bend of the release.";
        }
        Advanced "Response" {
            "time_scale" "Time scale" / "Time scale" "Multiplies attack, decay and release.";
            "velocity_sensitivity" "Velocity sensitivity" / "Velocity" "How much velocity scales the envelope.";
        }
    }
    "mseg" Envelope "Multi-segment envelope" / "MSEG"
    "Shapes a note over time with up to sixteen segments."
    ["envelope", "mseg", "modulation"] {
        Primary "" {
            "active_count" "Active segments" / "Segments" "Number of segments played.";
            "sustain_segment" "Sustain segment" / "Sustain at" "Segment held until the key is released.";
            "time_scale" "Time scale" / "Time scale" "Multiplies every segment's time.";
        }
        Primary "Loop" {
            "loop_enabled" "Loop" / "Loop" "Repeat the segments between loop start and loop end.";
            "loop_start" "Loop start" / "Start" "First segment of the loop.";
            "loop_end" "Loop end" / "End" "Last segment of the loop.";
        }
        Primary "Shape" {
            "segments/*/time" "Segment time" / "Time" "Duration of the segment.";
            "segments/*/level" "Segment level" / "Level" "Level the segment moves to.";
            "segments/*/curve" "Segment curve" / "Curve" "Bend of the segment.";
        }
    }
    "lfo" Modulator "Low-frequency oscillator" / "LFO"
    "Generates a repeating control signal for modulating parameters such as filter cutoff."
    ["lfo", "modulation"] {
        Primary "" {
            "waveform" "Waveform" / "Wave" "Shape of the modulation signal over one cycle, including seeded Sample & Hold and Smooth Random.";
            "rate" "Modulation rate" / "Rate" "Cycles per second when tempo sync is off. Zero holds stationary at the starting phase.";
            "depth" "Modulation depth" / "Depth" "Amount of modulation, from zero to full strength.";
            "phase" "Starting phase" / "Phase" "Starting position within one cycle, shown in degrees.";
            "sync_division" "Sync division" / "Div" "Length of one modulation cycle in beats (displayed in 1/64 beat steps) when tempo sync is on.";
            "tempo_sync" "Tempo sync" / "Sync" "Synchronize the modulation cycle to the transport tempo and sync division.";
            "retrigger" "Retrigger" / "Retrig" "Restart the LFO cycle at each voice note assignment.";
            "seed" "Seed" / "Seed" "Deterministic seed for random LFO waveforms (Sample & Hold and Smooth Random).";
        }
    }
    "drift_generator" Modulator "Drift generator" / "Drift"
    "Generates a slow random signal for analog-style drift."
    ["drift", "modulation", "random"] {
        Primary "" {
            "rate" "Rate" / "Rate" "How fast the signal wanders.";
            "depth" "Depth" / "Depth" "Strength of the signal.";
            "smoothness" "Smoothness" / "Smooth" "How gently it moves between values.";
            "seed" "Seed" / "Seed" "Deterministic seed for the random drift trajectory.";
        }
    }
    "chaotic_osc" Modulator "Chaotic oscillator" / "Chaos"
    "Generates complex modulation from a chaotic system."
    ["chaos", "modulation", "random"] {
        Primary "" {
            "system" "System" / "System" "Chaotic system to follow.";
            "rate" "Rate" / "Rate" "Speed the system runs at.";
            "chaos" "Chaos" / "Chaos" "Low is periodic, high is chaotic.";
            "depth" "Depth" / "Depth" "Strength of the signal.";
        }
    }
    "kinetic_modulator" Modulator "Kinetic modulator" / "Kinetic"
    "Sweeps a control signal along an easing curve."
    ["modulation", "kinetic", "easing"] {
        Primary "" {
            "curve" "Curve" / "Curve" "Easing curve of the sweep.";
            "loop_mode" "Loop mode" / "Loop" "What happens at the end of the sweep.";
            "duration" "Duration" / "Duration" "Length of one sweep.";
            "overshoot" "Overshoot" / "Overshoot" "How far back and elastic curves overshoot.";
            "bipolar" "Bipolar" / "Bipolar" "Sweep below as well as above zero.";
            "retrigger" "Retrigger" / "Retrigger" "Restart the sweep at each gate.";
        }
    }
    "euclidean" Modulator "Euclidean sequencer" / "Euclidean"
    "Spreads a number of pulses evenly over a pattern."
    ["euclidean", "generative", "sequencer"] {
        Primary "" {
            "steps" "Steps" / "Steps" "Number of steps in the pattern.";
            "pulses" "Pulses" / "Pulses" "Number of steps that play.";
            "rotation" "Rotation" / "Rotation" "How far the pattern is rotated.";
            "swing" "Swing" / "Swing" "Amount of swing.";
        }
    }
    "random_gates" Modulator "Random gates" / "Gates"
    "Generates gates by chance, alone or in bursts."
    ["random", "generative", "gates"] {
        Primary "" {
            "density" "Density" / "Density" "Chance of a gate on each step.";
            "burst" "Burst" / "Burst" "Chance that a gate becomes a burst.";
            "gate_len" "Gate length" / "Length" "How long each gate stays open.";
            "seed" "Seed" / "Seed" "Seed of the random sequence.";
        }
    }
    "turing_machine" Modulator "Turing machine" / "Turing"
    "Generates evolving melodies from a shift register."
    ["turing", "generative", "random"] {
        Primary "" {
            "scale" "Scale" / "Scale" "Scale the pitches are fitted to.";
            "length" "Length" / "Length" "Number of bits in the register.";
            "mutation" "Mutation" / "Mutation" "Low locks the melody, high makes it random.";
            "range" "Range" / "Range" "Pitch range of the melody.";
        }
    }
    "slew_limiter" Modulator "Slew limiter" / "Slew"
    "Smooths abrupt control changes with separate rise and fall times."
    ["slew", "glide", "portamento", "cv", "utility"] {
        Primary "" {
            "rise" "Rise time" / "Rise" "Time to rise toward a higher value.";
            "fall" "Fall time" / "Fall" "Time to fall toward a lower value (follows rise when linked).";
            "link" "Link rise & fall" / "Link" "Lock fall time to rise time.";
            "shape" "Curve shape" / "Shape" "Linear ramp or analog RC exponential response.";
        }
    }
    "sample_hold" Modulator "Sample & Hold" / "S&H"
    "Captures and holds a control signal or internal random value on each trigger."
    ["sample", "hold", "random", "cv", "utility"] {
        Primary "" {
            "source" "Input source" / "Source" "Sample the external input socket or internal deterministic noise.";
            "mode" "Hold mode" / "Mode" "Sample on trigger rising edge or track continuously while trigger is high.";
            "slew" "Output slew" / "Slew" "Optional smoothing time applied to stepped output transitions.";
            "seed" "Seed" / "Seed" "Deterministic seed for internal Noise mode.";
        }
    }
    "clock_divider" Modulator "Clock divider" / "Divider"
    "Divides an incoming clock or trigger train by an integer factor."
    ["clock", "divider", "rhythm", "gate", "utility"] {
        Primary "" {
            "factor" "Divide factor" / "Divide" "Emit one output gate for every N incoming clock edges.";
            "phase" "Phase offset" / "Phase" "Step offset within the division cycle before firing.";
            "pulse_width" "Pulse width" / "Width" "Output gate duration as a fraction of the divided period.";
        }
    }
    "attenuverter" Modulator "Attenuverter" / "Atten"
    "Scales, inverts, offsets, and optionally clamps a control signal."
    ["attenuverter", "scale", "offset", "invert", "cv", "utility"] {
        Primary "" {
            "scale" "Scale" / "Scale" "Bipolar gain multiplier from -2x (inverted) to +2x.";
            "offset" "Offset" / "Offset" "Constant DC offset added after scaling.";
            "clamp" "Clamp ±1" / "Clamp" "Limit output to the normalized [-1, +1] range.";
        }
    }
    "envelope_follower" Modulator "Envelope follower" / "Follower"
    "Turns the loudness of its input into a control signal."
    ["envelope", "follower", "dynamics"] {
        Primary "" {
            "attack" "Attack" / "Attack" "How fast the signal rises.";
            "release" "Release" / "Release" "How fast the signal falls.";
            "sensitivity" "Sensitivity" / "Sensitivity" "Gain of the signal.";
        }
    }
    "beat_detector" Modulator "Beat detector" / "Beats"
    "Opens a gate at each beat in its input."
    ["beat", "detector", "analysis"] {
        Primary "" {
            "sensitivity" "Sensitivity" / "Sensitivity" "How easily a beat is detected.";
            "hold_time" "Hold time" / "Hold" "How long the gate stays open.";
            "filter_freq" "Filter frequency" / "Filter" "Cutoff of the detector's smoothing filter.";
        }
    }
    "pitch_tracker" Modulator "Pitch tracker" / "Pitch"
    "Turns the pitch of its input into a control signal and a gate."
    ["pitch", "tracker", "cv"] {
        Primary "" {
            "min_freq" "Lowest frequency" / "Lowest" "Lowest pitch to look for.";
            "max_freq" "Highest frequency" / "Highest" "Highest pitch to look for.";
            "sensitivity" "Sensitivity" / "Sensitivity" "How sure the detection must be to open the gate.";
            "smoothing" "Smoothing" / "Smoothing" "How much the signal is smoothed.";
        }
    }
    "mod_matrix" Utility "Modulation matrix" / "Mod matrix"
    "Routes modulation sources to parameters."
    ["modulation", "routing", "matrix"] {
        Primary "" {
            "slots/*/source" "Slot source" / "Source" "Signal that modulates.";
            "slots/*/destination" "Slot destination" / "Destination" "Parameter that is modulated.";
            "slots/*/amount" "Slot amount" / "Amount" "Signed strength of the route.";
            "slots/*/enabled" "Slot enabled" / "On" "Whether the route applies.";
        }
    }
    "script" Utility "YAMS script" / "Script"
    "Runs a YAMS program. Its declaration supplies the parameters."
    ["script", "yams", "code"] {}
};

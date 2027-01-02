//! Note Grid uses the same presentation model as instrument cards. Its catalogue
//! has its own namespace because Script and Envelope have different contracts.
use super::{ModulePresentation, table::modules};
use crate::note_grid::NoteGridConfig;

mod presets;
pub use presets::creation_presets;

/// All Note Grid types in palette order. These are never DSP factory entries.
pub static MODULES: &[ModulePresentation] = modules! {
    Grid;
    "scale_quantize" Utility "Scale Quantize" / "Scale Quantize"
    "Moves each incoming note to the nearest enabled pitch." ["pitch", "scale"] {
        Primary "" {
            "root" "Root note" / "Root" "Pitch class from C to B.";
            "mask" "Scale mask" / "Scale" "Enable semitones above the root. An empty scale keeps the input pitch.";
        }
    }
    "chord" Utility "Chord" / "Chord"
    "Builds a chord from chromatic semitone or diatonic scale-degree offsets." ["pitch", "harmony", "strum"] {
        Primary "" {
            "mode" "Interval mode" / "Mode" "Treat offsets as chromatic semitones or diatonic scale degrees.";
            "intervals" "Intervals" / "Intervals" "Ordered offsets including any inactive tones.";
            "selection" "Active intervals" / "Tones" "Use the whole bank or its first requested number of tones.";
            "inversion" "Inversion" / "Invert" "Shift lowest or highest chord voices by octaves.";
            "strum" "Strum spacing" / "Strum" "Ticks between successive tones. Zero plays the chord together.";
            "direction" "Strum direction" / "Direction" "Start at the lowest or highest pitch.";
            "out_of_range" "Out of range" / "Range" "Clamp, drop, or octave-fold notes outside MIDI 0–127.";
        }
        Advanced "Diatonic scale" {
            "root" "Scale root" / "Root" "Pitch class from C to B used in diatonic mode.";
            "mask" "Scale mask" / "Scale" "Enabled semitones above the root used in diatonic mode.";
        }
    }
    "transpose" Utility "Transpose" / "Transpose"
    "Shifts incoming note pitches by semitones or octaves." ["pitch", "transpose", "octave"] {
        Primary "" {
            "semitones" "Semitones" / "Semitones" "Signed pitch shift from -48 to +48 semitones.";
            "out_of_range" "Out of range" / "Range" "Clamp, drop, or octave-fold notes outside MIDI 0–127.";
        }
    }
    "note_filter" Utility "Note Filter" / "Filter"
    "Passes or rejects notes by MIDI key and velocity window." ["filter", "key", "velocity", "split"] {
        Primary "" {
            "min_key" "Minimum key" / "Min key" "Lowest MIDI note number passed by the window.";
            "max_key" "Maximum key" / "Max key" "Highest MIDI note number passed by the window.";
            "min_velocity" "Minimum velocity" / "Min vel" "Lowest normalized velocity passed by the window.";
            "max_velocity" "Maximum velocity" / "Max vel" "Highest normalized velocity passed by the window.";
            "invert" "Invert window" / "Invert" "Reject notes inside the window and pass notes outside it.";
        }
    }
    "velocity_mapper" Utility "Velocity Mapper" / "Vel Map"
    "Scales, shapes, inverts, or fixes incoming note velocity." ["velocity", "dynamics", "curve"] {
        Primary "" {
            "mode" "Mapping mode" / "Mode" "Scale into min–max, invert velocity, or output a fixed level.";
            "min" "Minimum velocity" / "Min" "Output velocity at the bottom of the mapped range.";
            "max" "Maximum velocity" / "Max" "Output velocity at the top of the mapped range.";
            "curve" "Response curve" / "Curve" "Shapes velocity response: positive lifts soft notes, negative emphasizes hard notes (0 = linear).";
            "fixed" "Fixed velocity" / "Fixed" "Constant output velocity used in fixed mode.";
        }
    }
    "note_length" Utility "Note Length" / "Length"
    "Sets, scales, or clamps note durations in ticks." ["timing", "gate", "duration"] {
        Primary "" {
            "mode" "Length mode" / "Mode" "Set a fixed length (including open notes), scale, or clamp finite durations.";
            "fixed" "Fixed length" / "Fixed" "Duration in ticks assigned in fixed mode.";
            "scale" "Scale factor" / "Scale" "Multiplier applied to finite note durations in scale mode.";
            "min" "Minimum length" / "Min" "Lower duration bound in clamp mode (unordered min/max are clamped to their ordered span).";
            "max" "Maximum length" / "Max" "Upper duration bound in clamp mode (unordered min/max are clamped to their ordered span).";
        }
    }
    "arpeggiator" Utility "Arpeggiator" / "Arpeggiator"
    "Plays the held notes in a repeating pattern." ["pitch", "rhythm", "arp"] {
        Primary "" {
            "mode" "Play order" / "Mode" "Choose the order of held notes or use custom offsets.";
            "rate" "Step rate" / "Rate" "A beat division, ticks per step or millihertz.";
            "octaves" "Octave span" / "Octaves" "Number of octaves from one to four.";
            "gate" "Gate length" / "Gate" "Fraction of a step for which a note sounds.";
            "swing" "Swing amount" / "Swing" "Delay alternating steps.";
            "velocity" "Velocity mode" / "Velocity" "Keep played velocities or apply a ramp.";
            "custom" "Custom offsets" / "Offsets" "Ordered semitone offsets for custom mode.";
        }
        Advanced "Playback" {
            "latch" "Latch" / "Latch" "Hold the chord after key release.";
            "legato" "Legato" / "Legato" "Connect successive steps.";
            "continuous_phase" "Continuous phase" / "Phase" "Keep the step clock running between chords.";
        }
    }
    "humanize" Utility "Humanize" / "Humanize"
    "Varies velocity and note length using seeded draws." ["velocity", "timing", "random"] {
        Primary "" {
            "velocity" "Velocity variation" / "Velocity" "Amount of variation in attack velocity.";
            "gate" "Gate variation" / "Gate" "Amount of variation in finite note lengths.";
            "seed" "Random seed" / "Seed" "Local seed for reproducible variation.";
        }
    }
    "euclidean" Utility "Euclidean" / "Euclidean"
    "Generates evenly distributed pulses without upstream notes." ["generator", "rhythm"] {
        Primary "" {
            "steps" "Steps per cycle" / "Steps" "Number of positions in the cycle.";
            "pulses" "Pulse count" / "Pulses" "Requested hits, limited in use by the step count.";
            "rotation" "Rotation" / "Rotate" "Shift the pattern by this many steps.";
            "step_length" "Step length" / "Length" "Ticks per position.";
            "pitch" "Note pitch" / "Pitch" "MIDI note number from 0 to 127.";
            "velocity" "Note velocity" / "Velocity" "Normalized velocity of generated notes.";
        }
    }
    "probability_gate" Utility "Probability Gate" / "Probability Gate"
    "Passes or rejects each note using a seeded draw." ["probability", "random"] {
        Primary "" {
            "probability" "Pass probability" / "Chance" "A connected threshold replaces this value at each onset.";
            "seed" "Random seed" / "Seed" "Local seed for reproducible draws.";
        }
    }
    "note_lfo" Modulator "Note LFO" / "Note LFO"
    "Produces a periodic control value sampled at note onsets." ["control", "lfo"] {
        Primary "" {
            "shape" "Waveform" / "Shape" "Choose sine, triangle, saw or square.";
            "period" "Cycle length" / "Period" "Ticks per cycle.";
            "phase" "Start phase" / "Phase" "Initial position as a fraction of a cycle.";
            "depth" "Depth" / "Depth" "Scale the output level.";
        }
    }
    "step_lfo" Modulator "Step LFO" / "Step LFO"
    "Repeats a sequence of control levels." ["control", "steps"] {
        Primary "" {
            "steps" "Step levels" / "Levels" "Ordered normalized levels sampled by the destination.";
            "step_length" "Step length" / "Length" "Ticks per level.";
        }
    }
    "envelope" Envelope "Note Envelope" / "Note Envelope"
    "Retriggers an attack and decay curve on note onsets." ["control", "envelope"] {
        Primary "" {
            "attack" "Attack time" / "Attack" "Ticks from zero to peak.";
            "decay" "Decay time" / "Decay" "Ticks from peak to zero.";
            "peak" "Peak level" / "Peak" "Normalized level at the end of attack.";
            "trigger" "Trigger source" / "Trigger" "Use raw note onsets or the final stream. Check execution support before playback.";
        }
    }
    "script" Utility "Script" / "Script"
    "Transforms each incoming note with a note-event script." ["yams", "script"] {
        Primary "" {
            "source" "Script source" / "Source" "Note-event program with four optional control inputs.";
        }
    }
    "delay" Effect "Delay / Echo" / "Delay / Echo"
    "Adds delayed copies of each incoming note." ["timing", "echo"] {
        Primary "" {
            "delay" "Echo spacing" / "Delay" "Echo spacing from 0 to 7680 ticks. Zero leaves only the original.";
            "repeats" "Echo count" / "Repeats" "Up to sixteen echoes are rendered.";
            "feedback" "Echo feedback" / "Feedback" "Velocity multiplier for each successive echo.";
        }
    }
    "ratchet" Effect "Ratchet" / "Ratchet"
    "Retriggers a note at evenly spaced subdivisions." ["timing", "roll"] {
        Primary "" {
            "step_length" "Subdivision length" / "Length" "Ticks between retriggers.";
            "count" "Subdivision count" / "Count" "Number of attacks including the original.";
            "decay" "Velocity decay" / "Decay" "Velocity multiplier for each successive attack.";
        }
    }
};

/// Resolve a typed configuration without serializing its values or compiling Script.
#[must_use]
pub fn module(config: &NoteGridConfig) -> Option<&'static ModulePresentation> {
    use NoteGridConfig as C;
    let key = match config {
        C::ScaleQuantize { .. } => "scale_quantize",
        C::Chord { .. } => "chord",
        C::Transpose { .. } => "transpose",
        C::NoteFilter { .. } => "note_filter",
        C::VelocityMapper { .. } => "velocity_mapper",
        C::NoteLength { .. } => "note_length",
        C::Arpeggiator(_) => "arpeggiator",
        C::Humanize { .. } => "humanize",
        C::Euclidean { .. } => "euclidean",
        C::ProbabilityGate { .. } => "probability_gate",
        C::NoteLfo { .. } => "note_lfo",
        C::StepLfo { .. } => "step_lfo",
        C::Envelope { .. } => "envelope",
        C::Script { .. } => "script",
        C::Delay { .. } => "delay",
        C::Ratchet { .. } => "ratchet",
    };
    MODULES.iter().find(|item| item.variant == key)
}

#[cfg(test)]
mod tests;

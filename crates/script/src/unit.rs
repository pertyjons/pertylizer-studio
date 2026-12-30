//! Script interface types: display units, audio input channels, note fields,
//! and user-declared `param` knob metadata.

/// Display unit for a YAMS `param … unit <token>` declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParameterUnit {
    None,
    Hertz,
    Decibels,
    Percent,
    Milliseconds,
    Seconds,
    Semitones,
    Cents,
    Octaves,
    Beats,
    BeatsPerMinute,
    Samples,
    Ratio,
}

impl ParameterUnit {
    /// Map a lowercase token to a unit, returning [`Self::None`] for anything
    /// unrecognized. Used by the YAMS `param … unit <token>` clause, so it stays
    /// forward-compatible (an unknown token is simply unitless, not an error).
    #[must_use]
    pub fn from_token(token: &str) -> Self {
        match token {
            "hz" => Self::Hertz,
            "db" => Self::Decibels,
            "percent" | "pct" => Self::Percent,
            "ms" => Self::Milliseconds,
            "s" | "sec" => Self::Seconds,
            "st" | "semitones" => Self::Semitones,
            "cents" => Self::Cents,
            "oct" | "octaves" => Self::Octaves,
            "beats" => Self::Beats,
            "bpm" => Self::BeatsPerMinute,
            "samples" => Self::Samples,
            "ratio" => Self::Ratio,
            _ => Self::None,
        }
    }

    /// Canonical lowercase `unit <token>` spelling for `yamsfmt`, or `None` for
    /// [`Self::None`].
    #[must_use]
    pub const fn canonical_token(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Hertz => Some("hz"),
            Self::Decibels => Some("db"),
            Self::Percent => Some("percent"),
            Self::Milliseconds => Some("ms"),
            Self::Seconds => Some("s"),
            Self::Semitones => Some("st"),
            Self::Cents => Some("cents"),
            Self::Octaves => Some("oct"),
            Self::Beats => Some("beats"),
            Self::BeatsPerMinute => Some("bpm"),
            Self::Samples => Some("samples"),
            Self::Ratio => Some("ratio"),
        }
    }

    /// Get the unit suffix string.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Hertz => " Hz",
            Self::Decibels => " dB",
            Self::Percent => "%",
            Self::Milliseconds => " ms",
            Self::Seconds => " s",
            Self::Semitones => " st",
            Self::Cents => " ct",
            Self::Octaves => " oct",
            Self::Beats => " beats",
            Self::BeatsPerMinute => " BPM",
            Self::Samples => " smp",
            Self::Ratio => ":1",
        }
    }

    /// Format a value with this unit for display.
    #[must_use]
    pub fn format(self, value: f32) -> String {
        match self {
            Self::Hertz => {
                if value >= 1000.0 {
                    format!("{:.2} kHz", value / 1000.0)
                } else {
                    format!("{:.1} Hz", value)
                }
            }
            Self::Decibels => format!("{:.1} dB", value),
            Self::Percent => format!("{:.0}%", value * 100.0),
            Self::Milliseconds => format!("{:.1} ms", value),
            Self::Seconds => format!("{:.2} s", value),
            Self::Semitones => format!("{:.0} st", value),
            Self::Cents => format!("{:.0} ct", value),
            Self::Octaves => format!("{:.1} oct", value),
            Self::Beats => format!("{:.1} beats", value),
            Self::BeatsPerMinute => format!("{:.0} BPM", value),
            Self::Samples => format!("{:.0} smp", value),
            Self::Ratio => format!("{:.1}:1", value),
            Self::None => format!("{:.2}", value),
        }
    }
}

/// Which audio input channel a per-sample source register reads. Mono `in`
/// aliases the left channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioInputChannel {
    /// `in` / `in_l` — the left (or mono) audio input.
    Left,
    /// `in_r` — the right audio input.
    Right,
}

/// One incoming-note field a `note_event`-dialect script reads. The note-graph
/// consumer fills the matching source register from the note event before
/// [`crate::CompiledScript::eval_note_portable`]; the mirror of the compiler's
/// `note_field` resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteField {
    /// `note_pitch` — the raw MIDI note number (0–127) of the source note,
    /// matching `mtof`'s convention.
    Pitch,
    /// `note_vel` — the source note's velocity, `0..1`.
    Vel,
    /// `note_dur` — the source note's duration in ticks. The consumer passes a
    /// `-1` sentinel for a note with no fixed duration ("plays until cut").
    Dur,
    /// `tick` — the current transport position in ticks.
    Tick,
}

/// One user-declared `param` knob from a script's header (`param drive = 0.5
/// [0, 1] "Drive" "tooltip"`). Read off-thread to build descriptors and bind
/// parameter slots; never mutated on the audio thread.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptParamDecl {
    /// Declared knob identifier — the in-script name and cross-script address.
    pub name: String,
    /// Default value: the knob's initial position and its range default.
    pub default: f32,
    /// Range minimum (default `0.0` when no `[min, max]` is given).
    pub min: f32,
    /// Range maximum (default `1.0` when no `[min, max]` is given).
    pub max: f32,
    /// Optional display label (falls back to the identifier when absent).
    pub label: Option<String>,
    /// Optional tooltip shown on hover.
    pub tooltip: Option<String>,
    /// Display unit (drives the knob's value suffix); `None` when unset.
    pub unit: ParameterUnit,
}

impl ScriptParamDecl {
    /// Borrow the declared parameter identifier.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

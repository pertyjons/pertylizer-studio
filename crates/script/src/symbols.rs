//! The predefined-identifier and built-in-function tables.
//!
//! These define the single namespace shared by everything the author can name
//! (decision #5): macros, context vars, constants, and functions. A `src`/`let`
//! name that collides with any of them is a compile error ([`is_reserved`]).

use crate::bytecode::Builtin;
use crate::unit::{AudioInputChannel, NoteField};

/// A per-voice macro input — always in scope, never bound with `src`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Macro {
    Velocity,
    ModWheel,
    Aftertouch,
    PitchBend,
    Note,
    PolyAt,
}

/// A per-voice context input filled by the engine each block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    Gate,
    GateOn,
    Age,
    /// Control rate in Hz (`sample_rate / block_size`), *not* the audio sample
    /// rate. Drives time-based stateful math; supplied as an input rather than a
    /// constant because it depends on the device sample rate.
    Cr,
    /// Audio sample rate in Hz (the device / render rate). `sr / cr` is the
    /// block size; an audio-rate script uses it to stay portable across rates
    /// instead of hardcoding one. Supplied as an input for the same reason as
    /// [`Self::Cr`].
    Sr,
    /// The voice's current playing frequency in Hz — glide, pitch bend, and
    /// per-note vibrato included. Lets a scripted oscillator track the note
    /// (`phasor(note_hz)`) instead of `mtof(note)`, which sees only the raw
    /// note number and ignores bend/glide.
    NoteHz,
    /// Absolute transport position in beats (e.g. `sin(beat * tau)` is a
    /// tempo-locked sine). Grows unbounded while playing.
    Beat,
    /// Phase within the current bar, `0..1` (4/4). Wraps every bar.
    BarPhase,
    /// Transport tempo in BPM (e.g. `tempo / 60` is beats per second).
    Tempo,
    /// `1.0` while the transport is running, else `0.0`.
    Playing,
    /// `1.0` only at sample 0 of the note (audio-rate one-shot init). Resolved
    /// only in audio-rate scripts; not offered in the control-script picker.
    FirstSample,
}

/// A stateful built-in that carries per-voice register state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stateful {
    Lag,
    Slew,
    Sah,
    Accum,
    Delta,
    Phasor,
    Edge,
    Counter,
    Rand,
    White,
    RandSmooth,
    Pulse,
    Z1,
    DcBlock,
}

impl Stateful {
    /// Number of persistent state cells this op needs, given how many arguments
    /// the call site passed. Most ops are fixed, but the synced overloads of
    /// `phasor`/`accum` allocate a second cell to remember the previous block's
    /// sync/reset value for edge detection (the 1-arg forms stay at one cell).
    #[must_use]
    pub fn state_cells(self, n_args: usize) -> u16 {
        match self {
            Self::Sah | Self::Counter | Self::DcBlock => 2,
            // Synced overload (rate/x + sync/reset) needs phase/sum + prev-trig.
            Self::Accum | Self::Phasor => {
                if n_args >= 2 {
                    2
                } else {
                    1
                }
            }
            Self::Lag | Self::Slew | Self::Delta | Self::Edge | Self::Pulse | Self::Z1 => 1,
            // Interpolated value noise: phase + segment start + segment target.
            Self::RandSmooth => 3,
            Self::Rand | Self::White => 0,
        }
    }
}

/// What a function name resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnKind {
    Stateless(Builtin),
    Stateful(Stateful),
}

/// A resolved function and its arity bounds. Use [`FnSpec::accepts_arity`] for overloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FnSpec {
    pub kind: FnKind,
    pub min_arity: usize,
    pub max_arity: usize,
}

impl FnSpec {
    const fn stateless(builtin: Builtin) -> Self {
        Self {
            kind: FnKind::Stateless(builtin),
            min_arity: builtin.arity(),
            max_arity: builtin.arity(),
        }
    }

    const fn stateful(op: Stateful, min_arity: usize, max_arity: usize) -> Self {
        Self {
            kind: FnKind::Stateful(op),
            min_arity,
            max_arity,
        }
    }

    #[must_use]
    pub fn accepts_arity(self, count: usize) -> bool {
        (self.min_arity..=self.max_arity).contains(&count)
            && !(self.kind == FnKind::Stateful(Stateful::Rand) && count == 1)
    }
}

/// Every macro identifier paired with a friendly label, for editor "select
/// input" pickers. Kept beside [`macro_from_name`] so a new macro is added in
/// both places — `macro_catalog_resolves` asserts every entry resolves.
pub const MACRO_CATALOG: &[(&str, &str)] = &[
    ("velocity", "Velocity"),
    ("mod_wheel", "Mod Wheel"),
    ("aftertouch", "Aftertouch"),
    ("pitch_bend", "Pitch Bend"),
    ("note", "Note number"),
    ("poly_at", "Poly Aftertouch"),
];

/// Every context-variable identifier paired with a friendly label, for editor
/// "select input" pickers. Kept beside [`context_from_name`] — see
/// `context_catalog_resolves`.
pub const CONTEXT_CATALOG: &[(&str, &str)] = &[
    ("gate", "Gate (0/1)"),
    ("gate_on", "Gate note-on edge"),
    ("age", "Voice age (s)"),
    ("cr", "Control rate (Hz)"),
    ("sr", "Sample rate (Hz)"),
    ("note_hz", "Note frequency (Hz)"),
    ("beat", "Transport beat"),
    ("bar_phase", "Bar phase (0..1)"),
    ("tempo", "Tempo (BPM)"),
    ("playing", "Transport playing"),
];

/// Resolve a macro name.
#[must_use]
pub fn macro_from_name(name: &str) -> Option<Macro> {
    Some(match name {
        "velocity" => Macro::Velocity,
        "mod_wheel" => Macro::ModWheel,
        "aftertouch" => Macro::Aftertouch,
        "pitch_bend" => Macro::PitchBend,
        "note" => Macro::Note,
        "poly_at" => Macro::PolyAt,
        _ => return None,
    })
}

/// Resolve an audio-input identifier to its channel. Audio-rate scripts only —
/// the compiler gates these behind
/// [`CompileOptions::audio_rate`](crate::compile::CompileOptions::audio_rate);
/// in a
/// control-rate script they are reserved but unresolvable. Mono `in` reads left.
#[must_use]
pub fn audio_in_channel(name: &str) -> Option<AudioInputChannel> {
    Some(match name {
        "in" | "in_l" => AudioInputChannel::Left,
        "in_r" => AudioInputChannel::Right,
        _ => return None,
    })
}

/// Resolve a note-event field identifier. `note_event` scripts only — the
/// compiler gates these behind [`CompileOptions::note_event`](crate::CompileOptions);
/// in other dialects they are reserved but unresolvable.
#[must_use]
pub fn note_field(name: &str) -> Option<NoteField> {
    Some(match name {
        "note_pitch" => NoteField::Pitch,
        "note_vel" => NoteField::Vel,
        "note_dur" => NoteField::Dur,
        "tick" => NoteField::Tick,
        _ => return None,
    })
}

/// Resolve a note-event `Value` modulation input `in1..in4` to its 0-based
/// index. `note_event` scripts only (gated like [`note_field`]). The same
/// `in1..in4` tokens double as the control-ports `Script` module's CV inputs;
/// the compiler dispatches by dialect on this shared index.
#[must_use]
pub fn note_input(name: &str) -> Option<u8> {
    Some(match name {
        "in1" => 0,
        "in2" => 1,
        "in3" => 2,
        "in4" => 3,
        _ => return None,
    })
}

/// Parse a bare numbered CV **output**-port name for the control-ports `Script`
/// module. Returns `Some(Ok(slot))` for `out1..out4` (0-based), `Some(Err(()))`
/// for any other all-digit `out<N>` (`out0`, `out5`, … — past the 4-port
/// ceiling), or `None` when `name` is not an `out<digits>` spelling at all (an
/// ordinary identifier like `output` or `out_gain`). The parser routes the
/// `Ok`/`Err` cases to an output statement; `None` stays a `state` assignment.
#[must_use]
pub fn output_port_index(name: &str) -> Option<Result<u8, ()>> {
    numbered_port_index("out", name)
}

/// As [`output_port_index`], for a bare numbered CV **input** port `in1..in4`.
/// Used only to phrase the "past the ceiling" diagnostic (`in5`, `in0`) in a
/// control-ports script — the `in1..in4` reads themselves go through
/// [`note_input`].
#[must_use]
pub fn input_port_index(name: &str) -> Option<Result<u8, ()>> {
    numbered_port_index("in", name)
}

/// Shared parse for a `<prefix><digits>` numbered port name. `Some(Ok(slot))`
/// for `1..=4`, `Some(Err(()))` for any other all-digit suffix (past the
/// ceiling), `None` when the suffix is empty or not all digits.
fn numbered_port_index(prefix: &str, name: &str) -> Option<Result<u8, ()>> {
    let rest = name.strip_prefix(prefix)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match rest.parse::<u32>() {
        Ok(n @ 1..=4) => Some(Ok((n - 1) as u8)),
        _ => Some(Err(())),
    }
}

/// Resolve a context-variable name.
#[must_use]
pub fn context_from_name(name: &str) -> Option<Context> {
    Some(match name {
        "gate" => Context::Gate,
        "gate_on" => Context::GateOn,
        "age" => Context::Age,
        "cr" => Context::Cr,
        "sr" => Context::Sr,
        "note_hz" => Context::NoteHz,
        "beat" => Context::Beat,
        "bar_phase" => Context::BarPhase,
        "tempo" => Context::Tempo,
        "playing" => Context::Playing,
        _ => return None,
    })
}

/// The value of a compile-time constant (`pi`, `tau`, `e`).
#[must_use]
pub fn constant_value(name: &str) -> Option<f32> {
    Some(match name {
        "pi" => core::f32::consts::PI,
        "tau" => core::f32::consts::TAU,
        "e" => core::f32::consts::E,
        _ => return None,
    })
}

// Generate both views so compiler lookup remains a string match and editors
// can enumerate exactly the same spellings, including aliases.
macro_rules! functions {
    ($($($name:literal)|+ => $spec:expr, $args:literal;)+) => {
        /// Ordinary expression functions with their argument hints. Array and
        /// delay operations have separate syntax and lowering.
        pub const FUNCTION_CATALOG: &[(&str, FnSpec, &str)] = &[
            $($(($name, $spec, $args),)+)+
        ];

        /// Resolve a function name to its kind and arity.
        #[must_use]
        pub fn resolve_fn(name: &str) -> Option<FnSpec> {
            match name {
                $($($name)|+ => Some($spec),)+
                _ => None,
            }
        }
    };
}

functions! {
    "abs" => FnSpec::stateless(Builtin::Abs), "x";
    "sign" => FnSpec::stateless(Builtin::Sign), "x";
    "min" => FnSpec::stateless(Builtin::Min), "a, b";
    "max" => FnSpec::stateless(Builtin::Max), "a, b";
    "clamp" => FnSpec::stateless(Builtin::Clamp), "x, lo, hi";
    "floor" => FnSpec::stateless(Builtin::Floor), "x";
    "ceil" => FnSpec::stateless(Builtin::Ceil), "x";
    "round" => FnSpec::stateless(Builtin::Round), "x";
    "trunc" => FnSpec::stateless(Builtin::Trunc), "x";
    "quantize" => FnSpec::stateless(Builtin::Quantize), "x, step";
    "pow" => FnSpec::stateless(Builtin::Pow), "x, e";
    "sqrt" => FnSpec::stateless(Builtin::Sqrt), "x";
    "exp" => FnSpec::stateless(Builtin::Exp), "x";
    "log" => FnSpec::stateless(Builtin::Log), "x";
    "sin" => FnSpec::stateless(Builtin::Sin), "x";
    "cos" => FnSpec::stateless(Builtin::Cos), "x";
    "tan" => FnSpec::stateless(Builtin::Tan), "x";
    "atan" => FnSpec::stateless(Builtin::Atan), "x";
    "atan2" => FnSpec::stateless(Builtin::Atan2), "y, x";
    "tanh" => FnSpec::stateless(Builtin::Tanh), "x";
    "lerp" | "mix" => FnSpec::stateless(Builtin::Lerp), "a, b, t";
    "smoothstep" => FnSpec::stateless(Builtin::Smoothstep), "a, b, x";
    "sigmoid" => FnSpec::stateless(Builtin::Sigmoid), "x";
    "gauss" => FnSpec::stateless(Builtin::Gauss), "x";
    "semis" => FnSpec::stateless(Builtin::Semis), "x";
    "mtof" => FnSpec::stateless(Builtin::Mtof), "m";
    "ftom" => FnSpec::stateless(Builtin::Ftom), "hz";
    "dbtoa" => FnSpec::stateless(Builtin::Dbtoa), "db";
    "atodb" => FnSpec::stateless(Builtin::Atodb), "g";
    "mod" => FnSpec::stateless(Builtin::Mod), "a, b";
    "wrap" => FnSpec::stateless(Builtin::Wrap), "x, lo, hi";
    "fold" => FnSpec::stateless(Builtin::Fold), "x, lo, hi";
    "unipolar" => FnSpec::stateless(Builtin::Unipolar), "x";
    "bipolar" => FnSpec::stateless(Builtin::Bipolar), "x";
    "lag" | "smooth" => FnSpec::stateful(Stateful::Lag, 2, 2), "x, t";
    "slew" => FnSpec::stateful(Stateful::Slew, 3, 3), "x, up, down";
    "sah" => FnSpec::stateful(Stateful::Sah, 2, 2), "x, trig";
    "accum" => FnSpec::stateful(Stateful::Accum, 1, 2), "x[, reset]";
    "delta" => FnSpec::stateful(Stateful::Delta, 1, 1), "x";
    "phasor" => FnSpec::stateful(Stateful::Phasor, 1, 2), "rate[, sync]";
    "edge" => FnSpec::stateful(Stateful::Edge, 1, 1), "x";
    "counter" => FnSpec::stateful(Stateful::Counter, 1, 1), "trig";
    "rand" => FnSpec::stateful(Stateful::Rand, 0, 2), "[lo, hi]";
    "rand_smooth" => FnSpec::stateful(Stateful::RandSmooth, 1, 1), "rate";
    "pulse" => FnSpec::stateful(Stateful::Pulse, 1, 1), "div";
    "white" => FnSpec::stateful(Stateful::White, 0, 0), "";
    "z1" | "prev" => FnSpec::stateful(Stateful::Z1, 1, 1), "x";
    "dc_block" => FnSpec::stateful(Stateful::DcBlock, 1, 1), "x";
}

/// Whether `name` is a V2 call-position-only built-in function.
///
/// Resolving newly added V2 functions only in call position (`name(...)`) lets
/// DSP authors keep idiomatic variable names like `state z1 = 0`, `let prev = s`,
/// or `let fold = ...` while still calling `z1(x)`, `prev(x)`, `fold(x, lo, hi)`,
/// etc.
#[must_use]
pub fn is_call_only_builtin(name: &str) -> bool {
    matches!(
        name,
        "mod"
            | "wrap"
            | "fold"
            | "ftom"
            | "dbtoa"
            | "atodb"
            | "z1"
            | "prev"
            | "dc_block"
            | "table_wrap"
            | "delay_read"
            | "delay_write"
    )
}

/// Whether `name` is a built-in (v1 function, macro, context var, or constant)
/// or a keyword — i.e. cannot be bound by `src`/`let`/`state`/`arr`/`param`
/// (decision #5). New V2 functions listed in [`is_call_only_builtin`] resolve
/// contextually in call position and do not block variable names like `z1` or `prev`.
#[must_use]
pub fn is_reserved(name: &str) -> bool {
    // `table_lin`/`scale_snap` take an array argument and are lowered to dedicated
    // opcodes in the compiler (not `resolve_fn`), so they are reserved by name.
    matches!(
        name,
        "src" | "let"
            | "out"
            | "arr"
            | "state"
            | "param"
            | "len"
            | "table_lin"
            | "scale_snap"
            // Audio-rate identifiers — reserved in every mode (resolved only when
            // `audio_rate`), so a control script cannot bind over them.
            | "in"
            | "in_l"
            | "in_r"
            | "first_sample"
    ) || (resolve_fn(name).is_some() && !is_call_only_builtin(name))
        || macro_from_name(name).is_some()
        || context_from_name(name).is_some()
        || constant_value(name).is_some()
}

/// Whether `name` is a `note_event`-dialect built-in read (`note_pitch`/`note_vel`/
/// `note_dur`/`tick`/`in1..in4`) — reserved from binding *only when compiling a
/// note-event script* (they resolve to note fields there). In every other dialect
/// these are ordinary identifiers, so a pre-existing mod-matrix/audio script that
/// bound e.g. `let tick = …` keeps compiling. The caller ANDs this with its
/// `note_event` flag.
#[must_use]
pub fn is_note_event_reserved(name: &str) -> bool {
    matches!(
        name,
        "note_pitch" | "note_vel" | "note_dur" | "tick" | "in1" | "in2" | "in3" | "in4"
    )
}

#[cfg(test)]
mod tests;

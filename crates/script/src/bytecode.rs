//! YAMS bytecode — the real-time instruction set and the immutable
//! [`CompiledScript`] the audio thread evaluates.
//!
//! A YAMS program compiles to a flat `Vec<Op>` for a **stack machine**: a
//! straight-line sequence (no loops, no recursion) over a fixed value stack, so
//! evaluation is a single `for` loop with O(1) call-stack depth (decision #8).
//! The non-RT compiler lives alongside it in this crate (`compile`).

// ---- caps (decision #8; raisable later — only lowering is breaking) --------

/// Maximum bytecode length. With no loops/recursion this is the exact
/// worst-case instruction count, so the cap is a compile-time length gate.
pub const MAX_INSTRUCTIONS: usize = 256;
/// Maximum number of `src` source registers a script may read.
pub const MAX_SOURCES: usize = 32;
/// Maximum number of persistent per-voice state cells.
pub const MAX_STATE: usize = 16;
/// Maximum number of transient local (scratch) slots.
pub const MAX_LOCALS: usize = 16;
/// Maximum value-stack depth (verified on temporary stack IR before register lowering).
pub const MAX_STACK: usize = 64;
/// Fixed register-file width for the production 3-address Register VM.
/// Every `u8` register index (`0..=255`) is statically in bounds with zero
/// runtime bounds checks, and every valid `<= 256`-op program fits mathematically.
pub const MAX_REGISTERS: usize = 256;
/// Maximum expression nesting depth (bounds the compiler's lowering recursion).
pub const MAX_NESTING_DEPTH: usize = 32;
/// Maximum source-text length in bytes.
pub const MAX_SOURCE_LEN: usize = 4096;
/// Maximum number of `arr` const-table declarations in one script.
pub const MAX_ARRAYS: usize = 16;
/// Maximum total element storage across all `arr` declarations (f32 slots).
pub const MAX_ARRAY_STORAGE: usize = 256;
/// Maximum number of user-declared `param` knobs one script module may expose.
/// A fixed ceiling (array-backed knob store) so `set_script` remaps the store in
/// place with no audio-thread allocation; declaring a 33rd `param` is a compile
/// error naming this cap. Invisible in the GUI/save/MCP surface — the descriptor
/// lists only the declared knobs, never 32 empty ones.
pub const SCRIPT_MAX_PARAMS: usize = 32;
/// Maximum number of `delay` line declarations in one AudioScript.
pub const MAX_DELAYS: usize = 4;
/// Maximum total sample capacity across all `delay` lines in one AudioScript
/// (effective-rate samples per voice/instance; 16,384 × 4 B = 64 KiB max).
pub const MAX_DELAY_STORAGE: usize = 16_384;

/// Offset and length (in `f32` samples) of one declared delay line inside the
/// per-instance history slab supplied at evaluation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DelayLineSpec {
    pub offset: u32,
    pub len: u32,
}

/// A built-in stateless function. Arity is fixed per function; the evaluator
/// pops that many operands (last argument on top) and pushes one result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    Abs,
    Sign,
    Min,
    Max,
    Clamp,
    Floor,
    Ceil,
    Round,
    Trunc,
    Quantize,
    Pow,
    Sqrt,
    Exp,
    Log,
    Sin,
    Cos,
    Tan,
    Atan,
    Atan2,
    /// Hyperbolic tangent — the canonical soft-clip / saturation curve for
    /// audio-rate waveshaping (`out = tanh(in * drive)`).
    Tanh,
    Lerp,
    Smoothstep,
    Sigmoid,
    Gauss,
    Semis,
    Mtof,
    /// `x * 0.5 + 0.5` — map a bipolar `[-1, 1]` signal to unipolar `[0, 1]`.
    Unipolar,
    /// `x * 2 - 1` — map a unipolar `[0, 1]` signal to bipolar `[-1, 1]`.
    Bipolar,
    /// Euclidean modulo in `[0, b)` for `b > 0`, else `0`.
    Mod,
    /// Half-open periodic wrap into `[lo, hi)` (returns `lo` if `lo >= hi`).
    Wrap,
    /// Triangle wavefold over `[lo, hi]` (returns `lo` if `lo >= hi`).
    Fold,
    /// Frequency (Hz) to raw MIDI note (`69 + 12 * log2(hz / 440)`), `0` for `hz <= 0`.
    Ftom,
    /// Decibels to linear amplitude (`10^(db / 20)`), clamped finite.
    Dbtoa,
    /// Linear amplitude to decibels (`20 * log10(max(g, 1e-6))`, floor `-120 dB`).
    Atodb,
}

impl Builtin {
    /// Pinned software math for portable, off-thread native note preparation.
    /// Uses workspace-pinned libm 0.2.16 with `force-soft-floats`. Extrema choose
    /// negative zero for min and positive zero for max, independently of order.
    /// Requires nearest-even arithmetic and gradual underflow.
    /// Existing evaluator entry points continue to use `eval` and Host math.
    #[must_use]
    pub fn eval_portable(self, args: &[f32]) -> f32 {
        let a = args.first().copied().unwrap_or(0.0);
        let b = args.get(1).copied().unwrap_or(0.0);
        let c = args.get(2).copied().unwrap_or(0.0);
        match self {
            Self::Min => portable_min(a, b),
            Self::Max => portable_max(a, b),
            Self::Pow => libm::powf(a, b),
            Self::Sqrt => {
                if a < 0.0 {
                    0.0
                } else {
                    libm::sqrtf(a)
                }
            }
            Self::Exp => libm::expf(a),
            Self::Log => {
                if a <= 0.0 {
                    0.0
                } else {
                    libm::logf(a)
                }
            }
            Self::Sin => libm::sinf(a),
            Self::Cos => libm::cosf(a),
            Self::Tan => libm::tanf(a),
            Self::Atan => libm::atanf(a),
            Self::Atan2 => libm::atan2f(a, b),
            Self::Tanh => libm::tanhf(a),
            Self::Sigmoid => 1.0 / (1.0 + libm::expf(-a)),
            Self::Gauss => libm::expf(-a * a),
            Self::Semis => libm::exp2f(a / 12.0),
            Self::Mtof => 440.0 * libm::exp2f((a - 69.0) / 12.0),
            Self::Mod => euclidean_mod_portable(a, b),
            Self::Wrap => wrap_portable(a, b, c),
            Self::Fold => fold_portable(a, b, c),
            Self::Ftom => {
                if !a.is_finite() || a <= 0.0 {
                    0.0
                } else {
                    69.0 + 12.0 * libm::log2f(a / 440.0)
                }
            }
            Self::Dbtoa => {
                if !a.is_finite() {
                    0.0
                } else {
                    let clamped = portable_min(a, 760.0);
                    finite_or_zero(libm::powf(10.0, clamped / 20.0))
                }
            }
            Self::Atodb => {
                if !a.is_finite() || a <= 1e-6 {
                    -120.0
                } else {
                    20.0 * libm::log10f(a)
                }
            }
            Self::Abs
            | Self::Sign
            | Self::Clamp
            | Self::Floor
            | Self::Ceil
            | Self::Round
            | Self::Trunc
            | Self::Quantize
            | Self::Lerp
            | Self::Smoothstep
            | Self::Unipolar
            | Self::Bipolar => self.eval(args),
        }
    }
    /// Number of operands this function consumes from the stack.
    #[must_use]
    pub const fn arity(self) -> usize {
        match self {
            Self::Abs
            | Self::Sign
            | Self::Floor
            | Self::Ceil
            | Self::Round
            | Self::Trunc
            | Self::Sqrt
            | Self::Exp
            | Self::Log
            | Self::Sin
            | Self::Cos
            | Self::Tan
            | Self::Atan
            | Self::Tanh
            | Self::Sigmoid
            | Self::Gauss
            | Self::Semis
            | Self::Mtof
            | Self::Ftom
            | Self::Dbtoa
            | Self::Atodb
            | Self::Unipolar
            | Self::Bipolar => 1,
            Self::Min | Self::Max | Self::Quantize | Self::Pow | Self::Atan2 | Self::Mod => 2,
            Self::Clamp | Self::Lerp | Self::Smoothstep | Self::Wrap | Self::Fold => 3,
        }
    }

    /// Apply this function to its arguments (`args[0]` is the first argument).
    /// Pure scalar math, shared by the runtime evaluator and the compiler's
    /// constant folder so the two can never drift apart. Missing args read 0.
    #[must_use]
    pub fn eval(self, args: &[f32]) -> f32 {
        let a = args.first().copied().unwrap_or(0.0);
        let b = args.get(1).copied().unwrap_or(0.0);
        let c = args.get(2).copied().unwrap_or(0.0);
        match self {
            Self::Abs => a.abs(),
            Self::Sign => {
                if a > 0.0 {
                    1.0
                } else if a < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            Self::Min => a.min(b),
            Self::Max => a.max(b),
            Self::Clamp => safe_clamp(a, b, c),
            Self::Floor => a.floor(),
            Self::Ceil => a.ceil(),
            Self::Round => a.round(),
            Self::Trunc => a.trunc(),
            Self::Quantize => {
                if b == 0.0 {
                    a
                } else {
                    (a / b).round() * b
                }
            }
            Self::Pow => a.powf(b),
            Self::Sqrt => {
                if a < 0.0 {
                    0.0
                } else {
                    a.sqrt()
                }
            }
            Self::Exp => a.exp(),
            Self::Log => {
                if a <= 0.0 {
                    0.0
                } else {
                    a.ln()
                }
            }
            Self::Sin => a.sin(),
            Self::Cos => a.cos(),
            Self::Tan => a.tan(),
            Self::Atan => a.atan(),
            Self::Atan2 => a.atan2(b),
            Self::Tanh => a.tanh(),
            Self::Lerp => a + (b - a) * c,
            Self::Smoothstep => {
                let t = safe_div(c - a, b - a).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            }
            Self::Sigmoid => 1.0 / (1.0 + (-a).exp()),
            Self::Gauss => (-a * a).exp(),
            Self::Semis => (a / 12.0).exp2(),
            Self::Mtof => 440.0 * ((a - 69.0) / 12.0).exp2(),
            Self::Unipolar => a * 0.5 + 0.5,
            Self::Bipolar => a * 2.0 - 1.0,
            Self::Mod => euclidean_mod_host(a, b),
            Self::Wrap => wrap_host(a, b, c),
            Self::Fold => fold_host(a, b, c),
            Self::Ftom => {
                if !a.is_finite() || a <= 0.0 {
                    0.0
                } else {
                    69.0 + 12.0 * (a / 440.0).log2()
                }
            }
            Self::Dbtoa => {
                if !a.is_finite() {
                    0.0
                } else {
                    finite_or_zero(10.0_f32.powf(a.min(760.0) / 20.0))
                }
            }
            Self::Atodb => {
                if !a.is_finite() || a <= 1e-6 {
                    -120.0
                } else {
                    20.0 * a.log10()
                }
            }
        }
    }
}

// Portable extrema ignore one NaN, canonicalize two NaNs, and resolve equal
// signed zeros explicitly. Host `f32::min/max` may choose either zero operand.
pub(crate) fn portable_min(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        return if b.is_nan() { f32::NAN } else { b };
    }
    if b.is_nan() || a < b {
        a
    } else if a == b && a == 0.0 {
        f32::from_bits(a.to_bits() | b.to_bits())
    } else {
        b
    }
}

pub(crate) fn portable_max(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        return if b.is_nan() { f32::NAN } else { b };
    }
    if b.is_nan() || a > b {
        a
    } else if a == b && a == 0.0 {
        f32::from_bits(a.to_bits() & b.to_bits())
    } else {
        b
    }
}

// ---- shared NaN-safe math (used by the evaluator and the const folder) -----

/// Replace NaN/Inf with 0 — the layer-2 state sanitizer (decision: NaN poisoning
/// is fatal to persistent state).
#[must_use]
pub fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// Division with `a / 0 → 0` (layer-1: NaN-free arithmetic at the source).
#[must_use]
pub fn safe_div(a: f32, b: f32) -> f32 {
    if b == 0.0 { 0.0 } else { a / b }
}

/// NaN-safe clamp: NaN value → 0; NaN bounds → ±∞; reversed bounds tolerated.
/// (`f32::clamp` panics on NaN bounds or `min > max`, so it cannot be used.)
#[must_use]
pub fn safe_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_nan() {
        return 0.0;
    }
    let lo = if lo.is_nan() { f32::NEG_INFINITY } else { lo };
    let hi = if hi.is_nan() { f32::INFINITY } else { hi };
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// Exact IEEE-754 `f64` remainder normalized into `[0, m)` without
/// quotient-product cancellation on large finite operands (e.g. `2^60`).
#[inline]
fn f64_euclidean_rem(a: f64, m: f64, portable: bool) -> f64 {
    let r = if portable { libm::fmod(a, m) } else { a % m };
    let mut res = if r < 0.0 { r + m } else { r };
    if !res.is_finite() || res >= m || res == 0.0 {
        res = 0.0;
    }
    res
}

/// Widened Euclidean remainder in `[0, b)` for finite `a` and `b > 0`, else `0`.
#[inline]
pub(crate) fn euclidean_mod_host(a: f32, b: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() || b <= 0.0 {
        return 0.0;
    }
    let r = f64_euclidean_rem(f64::from(a), f64::from(b), false) as f32;
    if !r.is_finite() || r < 0.0 || r >= b {
        0.0
    } else {
        r
    }
}

#[inline]
pub(crate) fn euclidean_mod_portable(a: f32, b: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() || b <= 0.0 {
        return 0.0;
    }
    let r = f64_euclidean_rem(f64::from(a), f64::from(b), true) as f32;
    if !r.is_finite() || r < 0.0 || r >= b {
        0.0
    } else {
        r
    }
}

/// `f64` Euclidean remainder of `(x - lo)` modulo `m > 0`.
///
/// Reduces `x` and `lo` with signed `fmod` before subtracting so `|x| >> |lo|`
/// does not lose `lo`, and avoids adding a huge modulus `m` to small negative
/// operands before their difference is taken.
#[inline]
fn f64_offset_euclidean_rem(x: f64, lo: f64, m: f64, portable: bool) -> f64 {
    let rx = if portable { libm::fmod(x, m) } else { x % m };
    let rl = if portable { libm::fmod(lo, m) } else { lo % m };
    let mut r = rx - rl;
    if r < 0.0 {
        r += m;
        if r < 0.0 {
            r += m;
        }
    } else if r >= m {
        r -= m;
    }
    if !r.is_finite() || r >= m || r == 0.0 {
        0.0
    } else {
        r
    }
}

#[inline]
fn wrap_host(x: f32, lo: f32, hi: f32) -> f32 {
    if !x.is_finite() || !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return finite_or_zero(lo);
    }
    if x >= lo && x < hi {
        return if x == 0.0 { 0.0 } else { x };
    }
    let lf = f64::from(lo);
    let w = f64::from(hi) - lf;
    let r = f64_offset_euclidean_rem(f64::from(x), lf, w, false);
    let out = (lf + r) as f32;
    if !out.is_finite() || out < lo || out >= hi {
        lo
    } else {
        out
    }
}

#[inline]
fn wrap_portable(x: f32, lo: f32, hi: f32) -> f32 {
    if !x.is_finite() || !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return finite_or_zero(lo);
    }
    if x >= lo && x < hi {
        return if x == 0.0 { 0.0 } else { x };
    }
    let lf = f64::from(lo);
    let w = f64::from(hi) - lf;
    let r = f64_offset_euclidean_rem(f64::from(x), lf, w, true);
    let out = (lf + r) as f32;
    if !out.is_finite() || out < lo || out >= hi {
        lo
    } else {
        out
    }
}

#[inline]
fn fold_host(x: f32, lo: f32, hi: f32) -> f32 {
    if !x.is_finite() || !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return finite_or_zero(lo);
    }
    if x >= lo && x <= hi {
        return if x == 0.0 { 0.0 } else { x };
    }
    let lf = f64::from(lo);
    let hf = f64::from(hi);
    let w = hf - lf;
    let period = 2.0 * w;
    let phase = f64_offset_euclidean_rem(f64::from(x), lf, period, false);
    let folded = if phase <= w {
        lf + phase
    } else {
        hf - (phase - w)
    };
    safe_clamp(folded as f32, lo, hi)
}

#[inline]
fn fold_portable(x: f32, lo: f32, hi: f32) -> f32 {
    if !x.is_finite() || !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return finite_or_zero(lo);
    }
    if x >= lo && x <= hi {
        return if x == 0.0 { 0.0 } else { x };
    }
    let lf = f64::from(lo);
    let hf = f64::from(hi);
    let w = hf - lf;
    let period = 2.0 * w;
    let phase = f64_offset_euclidean_rem(f64::from(x), lf, period, true);
    let folded = if phase <= w {
        lf + phase
    } else {
        hf - (phase - w)
    };
    safe_clamp(folded as f32, lo, hi)
}

/// One bytecode instruction. Operand-stack conventions are noted per variant;
/// "pop b, pop a" means `b` was on top (pushed last).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// Push `constants[idx]`.
    PushConst(u16),
    /// Index a const lookup table baked into the constant pool. Pop the index
    /// `i`, push `constants[base + clamp(floor(i), 0, len-1)]`. The bounds clamp
    /// makes an out-of-range index safe (no panic); wrap with `% len` for
    /// sequencer semantics. `len` is always ≥ 1 (empty tables are rejected at
    /// compile time).
    IndexConst {
        base: u16,
        len: u16,
    },
    /// Push the voice-provided source value `sources[idx]`.
    PushSource(u16),
    /// Push the transient local slot `locals[idx]`.
    LoadLocal(u16),
    /// Pop and store into the transient local slot `locals[idx]`.
    StoreLocal(u16),

    // Arithmetic — pop b, pop a, push (a op b).
    Add,
    Sub,
    Mul,
    /// Safe division: `a / 0 → 0`.
    Div,
    /// Safe remainder: `a % 0 → 0`.
    Rem,

    // Unary — pop a, push.
    Neg,
    Not,

    // Comparison / logic — pop b, pop a, push 1.0 / 0.0.
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,

    /// Ternary mux — pop els, pop then, pop cond; push `cond != 0 ? then : els`.
    /// Both arms are already evaluated (eager; decision: no short-circuit).
    Select,

    /// Apply a stateless built-in (pops `arity`, pushes one).
    Call(Builtin),

    // ---- stateful (the u16 is the base state-cell index) -----------------
    /// Compute one-pole smoothing alpha from dynamic time and rate.
    /// Pop rate, pop time; push `1.0` for `t <= 0` or `rate <= 0` (follow
    /// immediately, matching constant-time `lag`), `0.0` for NaN, else
    /// `clamp(1 - exp(-1 / (t * rate)), 0, 1)`. Stateless.
    LagAlpha,
    /// One-pole smoothing. Pop alpha, pop x. Coefficient `alpha` is supplied on
    /// the stack (precomputed constant, or computed from a dynamic time).
    Lag(u16),
    /// Slew limiter. Pop down, pop up, pop x (up/down in units per second).
    Slew(u16),
    /// Sample-and-hold on the rising edge of trig. Pop trig, pop x. Cells i, i+1.
    Sah(u16),
    /// Integrator. Pop x; state += x.
    Accum(u16),
    /// Resettable integrator. Pop reset, pop x; zero the sum on a rising edge of
    /// `reset`, else add `x`. Cells i (sum), i+1 (prev reset).
    AccumReset(u16),
    /// Change since the previous block. Pop x.
    Delta(u16),
    /// Own ramp `0→1` at the given rate (Hz). Pop rate.
    Phasor(u16),
    /// Phase-synced ramp. Pop sync, pop rate; reset phase to 0 on a rising edge
    /// of `sync`, else advance at `rate` Hz. Cells i (phase), i+1 (prev sync).
    PhasorSync(u16),
    /// Rising-edge detector → 1.0 on a rising edge, else 0.0. Pop x.
    Edge(u16),
    /// Count rising edges of trig. Pop trig. Cells i, i+1.
    Counter(u16),
    /// Seeded uniform random in `[lo, hi)`. Pop hi, pop lo. Uses the per-voice PRNG.
    Rand,
    /// Smooth random LFO — interpolated value noise. Pop rate (Hz); latch a new
    /// per-voice random target each `1/rate` seconds and smoothstep toward it.
    /// Cells i (phase 0..1), i+1 (segment start), i+2 (segment target).
    RandSmooth(u16),

    // ---- array-taking ops (the array lives in the constant pool) -----------
    /// Linear-interpolated table lookup. Pop `pos`; return the lerp between
    /// `pool[base + floor(pos)]` and its next neighbour by `fract(pos)`, with
    /// `pos` clamped to `0..len-1`. `len` is always ≥ 1.
    TableLin {
        base: u16,
        len: u16,
    },
    /// Periodic linear-interpolated table lookup. Pop `pos`; wraps `pos`
    /// modulo `len` and interpolates `last → first` (wavetable lookup).
    TableWrap {
        base: u16,
        len: u16,
    },
    /// Snap a value (in semitones) to the nearest member of a scale table baked
    /// at `pool[base..base+len]`, octave-aware (each member is tested at ±12 so a
    /// pitch class near the octave boundary snaps across it). Pop the value.
    ScaleSnap {
        base: u16,
        len: u16,
    },
    /// Single-step unit delay (`z1(x)` / `prev(x)`): pop `x`, push previous
    /// cell value (initially `0.0`), store sanitized `x`. Uses 1 state cell.
    Z1(u16),
    /// First-order high-pass DC blocker (audio-rate): pop `x`, compute
    /// `y = x - x_prev + R * y_prev` with `R = exp(-2π * 10 * dt)`. Uses 2 cells.
    DcBlock(u16),
    /// Rate-bound specialization of [`Self::DcBlock`] with precomputed `R` in
    /// `constants[coeff_idx]`. Uses 2 state cells.
    DcBlockFixed {
        state: u16,
        coeff_idx: u16,
    },
    /// Stateful beat-bucket trigger (`pulse(div)`): pop `div`, pop `beat`.
    /// Fires `1.0` on first valid eval and whenever `floor(beat / div)` changes;
    /// `div <= 0` outputs `0.0` and invalidates the stored bucket.
    Pulse(u16),
    /// Stateless Note predicate for `pulse(div)`: pop `div`, pop `beat`.
    /// Outputs `1.0` iff `div > 0 && mod(beat, div) < min(1, div / 2)`.
    PulseNote,
    /// Causal linear-interpolated read from declared delay line `idx`: pop
    /// `tap_samples` (clamped to `[1, len]`), push interpolated pre-write sample.
    DelayRead(u8),
    /// Stage one sanitized sample to write into declared delay line `idx` at
    /// end-of-sample commit (after all `DelayRead`s observe pre-write history).
    DelayWrite(u8),

    // ---- audio-rate state + output (Phase 4 — audio-rate `eval_block`) -------
    /// Push the value of a user-declared persistent state cell (`state s`). Read a
    /// bare `s` → `LoadState(i)`. Unlike the stateful ops above (which own their
    /// cells implicitly), these cells are author-addressable difference-equation
    /// memory for custom IIR/feedback; the compiler routes their allocation through
    /// the same `alloc_state` cap as `lag`/`phasor`.
    LoadState(u16),
    /// Pop a value and store it into a user-declared state cell (`s = expr` →
    /// `StoreState(i)`). NaN/Inf is sanitized to 0 (layer-2), so a poisoned
    /// feedback value can never persist across samples.
    StoreState(u16),
    /// Pop a value and write it to output slot `slot`, sanitizing NaN/Inf to 0.
    /// A generic multi-out store whose slot meaning is set by the dialect: the
    /// audio grammar uses `0 = left`, `1 = right` (`out.left`/`out.right`); the
    /// `note_event` grammar uses `0 = pitch`, `1 = vel`, `2 = dur`, `3 = gate`
    /// (`out.pitch`/…); the control-ports grammar (the `Script` module) uses
    /// `0..3 = out1..out4`. A bare mono `out = expr` emits no store and leaves its
    /// value on the value stack instead (the `eval_block` fallback duplicates it
    /// to both audio channels; the `eval_multi` fallback maps it to slot 0). An
    /// unwritten slot stays `None` (pass-through / silent port).
    StoreOut(u8),
}

/// One 3-address Register-VM instruction (8 bytes).
///
/// Register-file layout per evaluation (`[f32; MAX_REGISTERS]`):
/// - `0..source_count`: voice/sample inputs filled before evaluation.
/// - `source_count..source_count + scalar_const_count`: pre-loaded scalar constants.
/// - `source_count + scalar_const_count..reg_count`: SSA temporaries.
///
/// All register indices are `u8` (`0..=255`), statically in bounds of
/// `[f32; MAX_REGISTERS]`, and verified for definite assignment before execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegOp {
    /// Fallback load from constant pool (for large constant tables beyond the
    /// preloaded scalar window).
    LoadConst {
        dst: u8,
        idx: u16,
    },
    /// Load literal `0.0` into `dst` (explicit zero-init for uninitialized locals).
    LoadZero {
        dst: u8,
    },
    /// Binary arithmetic / comparison / logic (`dst = a op b`).
    Add {
        dst: u8,
        a: u8,
        b: u8,
    },
    Sub {
        dst: u8,
        a: u8,
        b: u8,
    },
    Mul {
        dst: u8,
        a: u8,
        b: u8,
    },
    Div {
        dst: u8,
        a: u8,
        b: u8,
    },
    Rem {
        dst: u8,
        a: u8,
        b: u8,
    },
    Eq {
        dst: u8,
        a: u8,
        b: u8,
    },
    Ne {
        dst: u8,
        a: u8,
        b: u8,
    },
    Lt {
        dst: u8,
        a: u8,
        b: u8,
    },
    Gt {
        dst: u8,
        a: u8,
        b: u8,
    },
    Le {
        dst: u8,
        a: u8,
        b: u8,
    },
    Ge {
        dst: u8,
        a: u8,
        b: u8,
    },
    And {
        dst: u8,
        a: u8,
        b: u8,
    },
    Or {
        dst: u8,
        a: u8,
        b: u8,
    },
    /// Unary ops (`dst = op a`).
    Neg {
        dst: u8,
        a: u8,
    },
    Not {
        dst: u8,
        a: u8,
    },
    /// Ternary select (`dst = if cond != 0 { then } else { els }`).
    Select {
        dst: u8,
        cond: u8,
        then: u8,
        els: u8,
    },
    /// Stateless builtins by arity.
    Call1 {
        dst: u8,
        func: Builtin,
        a: u8,
    },
    Call2 {
        dst: u8,
        func: Builtin,
        a: u8,
        b: u8,
    },
    Call3 {
        dst: u8,
        func: Builtin,
        a: u8,
        b: u8,
        c: u8,
    },
    /// Stateful & rate-driven ops.
    LagAlpha {
        dst: u8,
        t: u8,
        rate: u8,
    },
    Lag {
        dst: u8,
        cell: u8,
        x: u8,
        alpha: u8,
    },
    Slew {
        dst: u8,
        cell: u8,
        x: u8,
        up: u8,
        down: u8,
    },
    Sah {
        dst: u8,
        cell: u8,
        x: u8,
        trig: u8,
    },
    Accum {
        dst: u8,
        cell: u8,
        x: u8,
    },
    AccumReset {
        dst: u8,
        cell: u8,
        x: u8,
        reset: u8,
    },
    Delta {
        dst: u8,
        cell: u8,
        x: u8,
    },
    Phasor {
        dst: u8,
        cell: u8,
        rate: u8,
    },
    PhasorSync {
        dst: u8,
        cell: u8,
        rate: u8,
        sync: u8,
    },
    Edge {
        dst: u8,
        cell: u8,
        x: u8,
    },
    Counter {
        dst: u8,
        cell: u8,
        trig: u8,
    },
    Rand {
        dst: u8,
        lo: u8,
        hi: u8,
    },
    RandSmooth {
        dst: u8,
        cell: u8,
        rate: u8,
    },
    Z1 {
        dst: u8,
        cell: u8,
        x: u8,
    },
    DcBlock {
        dst: u8,
        cell: u8,
        x: u8,
    },
    DcBlockFixed {
        dst: u8,
        cell: u8,
        x: u8,
        coeff: u8,
    },
    Pulse {
        dst: u8,
        cell: u8,
        beat: u8,
        div: u8,
    },
    PulseNote {
        dst: u8,
        beat: u8,
        div: u8,
    },
    /// Const lookup tables in `constants[base..base+len]`.
    IndexConst {
        dst: u8,
        idx: u8,
        base: u16,
        len: u16,
    },
    TableLin {
        dst: u8,
        pos: u8,
        base: u16,
        len: u16,
    },
    TableWrap {
        dst: u8,
        pos: u8,
        base: u16,
        len: u16,
    },
    ScaleSnap {
        dst: u8,
        x: u8,
        base: u16,
        len: u16,
    },
    /// Author-addressable state, delay lines, and outputs.
    LoadState {
        dst: u8,
        cell: u8,
    },
    StoreState {
        cell: u8,
        src: u8,
    },
    DelayRead {
        dst: u8,
        delay: u8,
        tap: u8,
    },
    DelayWrite {
        delay: u8,
        src: u8,
    },
    StoreOut {
        slot: u8,
        src: u8,
    },
}

/// Verified pre-lowering admission metadata stored inline on [`CompiledScript`].
///
/// Decouples admission caps and advisory work budgets from register-VM
/// instruction compression so fewer `RegOp`s never undercount program work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScriptAdmissionMeta {
    pub logical_instructions: u16,
    pub max_stack_depth: u8,
    pub logical_locals: u8,
    pub vm_work_units: u64,
}

/// An immutable, compiled YAMS program executing on the 3-address Register VM.
/// Shared across voices behind an `Arc`; per-voice mutable state lives in a
/// separate [`super::RegisterFile`].
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledScript {
    pub(crate) code: Vec<RegOp>,
    pub(crate) constants: Vec<f32>,
    pub(crate) source_count: u16,
    pub(crate) state_count: u16,
    pub(crate) scalar_const_base: u16,
    pub(crate) scalar_const_count: u8,
    pub(crate) mono_reg: u8,
    pub(crate) has_mono_reg: bool,
    pub(crate) reg_count: u16,
    pub(crate) const_fingerprint: u64,
    pub(crate) admission: ScriptAdmissionMeta,
    pub(crate) state_inits: [f32; MAX_STATE],
    pub(crate) delays: [DelayLineSpec; MAX_DELAYS],
    pub(crate) delay_count: u8,
}

/// Fixed inline register-file layout for a compiled [`RegOp`] program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegLayout {
    pub source_count: u16,
    pub state_count: u16,
    pub delay_count: u8,
    pub scalar_const_base: u16,
    pub scalar_const_count: u8,
    pub mono_reg: Option<u8>,
    pub reg_count: u16,
}

impl CompiledScript {
    /// Build a compiled script directly from verified register-VM parts
    /// (used by the compiler and fallible `PreparedScript` copying).
    #[must_use]
    pub fn from_reg_parts(code: Vec<RegOp>, constants: Vec<f32>, layout: RegLayout) -> Self {
        let const_fingerprint = compute_const_fingerprint(&constants, layout);
        Self {
            code,
            constants,
            source_count: layout.source_count,
            state_count: layout.state_count,
            scalar_const_base: layout.scalar_const_base,
            scalar_const_count: layout.scalar_const_count,
            mono_reg: layout.mono_reg.unwrap_or(0),
            has_mono_reg: layout.mono_reg.is_some(),
            reg_count: layout.reg_count,
            const_fingerprint,
            admission: ScriptAdmissionMeta::default(),
            state_inits: [0.0; MAX_STATE],
            delays: [DelayLineSpec { offset: 0, len: 0 }; MAX_DELAYS],
            delay_count: 0,
        }
    }

    /// Copy metadata from `template` onto freshly copied `code` and `constants`
    /// backings (used by fallible `PreparedScript` construction without extra
    /// allocations).
    #[must_use]
    pub fn clone_with_backings(&self, code: Vec<RegOp>, constants: Vec<f32>) -> Self {
        Self {
            code,
            constants,
            source_count: self.source_count,
            state_count: self.state_count,
            scalar_const_base: self.scalar_const_base,
            scalar_const_count: self.scalar_const_count,
            mono_reg: self.mono_reg,
            has_mono_reg: self.has_mono_reg,
            reg_count: self.reg_count,
            const_fingerprint: self.const_fingerprint,
            admission: self.admission,
            state_inits: self.state_inits,
            delays: self.delays,
            delay_count: self.delay_count,
        }
    }

    /// Attach verified pre-lowering admission metadata.
    #[must_use]
    pub fn with_admission(mut self, admission: ScriptAdmissionMeta) -> Self {
        self.admission = admission;
        self
    }

    /// Attach compile-time initial values for declared `state` cells.
    #[must_use]
    pub fn with_state_inits(mut self, state_inits: [f32; MAX_STATE]) -> Self {
        self.state_inits = state_inits;
        self
    }

    /// Attach declared delay-line descriptors (`count <= MAX_DELAYS`).
    #[must_use]
    pub fn with_delays(mut self, delays: [DelayLineSpec; MAX_DELAYS], count: u8) -> Self {
        self.delays = delays;
        self.delay_count = count;
        self
    }

    #[must_use]
    pub fn code(&self) -> &[RegOp] {
        &self.code
    }

    #[must_use]
    pub fn constants(&self) -> &[f32] {
        &self.constants
    }

    /// Number of source registers the voice must fill before [`Self::eval`].
    #[must_use]
    pub fn source_count(&self) -> u16 {
        self.source_count
    }

    /// Number of per-voice state cells this script uses.
    #[must_use]
    pub fn state_count(&self) -> u16 {
        self.state_count
    }

    /// Pre-lowering admission metadata (logical op count, stack depth, locals, work units).
    #[must_use]
    pub const fn admission(&self) -> ScriptAdmissionMeta {
        self.admission
    }

    /// Number of register slots used by this program (`<= MAX_REGISTERS`).
    #[must_use]
    pub const fn reg_count(&self) -> u16 {
        self.reg_count
    }

    /// Initial values applied to per-voice state cells on creation and reset.
    #[must_use]
    pub fn state_inits(&self) -> &[f32; MAX_STATE] {
        &self.state_inits
    }

    /// Declared audio delay lines for this script.
    #[must_use]
    pub fn delays(&self) -> &[DelayLineSpec] {
        let n = usize::from(self.delay_count).min(MAX_DELAYS);
        &self.delays[..n]
    }

    /// Number of declared audio delay lines.
    #[must_use]
    pub fn delay_count(&self) -> usize {
        usize::from(self.delay_count).min(MAX_DELAYS)
    }

    /// Total `f32` history samples required across all declared delay lines.
    #[must_use]
    pub fn total_delay_samples(&self) -> usize {
        let mut total = 0usize;
        let n = self.delay_count();
        for i in 0..n {
            total = total.saturating_add(self.delays[i].len as usize);
        }
        total
    }
}

/// Non-zero 64-bit fingerprint of a script's pre-loaded constant window and
/// source offset, used by [`crate::eval::EvalWorkspace`] to skip redundant
/// constant copies across samples while staying immune to cross-script reuse.
fn compute_const_fingerprint(constants: &[f32], layout: RegLayout) -> u64 {
    let mut h = u64::from(layout.source_count)
        | (u64::from(layout.scalar_const_base) << 16)
        | (u64::from(layout.scalar_const_count) << 32);
    h = crate::hash::splitmix64(h ^ 0x9E37_79B9_7F4A_7C15);
    let base = usize::from(layout.scalar_const_base);
    let count = usize::from(layout.scalar_const_count);
    for i in 0..count {
        let bits = constants.get(base + i).copied().unwrap_or(0.0).to_bits();
        h = crate::hash::splitmix64(h ^ u64::from(bits));
    }
    h | 1
}

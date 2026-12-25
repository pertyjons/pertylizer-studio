//! The real-time YAMS evaluator: a 3-address Register-VM `for` loop over
//! straight-line [`RegOp`] bytecode.
//!
//! RT contract: no heap allocation, no locks, no panics, no logging. The
//! register file (`[f32; MAX_REGISTERS]`) lives in [`EvalWorkspace`] and is
//! indexed by `u8` (statically in bounds); per-voice persistent state lives in
//! [`RegisterFile`]. NaN/Inf is sanitized at every state-cell write and at the
//! final output (decision: NaN poisoning is fatal to state, so it must not
//! survive into a persistent cell).

use crate::bytecode::{
    Builtin, CompiledScript, DelayLineSpec, MAX_DELAYS, MAX_REGISTERS, MAX_STATE, RegOp,
    finite_or_zero, portable_max, portable_min, safe_div,
};
use crate::hash::{splitmix64, splitmix64_unit};
use perty_core::Hertz;

/// Per-evaluation context supplied by the engine.
///
/// The VM is rate-agnostic: `control_rate` is whatever Hz the evaluation runs at,
/// and it drives `dt = 1/rate` for the time-based stateful ops (`lag`, `slew`,
/// `phasor`). At control rate that is `sample_rate / block_size` (one eval per
/// block); at audio rate ([`eval_block`](CompiledScript::eval_block)) it is the
/// full `sample_rate` (one eval per sample) — see [`Self::audio`].
#[derive(Debug, Clone, Copy)]
pub struct EvalContext {
    /// Evaluation rate in Hz. Control rate (`sample_rate / block_size`) for the
    /// per-block [`eval`](CompiledScript::eval); the audio sample rate for the
    /// per-sample [`eval_block`](CompiledScript::eval_block).
    pub control_rate: f32,
}

impl EvalContext {
    #[must_use]
    pub fn new(control_rate: f32) -> Self {
        Self { control_rate }
    }

    /// Construct an audio-rate context: the evaluation rate is the full sample
    /// rate (one eval per sample). Just an intent-revealing alias for
    /// [`Self::new`] — the VM math is identical, only the rate differs.
    #[must_use]
    pub fn audio(sample_rate: f32) -> Self {
        Self::new(sample_rate)
    }

    /// Seconds per evaluation step (one block at control rate, one sample at
    /// audio rate).
    fn dt(self) -> f32 {
        if self.control_rate > 0.0 {
            1.0 / self.control_rate
        } else {
            0.0
        }
    }
}

/// Index of one source register inside a compiled script's source table.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ScriptRegister(u16);

impl ScriptRegister {
    pub const fn new(index: u16) -> Self {
        Self(index)
    }

    pub const fn as_u16(self) -> u16 {
        self.0
    }
}

/// Which source registers an audio-rate script fills per-sample, rather than once
/// per block. Everything else (macros, context vars, slow params) is resolved
/// once and stays constant across the block; only these registers tick each
/// sample (the per-block-constant vs per-sample source split). A `None` field
/// means the script does not read that audio input.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioBindings {
    /// Source register fed the per-sample left / mono audio input (`in` / `in-l`).
    pub in_left: Option<ScriptRegister>,
    /// Source register fed the per-sample right audio input (`in-r`).
    pub in_right: Option<ScriptRegister>,
    /// Source register fed the per-sample voice frequency (`note_hz`).
    pub note_hz: Option<ScriptRegister>,
    /// Source register fed `first_sample` — `1.0` only at sample 0 of the note's
    /// very first block, `0.0` everywhere after (audio-rate one-shot init).
    pub first_sample: Option<ScriptRegister>,
}

/// The voice-frequency trajectory across one audio block.
///
/// Pitch is produced at block rate by the voice engine. Audio-rate scripts use
/// this range to reconstruct the continuous trajectory without making the whole
/// pitch pipeline sample-rate: sample `i` receives the linear interpolation at
/// `(i + 1) / sample_count`, so the last sample reaches the block-end value.
///
/// The ramp is linear in Hz, while the trajectory it reconstructs is exponential
/// (glide sweeps `from * (to/from)^t`; bend / vibrato apply semitone ratios), so
/// *within* a block it is an approximation — a fraction of a cent for ordinary
/// glides, growing only when a very fast glide spans a wide interval inside one
/// block. Every block boundary is exact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteFrequencyRange {
    start: Hertz,
    end: Hertz,
}

impl NoteFrequencyRange {
    #[must_use]
    pub const fn new(start: Hertz, end: Hertz) -> Self {
        Self { start, end }
    }

    #[must_use]
    pub const fn constant(value: Hertz) -> Self {
        Self::new(value, value)
    }

    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn at(self, sample: usize, sample_count: usize) -> f32 {
        if sample_count == 0 {
            return self.end.as_f32();
        }
        let t = (sample + 1) as f32 / sample_count as f32;
        let start = self.start.as_f32();
        start + (self.end.as_f32() - start) * t
    }
}

impl Default for NoteFrequencyRange {
    fn default() -> Self {
        Self::constant(Hertz::A4)
    }
}

/// Per-sample inputs supplied to one audio-rate script evaluation block.
///
/// Keeping the audio buffers, pitch trajectory, and note-on one-shot together
/// prevents the evaluator's argument list and per-sample source plumbing from
/// drifting as more audio-rate context values are added.
#[derive(Debug, Clone, Copy)]
pub struct AudioBlockInputs<'a> {
    pub in_left: &'a [f32],
    pub in_right: &'a [f32],
    pub note_hz: NoteFrequencyRange,
    pub first_block: bool,
}

/// Stereo output slices filled by one audio-rate script evaluation block.
pub struct AudioBlockOutputs<'a> {
    pub left: &'a mut [f32],
    pub right: &'a mut [f32],
}

/// Persistent per-voice state plus delay-line history slab passed to
/// [`CompiledScript::eval_block_with_history`].
pub struct AudioBlockState<'a> {
    pub regs: &'a mut RegisterFile,
    pub history: &'a mut [f32],
}

/// Number of addressable output slots captured during one evaluation. The
/// dialect decides what each slot means: the audio dialect uses `0 = left`,
/// `1 = right`; the `note_event` dialect uses `0 = pitch`, `1 = vel`,
/// `2 = dur`, `3 = gate`.
const OUT_SLOTS: usize = 4;

/// Output slots captured while running one evaluation. Each slot is `Some(v)`
/// once an `out.<member>` statement has written it (`Op::StoreOut`), and
/// `None` otherwise — a bare `out = expr` writes nothing here and leaves its
/// value on the value stack, so `eval_block` falls back to duplicating the stack
/// top to both unwritten audio channels, and `eval_note` reports unwritten note
/// fields as `None` (pass-through).
#[derive(Debug, Clone, Copy, Default)]
struct OutCapture {
    slots: [Option<f32>; OUT_SLOTS],
}

/// The four note-event outputs a `note_event`-dialect script may write, produced
/// by [`CompiledScript::eval_note`]. Each field is `Some(v)` iff the script wrote
/// that `out.<field>` statement, and `None` otherwise — an unwritten field means
/// the note-graph consumer should pass the source note's value through unchanged.
///
/// No clamping or sentinel interpretation is applied here (the store only
/// sanitizes NaN/Inf to 0); the consumer interprets the raw values — e.g. a
/// negative `vel` to drop a note, or a negative `dur` to restore "plays until
/// cut" — before clamping the survivors into legal ranges.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NoteOutputs {
    pub pitch: Option<f32>,
    pub vel: Option<f32>,
    pub dur: Option<f32>,
    pub gate: Option<f32>,
}

/// Per-voice mutable state for a running script: persistent state cells plus the
/// PRNG stream. Cloned/owned per voice; never shared (the `CompiledScript` is
/// the shared, immutable half).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegisterFile {
    state: [f32; MAX_STATE],
    pulse_buckets: [i64; MAX_STATE],
    pulse_valid: u16,
    delay_cursor: [u32; MAX_DELAYS],
    delay_valid: [u32; MAX_DELAYS],
    prng_seed: u64,
    prng_counter: u64,
}

impl RegisterFile {
    /// Create a register file for `voice_index`, seeded from `global_seed`.
    #[must_use]
    pub fn new(voice_index: u32, global_seed: u64) -> Self {
        let mut rf = Self {
            state: [0.0; MAX_STATE],
            pulse_buckets: [0; MAX_STATE],
            pulse_valid: 0,
            delay_cursor: [0; MAX_DELAYS],
            delay_valid: [0; MAX_DELAYS],
            prng_seed: 0,
            prng_counter: 0,
        };
        rf.reset(voice_index, global_seed);
        rf
    }

    /// Create a register file initialized with `script`'s declared state
    /// initializers and O(1)-cleared delay cursors.
    #[must_use]
    pub fn new_for(script: &CompiledScript, voice_index: u32, global_seed: u64) -> Self {
        let mut rf = Self::new(voice_index, global_seed);
        rf.state = *script.state_inits();
        rf
    }

    /// Reset on note-on / voice-steal: zero the state cells, invalidate pulse
    /// buckets and delay history (O(1) logical clear), and **re-seed** (not
    /// zero) the PRNG so simultaneous voices stay decorrelated while retriggers
    /// remain deterministic (decision #4).
    pub fn reset(&mut self, voice_index: u32, global_seed: u64) {
        self.state = [0.0; MAX_STATE];
        self.pulse_buckets = [0; MAX_STATE];
        self.pulse_valid = 0;
        self.delay_cursor = [0; MAX_DELAYS];
        self.delay_valid = [0; MAX_DELAYS];
        self.prng_seed = splitmix64(global_seed ^ u64::from(voice_index));
        self.prng_counter = 0;
    }

    /// Program-aware reset: restores `script`'s declared state initializers,
    /// invalidates pulse buckets and delay history in O(1), and reseeds PRNG.
    pub fn reset_for(&mut self, script: &CompiledScript, voice_index: u32, global_seed: u64) {
        self.state = *script.state_inits();
        self.pulse_buckets = [0; MAX_STATE];
        self.pulse_valid = 0;
        self.delay_cursor = [0; MAX_DELAYS];
        self.delay_valid = [0; MAX_DELAYS];
        self.prng_seed = splitmix64(global_seed ^ u64::from(voice_index));
        self.prng_counter = 0;
    }

    fn state_get(&self, i: u16) -> f32 {
        self.state.get(i as usize).copied().unwrap_or(0.0)
    }

    /// Store into a state cell, sanitizing NaN/Inf to 0 so a poisoned value can
    /// never persist (decision: two-layer NaN sanitize, this is layer 2).
    /// Returns the sanitized stored value (or `0.0` if out of range) so callers
    /// do not need a redundant `state_get` immediately after writing.
    #[inline]
    fn state_set(&mut self, i: u16, v: f32) -> f32 {
        if let Some(cell) = self.state.get_mut(i as usize) {
            let clean = finite_or_zero(v);
            *cell = clean;
            clean
        } else {
            0.0
        }
    }

    /// Next uniform random in `[0, 1)` from the per-voice stream.
    fn next_unit(&mut self) -> f32 {
        let v = splitmix64_unit(self.prng_seed.wrapping_add(self.prng_counter));
        self.prng_counter = self.prng_counter.wrapping_add(1);
        v
    }
}

/// Reusable, allocation-free register scratch frame for repeated VM
/// evaluations across an audio quantum (e.g. Core V2's per-sample audio kernel).
///
/// Construct once before a block loop, call [`Self::prepare_for`] for the active
/// [`CompiledScript`] to pre-load its scalar constants into the register file,
/// and pass `&mut EvalWorkspace` to [`CompiledScript::eval_audio_sample`] or
/// [`CompiledScript::eval_audio_sample_with_history`]. Call [`Self::prepare_for`]
/// again whenever reusing the workspace for a different script.
pub struct EvalWorkspace {
    regs: [f32; MAX_REGISTERS],
    delay_writes: [f32; MAX_DELAYS],
    prepared_tag: u64,
}

impl EvalWorkspace {
    #[must_use]
    pub fn new() -> Self {
        Self {
            regs: [0.0; MAX_REGISTERS],
            delay_writes: [0.0; MAX_DELAYS],
            prepared_tag: 0,
        }
    }

    /// Pre-load `script`'s scalar constant window into the workspace's register
    /// file once before a per-sample audio loop. No-op when this workspace is
    /// already prepared for `script`'s constant window. Real-time safe.
    #[inline]
    pub fn prepare_for(&mut self, script: &CompiledScript) {
        if self.prepared_tag == script.const_fingerprint {
            return;
        }
        let src_count = usize::from(script.source_count).min(MAX_REGISTERS);
        let base = usize::from(script.scalar_const_base);
        let count = usize::from(script.scalar_const_count);
        for i in 0..count {
            let dst = src_count + i;
            if dst < MAX_REGISTERS {
                self.regs[dst] = script.constants.get(base + i).copied().unwrap_or(0.0);
            }
        }
        self.prepared_tag = script.const_fingerprint;
    }
}

impl Default for EvalWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl CompiledScript {
    #[inline]
    fn mono_output(&self, ws: &EvalWorkspace) -> f32 {
        if self.has_mono_reg {
            finite_or_zero(ws.regs[usize::from(self.mono_reg)])
        } else {
            0.0
        }
    }

    /// Evaluate the script for one control block. `sources` holds the voice's
    /// resolved source values (indexed by source register); `regs` is this
    /// voice's persistent state. Returns the sanitized output offset.
    #[must_use]
    pub fn eval(&self, sources: &[f32], regs: &mut RegisterFile, ctx: &EvalContext) -> f32 {
        let mut ws = EvalWorkspace::new();
        ws.prepare_for(self);
        let mut out = OutCapture::default();
        self.run::<false>(sources, regs, ctx.dt(), &[], &mut ws, &mut out);
        self.mono_output(&ws)
    }

    /// Evaluate a `note_event`-dialect script once for one note event. `sources`
    /// holds the note-field / `in1..in4` values indexed by source register (the
    /// caller builds it from the compiled input list); `regs` is a caller-owned
    /// [`RegisterFile`] (a `note_event` transform is stateless per event, so the
    /// caller resets or discards it between events). Returns the four
    /// [`NoteOutputs`]: `Some(v)` for each `out.<field>` the script wrote, `None`
    /// for an unwritten (pass-through) field. Real-time safe.
    #[must_use]
    pub fn eval_note(&self, sources: &[f32], regs: &mut RegisterFile) -> NoteOutputs {
        let mut ws = EvalWorkspace::new();
        ws.prepare_for(self);
        let mut out = OutCapture::default();
        // A note_event script runs once per event with no per-block/per-sample
        // time integration, so `dt` is 0 (time-based stateful ops simply hold).
        // The transport position is available to the script via the `tick` field.
        self.run::<false>(sources, regs, 0.0, &[], &mut ws, &mut out);
        NoteOutputs {
            pitch: out.slots[0],
            vel: out.slots[1],
            dur: out.slots[2],
            gate: out.slots[3],
        }
    }

    /// Evaluate one native note event using pinned software transcendental math
    /// and explicit signed-zero extrema. Compile constants with the matching
    /// portable frontend. Sources, register reset policy and output sanitization
    /// follow [`Self::eval_note`]; existing evaluator methods retain Host math.
    /// This low-level entry requires nearest-even arithmetic and gradual
    /// underflow. The opaque `crate::PortableNoteProgram` checks the
    /// environment and selects this evaluator for its private compiled program.
    /// Direct callers of this low-level method must provide portable-folded
    /// bytecode themselves; a Host-compiled script does not satisfy that contract.
    #[must_use]
    pub fn eval_note_portable(&self, sources: &[f32], regs: &mut RegisterFile) -> NoteOutputs {
        let mut ws = EvalWorkspace::new();
        ws.prepare_for(self);
        let mut out = OutCapture::default();
        self.run::<true>(sources, regs, 0.0, &[], &mut ws, &mut out);
        NoteOutputs {
            pitch: out.slots[0],
            vel: out.slots[1],
            dur: out.slots[2],
            gate: out.slots[3],
        }
    }

    /// Evaluate a **control-ports**-dialect script (the `Script` module) for one
    /// control block, capturing up to four outputs `out1..out4`
    /// (`RegOp::StoreOut`). The control-rate twin of [`eval_note`](Self::eval_note):
    /// `sources` holds the voice-resolved block constants plus the `in1..in4` port
    /// values indexed by source register, `regs` is this voice's persistent state.
    ///
    /// Slot `i` is `Some(v)` when the program wrote `out{i+1}`; an unwritten higher
    /// slot stays `None` (the module emits `0` / a silent port). Slot 0 additionally
    /// falls back to the mono output register, so a bare `out = expr` still yields
    /// `out1`. Real-time safe.
    #[must_use]
    pub fn eval_multi(
        &self,
        sources: &[f32],
        regs: &mut RegisterFile,
        ctx: &EvalContext,
    ) -> [Option<f32>; OUT_SLOTS] {
        let mut ws = EvalWorkspace::new();
        self.eval_multi_with(sources, regs, ctx.dt(), &mut ws)
    }

    /// Evaluate a multi-output script using a caller-owned [`EvalWorkspace`]
    /// and precomputed `dt` (`1.0 / rate`), avoiding per-evaluation workspace
    /// zero-initialization and reciprocal division. Real-time safe.
    #[must_use]
    #[inline]
    pub fn eval_multi_with(
        &self,
        sources: &[f32],
        regs: &mut RegisterFile,
        dt: f32,
        ws: &mut EvalWorkspace,
    ) -> [Option<f32>; OUT_SLOTS] {
        ws.prepare_for(self);
        let mut out = OutCapture::default();
        self.run::<false>(sources, regs, dt, &[], ws, &mut out);
        let mut slots = out.slots;
        if slots[0].is_none() {
            slots[0] = Some(self.mono_output(ws));
        }
        slots
    }

    /// Evaluate one audio-rate sample into `(left, right)` using a warm
    /// [`EvalWorkspace`] and precomputed `dt`. When `mono_output` is true, an
    /// unwritten right channel duplicates left; otherwise it stays `0.0`.
    /// Real-time safe.
    #[must_use]
    #[inline]
    pub fn eval_audio_sample(
        &self,
        sources: &[f32],
        regs: &mut RegisterFile,
        dt: f32,
        mono_output: bool,
        ws: &mut EvalWorkspace,
    ) -> (f32, f32) {
        self.eval_audio_sample_with_history(sources, regs, dt, mono_output, &mut [], ws)
    }

    /// Evaluate one audio-rate sample into `(left, right)` with a per-instance
    /// delay-line history slab. All `delay_read` ops observe pre-write causal
    /// history `[1, N]`; staged `delay_write` values commit and advance cursors
    /// after evaluation. Real-time safe.
    #[must_use]
    #[inline]
    pub fn eval_audio_sample_with_history(
        &self,
        sources: &[f32],
        regs: &mut RegisterFile,
        dt: f32,
        mono_output: bool,
        history: &mut [f32],
        ws: &mut EvalWorkspace,
    ) -> (f32, f32) {
        ws.prepare_for(self);
        let mut out = OutCapture::default();
        self.run::<false>(sources, regs, dt, history, ws, &mut out);
        let delay_count = self.delay_count();
        for idx in 0..delay_count {
            let spec = self.delays[idx];
            if spec.len > 0 {
                let cursor = regs.delay_cursor[idx];
                let pos = spec.offset.saturating_add(cursor) as usize;
                if let Some(cell) = history.get_mut(pos) {
                    *cell = finite_or_zero(ws.delay_writes[idx]);
                }
                regs.delay_cursor[idx] = if cursor + 1 < spec.len { cursor + 1 } else { 0 };
                if regs.delay_valid[idx] < spec.len {
                    regs.delay_valid[idx] += 1;
                }
            }
        }
        let left = match out.slots[0] {
            Some(v) => v,
            None => self.mono_output(ws),
        };
        let right = match out.slots[1] {
            Some(v) => v,
            None if mono_output => left,
            None => 0.0,
        };
        (left, right)
    }

    /// Run the straight-line register-VM program once over `sources`, writing
    /// the mono result into `self.mono_reg` (if present) and/or multi-out slots
    /// into `out`.
    fn run<const PORTABLE: bool>(
        &self,
        sources: &[f32],
        regs: &mut RegisterFile,
        dt: f32,
        history: &[f32],
        ws: &mut EvalWorkspace,
        out: &mut OutCapture,
    ) {
        let rf = &mut ws.regs;
        let src_count = usize::from(self.source_count).min(MAX_REGISTERS);
        for i in 0..src_count {
            rf[i] = sources.get(i).copied().unwrap_or(0.0);
        }
        let delay_writes = &mut ws.delay_writes;
        for op in &self.code {
            match *op {
                RegOp::LoadConst { dst, idx } => {
                    rf[usize::from(dst)] = self.constants.get(idx as usize).copied().unwrap_or(0.0);
                }
                RegOp::LoadZero { dst } => {
                    rf[usize::from(dst)] = 0.0;
                }

                RegOp::Add { dst, a, b } => {
                    rf[usize::from(dst)] = rf[usize::from(a)] + rf[usize::from(b)];
                }
                RegOp::Sub { dst, a, b } => {
                    rf[usize::from(dst)] = rf[usize::from(a)] - rf[usize::from(b)];
                }
                RegOp::Mul { dst, a, b } => {
                    rf[usize::from(dst)] = rf[usize::from(a)] * rf[usize::from(b)];
                }
                RegOp::Div { dst, a, b } => {
                    rf[usize::from(dst)] = safe_div(rf[usize::from(a)], rf[usize::from(b)]);
                }
                RegOp::Rem { dst, a, b } => {
                    let av = rf[usize::from(a)];
                    let bv = rf[usize::from(b)];
                    rf[usize::from(dst)] = if bv == 0.0 {
                        0.0
                    } else if PORTABLE {
                        libm::fmodf(av, bv)
                    } else {
                        av % bv
                    };
                }

                RegOp::Neg { dst, a } => {
                    rf[usize::from(dst)] = -rf[usize::from(a)];
                }
                RegOp::Not { dst, a } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] == 0.0);
                }

                RegOp::Eq { dst, a, b } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] == rf[usize::from(b)]);
                }
                RegOp::Ne { dst, a, b } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] != rf[usize::from(b)]);
                }
                RegOp::Lt { dst, a, b } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] < rf[usize::from(b)]);
                }
                RegOp::Gt { dst, a, b } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] > rf[usize::from(b)]);
                }
                RegOp::Le { dst, a, b } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] <= rf[usize::from(b)]);
                }
                RegOp::Ge { dst, a, b } => {
                    rf[usize::from(dst)] = b2f(rf[usize::from(a)] >= rf[usize::from(b)]);
                }
                RegOp::And { dst, a, b } => {
                    rf[usize::from(dst)] =
                        b2f(rf[usize::from(a)] != 0.0 && rf[usize::from(b)] != 0.0);
                }
                RegOp::Or { dst, a, b } => {
                    rf[usize::from(dst)] =
                        b2f(rf[usize::from(a)] != 0.0 || rf[usize::from(b)] != 0.0);
                }

                RegOp::Select {
                    dst,
                    cond,
                    then,
                    els,
                } => {
                    rf[usize::from(dst)] = if rf[usize::from(cond)] != 0.0 {
                        rf[usize::from(then)]
                    } else {
                        rf[usize::from(els)]
                    };
                }

                RegOp::Call1 { dst, func, a } => {
                    let args = [rf[usize::from(a)]];
                    rf[usize::from(dst)] = if PORTABLE {
                        func.eval_portable(&args)
                    } else {
                        func.eval(&args)
                    };
                }
                RegOp::Call2 { dst, func, a, b } => {
                    let args = [rf[usize::from(a)], rf[usize::from(b)]];
                    rf[usize::from(dst)] = if PORTABLE {
                        func.eval_portable(&args)
                    } else {
                        func.eval(&args)
                    };
                }
                RegOp::Call3 { dst, func, a, b, c } => {
                    let args = [rf[usize::from(a)], rf[usize::from(b)], rf[usize::from(c)]];
                    rf[usize::from(dst)] = if PORTABLE {
                        func.eval_portable(&args)
                    } else {
                        func.eval(&args)
                    };
                }

                RegOp::LagAlpha { dst, t, rate } => {
                    let tv = rf[usize::from(t)];
                    let rv = rf[usize::from(rate)];
                    rf[usize::from(dst)] = if tv.is_nan() || rv.is_nan() {
                        0.0
                    } else if tv <= 0.0 || rv <= 0.0 {
                        1.0
                    } else {
                        let exponent = -1.0 / (tv * rv);
                        let decay = if PORTABLE {
                            libm::expf(exponent)
                        } else {
                            exponent.exp()
                        };
                        let raw = 1.0 - decay;
                        if PORTABLE {
                            portable_min(portable_max(raw, 0.0), 1.0)
                        } else {
                            raw.clamp(0.0, 1.0)
                        }
                    };
                }
                RegOp::Lag {
                    dst,
                    cell,
                    x,
                    alpha,
                } => {
                    let i = u16::from(cell);
                    let y = regs.state_get(i);
                    let xv = rf[usize::from(x)];
                    let av = rf[usize::from(alpha)];
                    rf[usize::from(dst)] = regs.state_set(i, y + av * (xv - y));
                }
                RegOp::Slew {
                    dst,
                    cell,
                    x,
                    up,
                    down,
                } => {
                    let i = u16::from(cell);
                    let raw_up = rf[usize::from(up)];
                    let raw_down = rf[usize::from(down)];
                    let xv = rf[usize::from(x)];
                    let up_r = if raw_up.is_nan() || raw_up <= 0.0 {
                        0.0
                    } else {
                        raw_up
                    };
                    let down_r = if raw_down.is_nan() || raw_down <= 0.0 {
                        0.0
                    } else {
                        raw_down
                    };
                    let y = regs.state_get(i);
                    let ny = if xv > y {
                        if PORTABLE {
                            portable_min(y + up_r * dt, xv)
                        } else {
                            (y + up_r * dt).min(xv)
                        }
                    } else if xv < y {
                        if PORTABLE {
                            portable_max(y - down_r * dt, xv)
                        } else {
                            (y - down_r * dt).max(xv)
                        }
                    } else {
                        y
                    };
                    rf[usize::from(dst)] = regs.state_set(i, ny);
                }
                RegOp::Sah { dst, cell, x, trig } => {
                    let i = u16::from(cell);
                    let xv = rf[usize::from(x)];
                    let tv = rf[usize::from(trig)];
                    let prev = i.saturating_add(1);
                    let prev_trig = regs.state_get(prev);
                    let held = if tv > 0.0 && prev_trig <= 0.0 {
                        regs.state_set(i, xv)
                    } else {
                        regs.state_get(i)
                    };
                    let _ = regs.state_set(prev, tv);
                    rf[usize::from(dst)] = held;
                }
                RegOp::Accum { dst, cell, x } => {
                    let i = u16::from(cell);
                    let xv = rf[usize::from(x)];
                    rf[usize::from(dst)] = regs.state_set(i, regs.state_get(i) + xv);
                }
                RegOp::AccumReset {
                    dst,
                    cell,
                    x,
                    reset,
                } => {
                    let i = u16::from(cell);
                    let xv = rf[usize::from(x)];
                    let rv = rf[usize::from(reset)];
                    let prev = i.saturating_add(1);
                    let prev_reset = regs.state_get(prev);
                    let sum = if rv > 0.0 && prev_reset <= 0.0 {
                        0.0
                    } else {
                        regs.state_get(i) + xv
                    };
                    let clean = regs.state_set(i, sum);
                    let _ = regs.state_set(prev, rv);
                    rf[usize::from(dst)] = clean;
                }
                RegOp::Delta { dst, cell, x } => {
                    let i = u16::from(cell);
                    let xv = rf[usize::from(x)];
                    let prev = regs.state_get(i);
                    let _ = regs.state_set(i, xv);
                    rf[usize::from(dst)] = xv - prev;
                }
                RegOp::Phasor { dst, cell, rate } => {
                    let i = u16::from(cell);
                    let ph = regs.state_get(i) + rf[usize::from(rate)] * dt;
                    rf[usize::from(dst)] = regs.state_set(i, ph - ph.floor());
                }
                RegOp::PhasorSync {
                    dst,
                    cell,
                    rate,
                    sync,
                } => {
                    let i = u16::from(cell);
                    let rv = rf[usize::from(rate)];
                    let sv = rf[usize::from(sync)];
                    let prev = i.saturating_add(1);
                    let prev_sync = regs.state_get(prev);
                    let ph = if sv > 0.0 && prev_sync <= 0.0 {
                        0.0
                    } else {
                        let p = regs.state_get(i) + rv * dt;
                        p - p.floor()
                    };
                    let clean = regs.state_set(i, ph);
                    let _ = regs.state_set(prev, sv);
                    rf[usize::from(dst)] = clean;
                }
                RegOp::Edge { dst, cell, x } => {
                    let i = u16::from(cell);
                    let xv = rf[usize::from(x)];
                    let prev = regs.state_get(i);
                    let _ = regs.state_set(i, xv);
                    rf[usize::from(dst)] = b2f(xv > 0.0 && prev <= 0.0);
                }
                RegOp::Counter { dst, cell, trig } => {
                    let i = u16::from(cell);
                    let tv = rf[usize::from(trig)];
                    let prev = i.saturating_add(1);
                    let prev_trig = regs.state_get(prev);
                    let count = if tv > 0.0 && prev_trig <= 0.0 {
                        regs.state_set(i, regs.state_get(i) + 1.0)
                    } else {
                        regs.state_get(i)
                    };
                    let _ = regs.state_set(prev, tv);
                    rf[usize::from(dst)] = count;
                }
                RegOp::Rand { dst, lo, hi } => {
                    let lov = rf[usize::from(lo)];
                    let hiv = rf[usize::from(hi)];
                    let u = regs.next_unit();
                    rf[usize::from(dst)] = lov + (hiv - lov) * u;
                }
                RegOp::RandSmooth { dst, cell, rate } => {
                    let i = u16::from(cell);
                    let raw_rate = rf[usize::from(rate)];
                    let rv = if PORTABLE {
                        portable_max(raw_rate, 0.0)
                    } else {
                        raw_rate.max(0.0)
                    };
                    let c1 = i.saturating_add(1);
                    let c2 = i.saturating_add(2);
                    let mut ph = regs.state_get(i);
                    let mut start = regs.state_get(c1);
                    let mut end = regs.state_get(c2);
                    if ph == 0.0 && start == 0.0 && end == 0.0 {
                        start = regs.next_unit();
                        end = regs.next_unit();
                    }
                    ph += rv * dt;
                    if ph >= 1.0 {
                        ph -= ph.floor();
                        start = end;
                        end = regs.next_unit();
                    }
                    regs.state_set(i, ph);
                    regs.state_set(c1, start);
                    regs.state_set(c2, end);
                    let t = ph * ph * (3.0 - 2.0 * ph);
                    rf[usize::from(dst)] = start + t * (end - start);
                }

                RegOp::IndexConst {
                    dst,
                    idx,
                    base,
                    len,
                } => {
                    let raw = rf[usize::from(idx)].floor();
                    let max = len.saturating_sub(1);
                    let off = if raw >= f32::from(max) {
                        max
                    } else if raw >= 0.0 {
                        raw as u16
                    } else {
                        0
                    };
                    let at = base.saturating_add(off) as usize;
                    rf[usize::from(dst)] = self.constants.get(at).copied().unwrap_or(0.0);
                }
                RegOp::TableLin {
                    dst,
                    pos,
                    base,
                    len,
                } => {
                    let pv = rf[usize::from(pos)];
                    let last = len.saturating_sub(1);
                    let upper = f32::from(last);
                    let p = if pv.is_nan() || pv < 0.0 {
                        0.0
                    } else if pv > upper {
                        upper
                    } else {
                        pv
                    };
                    let frac = p - p.floor();
                    let i0 = p.floor() as u16;
                    let i1 = (i0 + 1).min(last);
                    let a = self
                        .constants
                        .get(base.saturating_add(i0) as usize)
                        .copied()
                        .unwrap_or(0.0);
                    let b = self
                        .constants
                        .get(base.saturating_add(i1) as usize)
                        .copied()
                        .unwrap_or(0.0);
                    rf[usize::from(dst)] = a + (b - a) * frac;
                }
                RegOp::TableWrap {
                    dst,
                    pos,
                    base,
                    len,
                } => {
                    let pv = rf[usize::from(pos)];
                    if len <= 1 || !pv.is_finite() {
                        rf[usize::from(dst)] =
                            self.constants.get(base as usize).copied().unwrap_or(0.0);
                    } else {
                        let len_f = f64::from(len);
                        let pf = f64::from(pv);
                        let rem = if PORTABLE {
                            libm::fmod(pf, len_f)
                        } else {
                            pf % len_f
                        };
                        let mut wrapped = if rem < 0.0 { rem + len_f } else { rem };
                        if !wrapped.is_finite() || wrapped >= len_f || wrapped == 0.0 {
                            wrapped = 0.0;
                        }
                        let floor_w = if PORTABLE {
                            libm::floor(wrapped)
                        } else {
                            wrapped.floor()
                        };
                        let mut i0 = if floor_w >= 0.0 && floor_w < len_f {
                            floor_w as usize
                        } else {
                            0
                        };
                        let len_usize = usize::from(len);
                        if i0 >= len_usize {
                            i0 = 0;
                        }
                        let i1 = if i0 + 1 < len_usize { i0 + 1 } else { 0 };
                        let frac = (wrapped - floor_w) as f32;
                        let a = self
                            .constants
                            .get(usize::from(base) + i0)
                            .copied()
                            .unwrap_or(0.0);
                        let b = self
                            .constants
                            .get(usize::from(base) + i1)
                            .copied()
                            .unwrap_or(0.0);
                        rf[usize::from(dst)] = a + (b - a) * frac;
                    }
                }
                RegOp::Z1 { dst, cell, x } => {
                    let i = u16::from(cell);
                    let xv = rf[usize::from(x)];
                    let prev = regs.state_get(i);
                    let _ = regs.state_set(i, xv);
                    rf[usize::from(dst)] = prev;
                }
                RegOp::DcBlock { dst, cell, x } => {
                    let i = u16::from(cell);
                    let xv = finite_or_zero(rf[usize::from(x)]);
                    let r = if dt > 0.0 {
                        let arg = -core::f32::consts::TAU * 10.0 * dt;
                        let raw = if PORTABLE { libm::expf(arg) } else { arg.exp() };
                        if PORTABLE {
                            portable_min(portable_max(raw, 0.0), 0.9999)
                        } else {
                            raw.clamp(0.0, 0.9999)
                        }
                    } else {
                        0.0
                    };
                    let x_prev = regs.state_get(i);
                    let y_prev = regs.state_get(i.saturating_add(1));
                    let y = regs.state_set(i.saturating_add(1), xv - x_prev + r * y_prev);
                    let _ = regs.state_set(i, xv);
                    rf[usize::from(dst)] = y;
                }
                RegOp::DcBlockFixed {
                    dst,
                    cell,
                    x,
                    coeff,
                } => {
                    let i = u16::from(cell);
                    let xv = finite_or_zero(rf[usize::from(x)]);
                    let r = rf[usize::from(coeff)];
                    let x_prev = regs.state_get(i);
                    let y_prev = regs.state_get(i.saturating_add(1));
                    let y = regs.state_set(i.saturating_add(1), xv - x_prev + r * y_prev);
                    let _ = regs.state_set(i, xv);
                    rf[usize::from(dst)] = y;
                }
                RegOp::Pulse {
                    dst,
                    cell,
                    beat,
                    div,
                } => {
                    let bv = rf[usize::from(beat)];
                    let dv = rf[usize::from(div)];
                    let idx = usize::from(cell);
                    let bit = if idx < MAX_STATE { 1u16 << idx } else { 0 };
                    if !bv.is_finite() || !dv.is_finite() || dv <= 0.0 || bit == 0 {
                        regs.pulse_valid &= !bit;
                        rf[usize::from(dst)] = 0.0;
                    } else {
                        let q = f64::from(bv) / f64::from(dv);
                        let bf = if PORTABLE { libm::floor(q) } else { q.floor() };
                        if !bf.is_finite() {
                            regs.pulse_valid &= !bit;
                            rf[usize::from(dst)] = 0.0;
                        } else {
                            let bucket = bf as i64;
                            let was_valid = (regs.pulse_valid & bit) != 0;
                            let prev = regs.pulse_buckets.get(idx).copied().unwrap_or(0);
                            regs.pulse_valid |= bit;
                            if let Some(slot) = regs.pulse_buckets.get_mut(idx) {
                                *slot = bucket;
                            }
                            rf[usize::from(dst)] = if !was_valid || bucket != prev {
                                1.0
                            } else {
                                0.0
                            };
                        }
                    }
                }
                RegOp::PulseNote { dst, beat, div } => {
                    let bv = rf[usize::from(beat)];
                    let dv = rf[usize::from(div)];
                    if !bv.is_finite() || !dv.is_finite() || dv <= 0.0 {
                        rf[usize::from(dst)] = 0.0;
                    } else {
                        let rem = if PORTABLE {
                            Builtin::Mod.eval_portable(&[bv, dv])
                        } else {
                            Builtin::Mod.eval(&[bv, dv])
                        };
                        let half = dv * 0.5;
                        let window = if half < 1.0 { half } else { 1.0 };
                        rf[usize::from(dst)] = b2f(rem < window);
                    }
                }
                RegOp::DelayRead { dst, delay, tap } => {
                    let tv = rf[usize::from(tap)];
                    let slot = usize::from(delay);
                    let spec = self
                        .delays
                        .get(slot)
                        .copied()
                        .unwrap_or(DelayLineSpec { offset: 0, len: 0 });
                    if spec.len == 0 {
                        rf[usize::from(dst)] = 0.0;
                    } else {
                        let len_f = spec.len as f32;
                        let clamped = if !tv.is_finite() || tv < 1.0 {
                            1.0
                        } else if tv > len_f {
                            len_f
                        } else {
                            tv
                        };
                        let k0 = clamped.floor() as u32;
                        let frac = clamped - (k0 as f32);
                        let k1 = if k0 < spec.len { k0 + 1 } else { spec.len };
                        let cursor = regs.delay_cursor.get(slot).copied().unwrap_or(0);
                        let valid = regs.delay_valid.get(slot).copied().unwrap_or(0);
                        let a = if k0 > valid {
                            0.0
                        } else {
                            let pos = (cursor + spec.len - k0) % spec.len;
                            history
                                .get(spec.offset.saturating_add(pos) as usize)
                                .copied()
                                .unwrap_or(0.0)
                        };
                        let b = if k1 > valid {
                            0.0
                        } else {
                            let pos = (cursor + spec.len - k1) % spec.len;
                            history
                                .get(spec.offset.saturating_add(pos) as usize)
                                .copied()
                                .unwrap_or(0.0)
                        };
                        rf[usize::from(dst)] = a + (b - a) * frac;
                    }
                }
                RegOp::DelayWrite { delay, src } => {
                    if let Some(slot) = delay_writes.get_mut(usize::from(delay)) {
                        *slot = finite_or_zero(rf[usize::from(src)]);
                    }
                }
                RegOp::ScaleSnap { dst, x, base, len } => {
                    let p = rf[usize::from(x)];
                    let octave = (p / 12.0).floor();
                    let pc = p - 12.0 * octave;
                    let mut best = 0.0;
                    let mut best_dist = f32::INFINITY;
                    let start = base as usize;
                    let end = start.saturating_add(len as usize);
                    if let Some(table) = self.constants.get(start..end) {
                        for &s in table {
                            let (c0, c1) = if pc < s { (s - 12.0, s) } else { (s, s + 12.0) };
                            let d0 = (pc - c0).abs();
                            if d0 < best_dist {
                                best_dist = d0;
                                best = c0;
                            }
                            let d1 = (pc - c1).abs();
                            if d1 < best_dist {
                                best_dist = d1;
                                best = c1;
                            }
                        }
                    } else {
                        for k in 0..len {
                            let s = self
                                .constants
                                .get(base.saturating_add(k) as usize)
                                .copied()
                                .unwrap_or(0.0);
                            let (c0, c1) = if pc < s { (s - 12.0, s) } else { (s, s + 12.0) };
                            let d0 = (pc - c0).abs();
                            if d0 < best_dist {
                                best_dist = d0;
                                best = c0;
                            }
                            let d1 = (pc - c1).abs();
                            if d1 < best_dist {
                                best_dist = d1;
                                best = c1;
                            }
                        }
                    }
                    rf[usize::from(dst)] = 12.0 * octave + best;
                }

                RegOp::LoadState { dst, cell } => {
                    rf[usize::from(dst)] = regs.state_get(u16::from(cell));
                }
                RegOp::StoreState { cell, src } => {
                    regs.state_set(u16::from(cell), rf[usize::from(src)]);
                }
                RegOp::StoreOut { slot, src } => {
                    let v = finite_or_zero(rf[usize::from(src)]);
                    if let Some(cell) = out.slots.get_mut(slot as usize) {
                        *cell = Some(v);
                    }
                }
            }
        }
    }

    #[must_use]
    pub(crate) fn dt_from_ctx(ctx: &EvalContext) -> f32 {
        ctx.dt()
    }
}

fn b2f(cond: bool) -> f32 {
    if cond { 1.0 } else { 0.0 }
}

#[cfg(test)]
mod tests;

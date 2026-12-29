//! Compile options and entry points for each dialect.
use super::*;

/// Compile-time options supplied by the engine.
#[derive(Debug, Clone, Copy)]
pub struct CompileOptions {
    /// Control rate in Hz — needed to precompute `lag` coefficients (a `lag`
    /// with a constant time folds its alpha here; recompile on a rate change).
    /// At audio rate this is the sample rate (used the same way for `lag`).
    pub control_rate: f32,
    /// Compile for an audio-rate script module. Enables the
    /// audio-only grammar — audio-in sources (`in`/`in_l`/`in_r`), the
    /// `first_sample` one-shot, and `out.left`/`out.right` multi-out — which are
    /// compile errors in a control-rate (Mod Matrix / Script module) script.
    pub audio_rate: bool,
    /// Compile for the `note_event` (NoteScriptTransform) dialect. Enables the
    /// note-event grammar — the note-field reads (`note_pitch`/`note_vel`/
    /// `note_dur`/`tick`) and `Value` inputs (`in1..in4`), and the `out.pitch`/
    /// `out.vel`/`out.dur`/`out.gate` field writes — which are compile errors in
    /// any other dialect. Mutually exclusive with [`Self::audio_rate`] in
    /// practice (a script targets exactly one module kind).
    pub note_event: bool,
    /// Compile for the control-ports `Script` module. Enables the numbered CV
    /// port grammar — `in1..in4` reads (as [`SourceInput::ControlIn`], distinct
    /// from the `note_event` `in1..in4`) and `out1..out4` writes — which are
    /// compile errors in any other dialect. A bare `out` still means `out1`.
    /// Mutually exclusive with [`Self::audio_rate`]/[`Self::note_event`] in
    /// practice; the Mod Matrix's control `scr` scripts leave this `false` and
    /// keep their single-`out`, no-ports contract.
    pub control_ports: bool,
}

impl Default for CompileOptions {
    fn default() -> Self {
        // 48 kHz / 64-sample blocks, control-rate (Mod Matrix `scr` script).
        Self {
            control_rate: 750.0,
            audio_rate: false,
            note_event: false,
            control_ports: false,
        }
    }
}

/// Compile YAMS source into a [`CompiledProgram`], or `None` plus diagnostics.
#[must_use]
pub fn compile(src: &str, opts: &CompileOptions) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    compile_with_note_params(src, opts, false)
}

/// Compile an audio-rate YAMS program whose effective sample rate is already
/// fixed by the caller (e.g. Core V2, which recompiles on any rate or
/// oversampling change). Constant-time `lag`/`smooth` folds its alpha using the
/// exact audio-rate arithmetic order `1.0 - exp((-1.0 / t) / effective_rate)`,
/// removing per-sample `exp()` and unnecessary `sr` source reads.
#[must_use]
pub fn compile_rate_bound_audio_with_ast(
    src: &str,
    effective_sample_rate: f32,
) -> (Option<CompiledProgram>, Program, Vec<Diagnostic>) {
    let opts = CompileOptions {
        control_rate: effective_sample_rate,
        audio_rate: true,
        ..CompileOptions::default()
    };
    let (program, diags) = parse(src);
    let mode = CompilerMode {
        note_params: false,
        portable: false,
        fixed_audio_rate: true,
        optimize: true,
    };
    let (compiled, diags) = compile_parsed(src, &opts, mode, &program, diags);
    (compiled, program, diags)
}

/// Compile YAMS source and return the parsed [`Program`] AST alongside the
/// compilation result, avoiding a second parse for callers that inspect spans
/// or declarations.
#[must_use]
pub fn compile_with_ast(
    src: &str,
    opts: &CompileOptions,
) -> (Option<CompiledProgram>, Program, Vec<Diagnostic>) {
    compile_with_note_params_and_ast(src, opts, false)
}

/// Compile a Note event module whose host supplies ordinary local parameter slots.
/// Legacy Note transforms keep their no-knob grammar through [`compile`].
#[must_use]
pub fn compile_note_with_params(
    src: &str,
    control_rate: f32,
) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    let opts = CompileOptions {
        control_rate,
        note_event: true,
        ..CompileOptions::default()
    };
    compile_with_note_params(src, &opts, true)
}

/// Like [`compile_note_with_params`], returning the parsed [`Program`] AST
/// alongside the compiled program to avoid re-parsing.
#[must_use]
pub fn compile_note_with_params_and_ast(
    src: &str,
    control_rate: f32,
) -> (Option<CompiledProgram>, Program, Vec<Diagnostic>) {
    let opts = CompileOptions {
        control_rate,
        note_event: true,
        ..CompileOptions::default()
    };
    compile_with_note_params_and_ast(src, &opts, true)
}

fn compile_with_note_params(
    src: &str,
    opts: &CompileOptions,
    note_params: bool,
) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    let (compiled, _, diags) = compile_with_note_params_and_ast(src, opts, note_params);
    (compiled, diags)
}

fn compile_with_note_params_and_ast(
    src: &str,
    opts: &CompileOptions,
    note_params: bool,
) -> (Option<CompiledProgram>, Program, Vec<Diagnostic>) {
    let (program, diags) = parse(src);
    let mode = CompilerMode {
        note_params,
        portable: false,
        fixed_audio_rate: false,
        optimize: true,
    };
    let (compiled, diags) = compile_parsed(src, opts, mode, &program, diags);
    (compiled, program, diags)
}

#[cfg(test)]
pub(super) fn compile_unoptimized(
    src: &str,
    opts: &CompileOptions,
    note_params: bool,
) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    let (program, diags) = parse(src);
    let mode = CompilerMode {
        note_params,
        portable: false,
        fixed_audio_rate: false,
        optimize: false,
    };
    compile_parsed(src, opts, mode, &program, diags)
}

/// Compile the native note transform profile with software scalar math.
/// Unlike Host compilation, parser descent is capped at 64 and every AST
/// subtree at 32 levels, including constants. No engine or parameter dialect
/// is enabled. Evaluate through [`PortableNoteProgram::eval_note`], which also
/// checks the required floating-point environment.
///
/// Unversioned V2 semantic break (explicitly approved by the user on
/// 2026-12-13/14): dynamic `lag`/`smooth` (`t <= 0` -> `alpha = 1.0`) and
/// negative `slew` rates (independent non-negative clamping to `0.0`) are
/// unified with Host execution without bumping the persisted schema version.
#[must_use]
pub fn compile_note_portable(src: &str) -> (Option<PortableNoteProgram>, Vec<Diagnostic>) {
    let refuse = |message: String| (None, vec![Diagnostic::error(Span::new(0, 0), message)]);
    if let Err(error) = validate_portable_note_environment() {
        return refuse(error.to_string());
    }
    // Refuse before the parser reads a source of any length.
    if src.len() > MAX_SOURCE_LEN {
        return refuse(too_long(src));
    }
    let opts = CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    };
    let mode = CompilerMode {
        note_params: false,
        portable: true,
        fixed_audio_rate: false,
        optimize: false,
    };
    let (program, diags) = parse_note_portable(src);
    let (compiled, diags) = compile_parsed(src, &opts, mode, &program, diags);
    (compiled.map(PortableNoteProgram), diags)
}

fn too_long(src: &str) -> String {
    format!(
        "script is too long ({} > {MAX_SOURCE_LEN} bytes)",
        src.len()
    )
}

fn compile_parsed(
    src: &str,
    opts: &CompileOptions,
    mode: CompilerMode,
    program: &Program,
    diags: Vec<Diagnostic>,
) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    let mut compiler = Compiler::new(opts, mode, diags);
    if src.len() > MAX_SOURCE_LEN {
        compiler.error(Span::new(0, 0), too_long(src));
    }
    let result = compiler.run(program);
    (result, compiler.diags)
}

//! Frozen compiler from 0049027c; shared types/imports and entry visibility only.
use super::*;
pub(super) fn compile_with_note_params(
    src: &str,
    opts: &CompileOptions,
    note_params: bool,
) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    let (program, diags) = parse(src);
    compile_parsed(src, opts, note_params, false, program, diags)
}

/// Compile the bounded native note transform profile with software scalar math.
/// Unlike Host compilation, parser descent is capped at 64 and every AST
/// subtree at 32 levels, including constants. No engine or parameter dialect
/// is enabled. Evaluate through [`PortableNoteProgram::eval_note`], which also
/// checks the required floating-point environment.
/// Lexer/parser storage failures return `Err` separately from language diagnostics.
/// Parser/AST storage is bounded; compiler tables/program storage remain separate.
pub(super) fn compile_note_portable(
    src: &str,
) -> Result<(Option<PortableNoteProgram>, Vec<Diagnostic>), PortableScriptStorageError> {
    compile_note_portable_with_parser(src, parse_note_portable)
}
fn compile_note_portable_with_parser(
    src: &str,
    parse: impl FnOnce(&str) -> Result<(Program, Vec<Diagnostic>), PortableScriptStorageError>,
) -> Result<(Option<PortableNoteProgram>, Vec<Diagnostic>), PortableScriptStorageError> {
    let opts = CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    };
    if !portable_environment() {
        return Ok((
            None,
            vec![Diagnostic::error(
                Span::new(0, 0),
                PortableNoteEvaluationError::FloatingPointEnvironment.to_string(),
            )],
        ));
    }
    if src.len() > MAX_SOURCE_LEN {
        return Ok((
            None,
            vec![Diagnostic::error(
                Span::new(0, 0),
                format!(
                    "script is too long ({} > {MAX_SOURCE_LEN} bytes)",
                    src.len()
                ),
            )],
        ));
    }
    let (program, diags) = parse(src)?;
    let (program, diagnostics) = compile_parsed(src, &opts, false, true, program, diags);
    Ok((program.map(PortableNoteProgram), diagnostics))
}

fn compile_parsed(
    src: &str,
    opts: &CompileOptions,
    note_params: bool,
    portable: bool,
    program: Program,
    diags: Vec<Diagnostic>,
) -> (Option<CompiledProgram>, Vec<Diagnostic>) {
    let mut compiler = Compiler {
        control_rate: opts.control_rate,
        audio_rate: opts.audio_rate,
        note_event: opts.note_event,
        note_params,
        portable,
        control_ports: opts.control_ports,
        code: Vec::new(),
        constants: Vec::new(),
        inputs: Vec::new(),
        bindings: Vec::new(),
        arrays: Vec::new(),
        states: Vec::new(),
        params: Vec::new(),
        array_storage: 0,
        locals: Vec::new(),
        next_state: 0,
        depth_error: false,
        diags,
    };
    if src.len() > MAX_SOURCE_LEN {
        compiler.error(
            Span::new(0, 0),
            format!(
                "script is too long ({} > {MAX_SOURCE_LEN} bytes)",
                src.len()
            ),
        );
    }
    let result = compiler.run(&program);
    (result, compiler.diags)
}

struct BindingEntry {
    alias: String,
    module: String,
    instance: u32,
    member: String,
}

/// A registered `arr` table: its name and where its elements live in the shared
/// constant pool (`constants[base..base+len]`).
struct ArrayEntry {
    name: String,
    base: u16,
    len: u16,
}

/// A declared `state` cell: its name and the state-register index it owns.
struct StateEntry {
    name: String,
    cell: u16,
}

struct Compiler {
    control_rate: f32,
    audio_rate: bool,
    note_event: bool,
    note_params: bool,
    portable: bool,
    control_ports: bool,
    code: Vec<Op>,
    constants: Vec<f32>,
    inputs: Vec<SourceInput>,
    bindings: Vec<BindingEntry>,
    arrays: Vec<ArrayEntry>,
    states: Vec<StateEntry>,
    /// Declared `param` knobs, in source order — the runtime decls carried onto
    /// the compiled program, and the resolution table for in-script param reads.
    params: Vec<ScriptParamDecl>,
    array_storage: usize,
    locals: Vec<String>,
    next_state: u16,
    depth_error: bool,
    diags: Vec<Diagnostic>,
}

impl Compiler {
    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, message));
    }

    fn warn(&mut self, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::warning(span, message));
    }

    fn run(&mut self, program: &Program) -> Option<CompiledProgram> {
        for b in &program.bindings {
            self.register_binding(b);
        }
        // Arrays are baked into the constant pool *first* so each table occupies
        // a contiguous, never-deduplicated `constants[base..base+len]` slice that
        // `IndexConst` reads directly. Any later `emit_const` appends after them.
        for a in &program.arrays {
            self.register_array(a);
        }
        // Declared `state` cells are allocated before the body compiles, so a
        // forward read/write of `s` resolves to a stable cell index (and any
        // body `lag`/`phasor` cells are allocated after them).
        for s in &program.states {
            self.register_state(s);
        }
        // Declared `param` knobs are registered before the body so an in-script
        // read of a param name resolves to its source register.
        for p in &program.params {
            self.register_param(p);
        }
        for stmt in &program.body {
            match stmt {
                BodyStmt::Local(l) => self.compile_local(l),
                BodyStmt::Assign(a) => self.compile_assign(a),
                BodyStmt::DelayWrite(_) => {}
            }
        }
        self.compile_outputs(&program.outputs);

        // Final caps (per-allocation caps were checked as they were hit).
        let fallback = program.outputs.first().map_or(Span::new(0, 0), |o| o.span);
        if self.code.len() > MAX_INSTRUCTIONS {
            self.error(
                fallback,
                format!(
                    "script is too complex ({} > {MAX_INSTRUCTIONS} instructions)",
                    self.code.len()
                ),
            );
        }

        if self.diags.iter().any(Diagnostic::is_error) {
            return None;
        }
        Some(CompiledProgram {
            script: CompiledScript::try_new(
                std::mem::take(&mut self.code),
                std::mem::take(&mut self.constants),
                self.inputs.len() as u16,
                self.next_state,
            )
            .expect("frozen compiler emits verified stack IR"),
            inputs: std::mem::take(&mut self.inputs),
            params: std::mem::take(&mut self.params),
        })
    }

    // ---- statements -------------------------------------------------------

    fn name_taken(&self, name: &str) -> bool {
        self.bindings.iter().any(|b| b.alias == name)
            || self.arrays.iter().any(|a| a.name == name)
            || self.states.iter().any(|s| s.name == name)
            || self.locals.iter().any(|l| l == name)
            || self.params.iter().any(|p| p.name == name)
    }

    /// Emit a diagnostic if `name` shadows a built-in or collides with an
    /// existing declaration. The single guard shared by every declaration site
    /// (`src` / `arr` / `state` / `let`), so the rules and wording stay in lockstep.
    fn check_unique_name(&mut self, name: &str, span: Span) {
        if symbols::is_reserved(name)
            || (self.note_event && symbols::is_note_event_reserved(name))
            || (self.control_ports && control_ports_reserves(name))
        {
            self.error(span, format!("cannot shadow built-in `{name}`"));
        } else if self.name_taken(name) {
            self.error(span, format!("duplicate name `{name}`"));
        }
    }

    /// Register a `state s = <const>` declaration: allocate one persistent cell
    /// and record `name → cell`. The initializer must fold to `0` (cells reset to
    /// 0 on note-on; a non-zero seed comes from `first_sample` at audio rate).
    fn register_state(&mut self, s: &StateDecl) {
        let name = &s.name.name;
        self.check_unique_name(name, s.name.span);
        match self.const_eval(&s.init) {
            Some(0.0) => {}
            Some(_) => self.error(
                s.init.span(),
                "state cells initialize to 0 (note-on resets all state); seed a non-zero value from `first_sample` in an audio-rate script",
            ),
            None => self.error(s.init.span(), "state initializer must be a constant"),
        }
        let cell = self.alloc_state(1, s.span);
        self.states.push(StateEntry {
            name: name.clone(),
            cell,
        });
    }

    /// Register a `param <name> = <default> [ [min, max] ] [ "label" ] [ "tooltip" ]`
    /// knob. Script / AudioScript modules only — a control-rate Mod Matrix `scr`
    /// script has no knobs. The default and optional range bounds must const-fold.
    fn register_param(&mut self, p: &ParamDecl) {
        let name = &p.name.name;
        // Dialect gate: knobs belong to the two script *modules*, not the Mod Matrix.
        if !self.control_ports && !self.audio_rate && !self.note_params {
            self.error(
                p.name.span,
                "`param` knobs are only available in a Script or AudioScript program",
            );
            return;
        }
        self.check_unique_name(name, p.name.span);
        if self.params.len() >= SCRIPT_MAX_PARAMS {
            self.error(p.span, format!("too many params (max {SCRIPT_MAX_PARAMS})"));
            return;
        }
        // The default (and optional range bounds) must fold to constants.
        let Some(default) = self.const_eval(&p.default) else {
            self.error(p.default.span(), "param default must be a constant");
            return;
        };
        let (min, max) = match &p.range {
            Some((lo, hi)) => match (self.const_eval(lo), self.const_eval(hi)) {
                (Some(lo), Some(hi)) => (lo, hi),
                _ => {
                    self.error(p.span, "param range bounds must be constants");
                    return;
                }
            },
            None => (0.0, 1.0),
        };
        self.params.push(ScriptParamDecl {
            name: name.clone(),
            default,
            min,
            max,
            label: p.label.clone(),
            tooltip: p.tooltip.clone(),
            unit: p.unit,
        });
    }

    fn register_binding(&mut self, b: &Binding) {
        let name = &b.alias.name;
        self.check_unique_name(name, b.alias.span);
        if self.note_event {
            // A note-event script transforms one note event; it has no module
            // graph to sample, so a `src x = module.member` binding would read 0
            // at runtime. Reject it at the source rather than silently zero it.
            self.error(
                b.alias.span,
                "module references are not available in a note-event script",
            );
            return;
        }
        self.bindings.push(BindingEntry {
            alias: name.clone(),
            module: b.address.module.clone(),
            instance: b.address.instance.unwrap_or(1),
            member: b.address.member.clone(),
        });
    }

    fn register_array(&mut self, a: &ArrayDecl) {
        let name = &a.name.name;
        self.check_unique_name(name, a.name.span);
        if a.elements.is_empty() {
            self.error(
                a.span,
                format!("array `{name}` must have at least one element"),
            );
            return;
        }
        if self.arrays.len() >= MAX_ARRAYS {
            self.error(a.span, format!("too many arrays (max {MAX_ARRAYS})"));
        }
        // Fold each element to a constant and bake it contiguously into the pool.
        let base = self.constants.len() as u16;
        for el in &a.elements {
            let Some(v) = self.const_eval(el) else {
                self.error(el.span(), "array elements must be constant");
                self.constants.push(0.0);
                continue;
            };
            self.constants.push(v);
        }
        let len = a.elements.len();
        self.array_storage += len;
        if self.array_storage > MAX_ARRAY_STORAGE {
            self.error(
                a.span,
                format!("array storage exceeds {MAX_ARRAY_STORAGE} elements"),
            );
        }
        self.arrays.push(ArrayEntry {
            name: name.clone(),
            base,
            len: len as u16,
        });
    }

    fn compile_local(&mut self, l: &Local) {
        let name = &l.name.name;
        self.check_unique_name(name, l.name.span);
        self.compile_expr(&l.expr, 0);
        let slot = self.locals.len() as u16;
        self.code.push(Op::StoreLocal(slot));
        self.locals.push(name.clone());
        if self.locals.len() > MAX_LOCALS {
            self.error(l.span, format!("too many locals (max {MAX_LOCALS})"));
        }
    }

    /// Compile a `state`-cell assignment `s = expr` → evaluate the expression and
    /// pop it into the cell (`Op::StoreState`). Stack-neutral, like `let`. Only a
    /// declared `state` name is assignable.
    fn compile_assign(&mut self, a: &Assign) {
        let name = &a.name.name;
        let Some(cell) = self.states.iter().find(|s| s.name == *name).map(|s| s.cell) else {
            if symbols::is_reserved(name)
                || (self.note_event && symbols::is_note_event_reserved(name))
                || (self.control_ports && control_ports_reserves(name))
            {
                self.error(a.name.span, format!("cannot assign to built-in `{name}`"));
            } else if self.name_taken(name) {
                self.error(
                    a.name.span,
                    format!("`{name}` is not a `state` cell; only `state` cells can be assigned"),
                );
            } else {
                self.error(
                    a.name.span,
                    format!(
                        "assignment to undeclared `{name}`; declare it with `state {name} = 0`"
                    ),
                );
            }
            // Still compile the RHS so nested errors in it are reported; the
            // emitted code is discarded (an error path never yields a program).
            self.compile_expr(&a.expr, 0);
            return;
        };
        self.compile_expr(&a.expr, 0);
        self.code.push(Op::StoreState(cell));
    }

    /// Compile the program's output statement(s), validating the channel mix.
    ///
    /// Control-rate: exactly one mono `out` (a channel output or a second `out`
    /// is an error). Audio-rate: either one mono `out` (the
    /// [`eval_block`](crate::CompiledScript::eval_block) fallback duplicates it to both channels) or up
    /// to two channel outputs `out.left`/`out.right` (no duplicate channel, not
    /// mixed with a mono `out`). `note_event`: one or more of `out.pitch`/
    /// `out.vel`/`out.dur`/`out.gate` (no mono, no stereo). A mono `out` leaves
    /// its value on the value stack; every other output emits `Op::StoreOut`
    /// into its slot (`0..3`).
    fn compile_outputs(&mut self, outputs: &[Output]) {
        self.validate_output_channels(outputs);
        for o in outputs {
            self.compile_expr(&o.expr, 0);
            match o.channel {
                // A bare `out` leaves its value on the stack (the VM reads the top
                // as the mono result and duplicates it to both channels).
                OutChannel::Mono => {}
                // Audio left / note pitch share output slot 0; right / vel slot 1.
                // A script is a single dialect, so the slot is unambiguous.
                OutChannel::Left | OutChannel::Pitch => self.code.push(Op::StoreOut(0)),
                OutChannel::Right | OutChannel::Vel => self.code.push(Op::StoreOut(1)),
                OutChannel::Dur => self.code.push(Op::StoreOut(2)),
                OutChannel::Gate => self.code.push(Op::StoreOut(3)),
                // Numbered CV output `out1..out4` → slot `0..3`.
                OutChannel::Out(slot) => self.code.push(Op::StoreOut(slot)),
            }
        }
    }

    /// Validate the set of output statements for the active dialect, emitting a
    /// diagnostic per violation (the emission itself stays simple).
    fn validate_output_channels(&mut self, outputs: &[Output]) {
        // Reject any output member that does not belong to the active dialect.
        for o in outputs {
            if !self.channel_allowed(o.channel) {
                self.error(o.span, channel_reject_msg(o.channel));
            }
        }
        // Audio-rate: a mono `out` and a stereo channel `out` cannot be mixed.
        if self.audio_rate
            && outputs.iter().any(|o| o.channel == OutChannel::Mono)
            && let Some(o) = outputs
                .iter()
                .find(|o| matches!(o.channel, OutChannel::Left | OutChannel::Right))
        {
            self.error(
                o.span,
                "use a single `out` OR `out.left`/`out.right`, not both",
            );
        }
        // Control-ports: a bare `out` is sugar for `out1`, so both target slot 0 —
        // writing both is a duplicate (the second would silently win).
        if self.control_ports
            && outputs.iter().any(|o| o.channel == OutChannel::Mono)
            && let Some(o) = outputs.iter().find(|o| o.channel == OutChannel::Out(0))
        {
            self.error(
                o.span,
                "use `out` OR `out1` (they are the same port), not both",
            );
        }
        // Each channel may appear at most once (a later one would silently win).
        for (channel, label) in [
            (OutChannel::Mono, "out"),
            (OutChannel::Left, "out.left"),
            (OutChannel::Right, "out.right"),
            (OutChannel::Pitch, "out.pitch"),
            (OutChannel::Vel, "out.vel"),
            (OutChannel::Dur, "out.dur"),
            (OutChannel::Gate, "out.gate"),
            (OutChannel::Out(0), "out1"),
            (OutChannel::Out(1), "out2"),
            (OutChannel::Out(2), "out3"),
            (OutChannel::Out(3), "out4"),
        ] {
            self.dup_channel_error(outputs, channel, label);
        }
    }

    /// Whether an output member is legal in the active dialect. A bare mono `out`
    /// is the control/audio result but is *not* a `note_event` output (that
    /// dialect must name a field); stereo channels are audio-only; note fields
    /// are `note_event`-only.
    fn channel_allowed(&self, channel: OutChannel) -> bool {
        match channel {
            OutChannel::Mono => !self.note_event,
            OutChannel::Left | OutChannel::Right => self.audio_rate,
            OutChannel::Pitch | OutChannel::Vel | OutChannel::Dur | OutChannel::Gate => {
                self.note_event
            }
            OutChannel::Out(_) => self.control_ports,
        }
    }

    /// Report the second (and later) occurrence of a duplicated output channel.
    fn dup_channel_error(&mut self, outputs: &[Output], channel: OutChannel, label: &str) {
        for o in outputs.iter().filter(|o| o.channel == channel).skip(1) {
            self.error(o.span, format!("duplicate `{label}`"));
        }
    }

    // ---- expressions ------------------------------------------------------

    fn compile_expr(&mut self, e: &Expr, depth: usize) {
        if depth > MAX_NESTING_DEPTH {
            if !self.depth_error {
                self.error(
                    e.span(),
                    format!("expression nesting too deep (max {MAX_NESTING_DEPTH})"),
                );
                self.depth_error = true;
            }
            self.emit_const(0.0);
            return;
        }
        if let Some(v) = self.const_eval(e) {
            self.emit_const(v);
            return;
        }
        match e {
            Expr::Var { name, span } => self.resolve_var(name, *span),
            Expr::Unary { op, rhs, .. } => {
                self.compile_expr(rhs, depth + 1);
                self.code.push(match op {
                    UnaryOp::Neg => Op::Neg,
                    UnaryOp::Not => Op::Not,
                });
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                self.compile_expr(lhs, depth + 1);
                self.compile_expr(rhs, depth + 1);
                self.code.push(binary_op(*op));
            }
            Expr::Ternary {
                cond, then, els, ..
            } => {
                self.compile_expr(cond, depth + 1);
                self.compile_expr(then, depth + 1);
                self.compile_expr(els, depth + 1);
                self.code.push(Op::Select);
            }
            Expr::Call { name, args, span } => self.compile_call(name, args, *span, depth),
            Expr::Index { name, index, span } => self.compile_index(name, index, *span, depth),
            // Number is always constant (handled above); Error was already
            // reported by the parser. Emit 0 to keep the stack balanced.
            Expr::Number { value, unit, .. } => self.emit_const(fold_duration(*value, *unit)),
            Expr::Error { .. } => self.emit_const(0.0),
        }
    }

    fn resolve_var(&mut self, name: &str, span: Span) {
        if let Some(slot) = self.locals.iter().position(|n| n == name) {
            self.code.push(Op::LoadLocal(slot as u16));
            return;
        }
        // A bare `state` name reads the cell's current value (`Op::LoadState`).
        if let Some(cell) = self.states.iter().find(|s| s.name == name).map(|s| s.cell) {
            self.code.push(Op::LoadState(cell));
            return;
        }
        if let Some(b) = self.bindings.iter().find(|b| b.alias == name) {
            let input = SourceInput::Module {
                module: b.module.clone(),
                instance: b.instance,
                member: b.member.clone(),
            };
            self.push_source(input);
            return;
        }
        // A declared `param` knob reads its own source register (the voice fills
        // it from the host module's stored knob value each block).
        if let Some(decl) = self.params.iter().find(|p| p.name == name) {
            let param_name = decl.name.clone();
            self.push_source(SourceInput::LocalParam(param_name));
            return;
        }
        if let Some(m) = macro_from_name(name) {
            // Macros and context vars are engine-graph modulation sources with no
            // meaning inside a per-event note script — reject rather than resolve
            // to a runtime 0 (the `note_event` mirror of the audio-only gate).
            if self.note_event {
                self.reject_in_note_event(name, span);
            } else {
                self.push_source(SourceInput::Macro(m));
            }
            return;
        }
        if let Some(ctx) = context_from_name(name) {
            if self.note_event {
                self.reject_in_note_event(name, span);
            } else {
                self.push_source(SourceInput::Context(ctx));
            }
            return;
        }
        // Audio-only identifiers (`in`/`in_l`/`in_r`, `first_sample`) resolve only
        // in an audio-rate script; in a control-rate one they are reserved but
        // produce a clear error rather than a confusing "unknown identifier".
        if let Some(ch) = audio_in_channel(name) {
            self.resolve_audio_only(name, span, SourceInput::AudioIn(ch));
            return;
        }
        if name == "first_sample" {
            self.resolve_audio_only(name, span, SourceInput::Context(Context::FirstSample));
            return;
        }
        // Note-event identifiers (`note_pitch`/…, `in1..in4`) resolve only in a
        // `note_event` script; reserved-but-erroring elsewhere (like the audio ones).
        if let Some(field) = note_field(name) {
            self.resolve_note_only(name, span, SourceInput::NoteField(field));
            return;
        }
        if let Some(idx) = note_input(name) {
            // `in1..in4` names both a note-event `Value` input and a control-ports
            // CV input; the active dialect decides which (or neither).
            if self.control_ports {
                self.push_source(SourceInput::ControlIn(idx));
            } else if self.note_event {
                self.push_source(SourceInput::NoteInput(idx));
            } else {
                self.error(
                    span,
                    format!("`{name}` is only available in a note-event or control-ports script"),
                );
                self.emit_const(0.0);
            }
            return;
        }
        // A numbered CV input past the 4-port ceiling in a control-ports script
        // (`in5`, `in0`) gets a clear ceiling error instead of "unknown identifier".
        if self.control_ports && matches!(symbols::input_port_index(name), Some(Err(()))) {
            self.error(span, "only in1..in4 are available (max 4 CV inputs)");
            self.emit_const(0.0);
            return;
        }
        if self.arrays.iter().any(|a| a.name == name) {
            self.error(
                span,
                format!("arrays cannot be used directly in arithmetic; index it with `{name}[i]`"),
            );
            self.emit_const(0.0);
            return;
        }
        self.error(span, format!("unknown identifier `{name}`"));
        self.emit_const(0.0);
    }

    /// Resolve an audio-only identifier, gating it behind `audio_rate`: push its
    /// source register in an audio-rate script, or emit a clear error (and a
    /// placeholder `0`) in a control-rate one. Shared by the audio-in and
    /// `first_sample` resolution paths.
    fn resolve_audio_only(&mut self, name: &str, span: Span, src: SourceInput) {
        if self.audio_rate {
            self.push_source(src);
        } else {
            self.error(
                span,
                format!("`{name}` is only available in an audio-rate script"),
            );
            self.emit_const(0.0);
        }
    }

    /// Resolve a note-event-only identifier, gating it behind `note_event`: push
    /// its source register in a `note_event` script, or emit a clear error (and a
    /// placeholder `0`) in any other dialect. Shared by the note-field and
    /// `in1..in4` resolution paths (the `note_event` mirror of
    /// [`resolve_audio_only`](Self::resolve_audio_only)).
    fn resolve_note_only(&mut self, name: &str, span: Span, src: SourceInput) {
        if self.note_event {
            self.push_source(src);
        } else {
            self.error(
                span,
                format!("`{name}` is only available in a note-event script"),
            );
            self.emit_const(0.0);
        }
    }

    /// Reject an engine-graph modulation source (macro / context var) used inside
    /// a `note_event` script, where it has no meaning and would otherwise resolve
    /// to a runtime `0` with a green "compiled" status. Emits a placeholder `0`.
    fn reject_in_note_event(&mut self, name: &str, span: Span) {
        self.error(
            span,
            format!("`{name}` is not available in a note-event script"),
        );
        self.emit_const(0.0);
    }

    /// Resolve an array name to its `(base, len)` in the constant pool, if any.
    fn find_array(&self, name: &str) -> Option<(u16, u16)> {
        self.arrays
            .iter()
            .find(|a| a.name == name)
            .map(|a| (a.base, a.len))
    }

    fn compile_index(&mut self, name: &str, index: &Expr, span: Span, depth: usize) {
        let Some((base, len)) = self.find_array(name) else {
            if self.name_taken(name)
                || macro_from_name(name).is_some()
                || context_from_name(name).is_some()
            {
                self.error(span, format!("`{name}` is not an array"));
            } else {
                self.error(span, format!("unknown identifier `{name}`"));
            }
            self.emit_const(0.0);
            return;
        };
        // Warn on a provably-constant out-of-bounds index. The runtime floors
        // then clamps (`IndexConst`), so this is never an error — the read is
        // safe — but a literal/folded index outside `0..=len-1` is almost always
        // an author mistake. Only indices `const_eval` can fold are checked here;
        // `len(t)`, sources, and other dynamic indices fall back to the safe
        // runtime clamp.
        if let Some(i) = self.const_eval(index).map(f32::floor)
            && (i < 0.0 || i >= f32::from(len))
        {
            let last = len.saturating_sub(1);
            self.warn(
                span,
                format!(
                    "array index {i} is out of bounds for `{name}` (length {len}, valid 0..={last}); it clamps to the nearest element at runtime"
                ),
            );
        }
        self.compile_expr(index, depth + 1);
        self.code.push(Op::IndexConst { base, len });
    }

    fn compile_call(&mut self, name: &str, args: &[Expr], span: Span, depth: usize) {
        // `len(arr)` is not a stack-argument builtin — it folds to a compile-time
        // constant (the array's element count), so it is handled before the
        // normal function table (an array name is never a stack value).
        if name == "len" {
            self.compile_len(args, span);
            return;
        }
        // `table_lin`/`scale_snap` take an array argument that is never a stack
        // value, so they lower to dedicated opcodes carrying the array's pool
        // location — handled before the normal stack-argument function table.
        if name == "table_lin" {
            self.compile_array_fn(name, args, span, depth, 0, |base, len| Op::TableLin {
                base,
                len,
            });
            return;
        }
        if name == "scale_snap" {
            self.compile_array_fn(name, args, span, depth, 1, |base, len| Op::ScaleSnap {
                base,
                len,
            });
            return;
        }
        let Some(spec) = resolve_fn(name) else {
            self.error(span, format!("unknown function `{name}`"));
            self.emit_const(0.0);
            return;
        };
        let n = args.len();
        let arity_ok = n >= spec.min_arity && n <= spec.max_arity
            // `rand` accepts 0 or 2, never 1.
            && !(matches!(spec.kind, FnKind::Stateful(Stateful::Rand)) && n == 1);
        if !arity_ok {
            self.error(span, format!("wrong number of arguments to `{name}`"));
            for arg in args {
                self.compile_expr(arg, depth + 1);
            }
            self.emit_const(0.0);
            return;
        }
        match spec.kind {
            FnKind::Stateless(builtin) => {
                for arg in args {
                    self.compile_expr(arg, depth + 1);
                }
                self.code.push(Op::Call(builtin));
            }
            FnKind::Stateful(kind) => self.compile_stateful(kind, args, span, depth),
        }
    }

    /// Compile `len(arr)` → a constant equal to the array's element count. The
    /// sole argument must be a bare array name (arrays are not stack values).
    fn compile_len(&mut self, args: &[Expr], span: Span) {
        if args.len() != 1 {
            self.error(span, "wrong number of arguments to `len`");
            self.emit_const(0.0);
            return;
        }
        if let Expr::Var { name, .. } = &args[0]
            && let Some((_, len)) = self.find_array(name)
        {
            self.emit_const(f32::from(len));
            return;
        }
        self.error(
            args[0].span(),
            "expected an array name as the argument to `len`",
        );
        self.emit_const(0.0);
    }

    /// Compile an array-taking builtin (`table_lin`, `scale_snap`) to its
    /// dedicated opcode. `arr_arg` is the index of the array-name argument; the
    /// other argument is the numeric operand pushed onto the stack. The opcode
    /// (built by `make_op` from the resolved `base`/`len`) reads the table
    /// directly from the constant pool — the array is never a stack value.
    fn compile_array_fn(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
        depth: usize,
        arr_arg: usize,
        make_op: impl Fn(u16, u16) -> Op,
    ) {
        if args.len() != 2 {
            self.error(span, format!("wrong number of arguments to `{name}`"));
            for arg in args {
                self.compile_expr(arg, depth + 1);
            }
            self.emit_const(0.0);
            return;
        }
        let val_arg = 1 - arr_arg;
        let Expr::Var { name: arr_name, .. } = &args[arr_arg] else {
            self.error(
                args[arr_arg].span(),
                format!("`{name}` expects an array name as argument {}", arr_arg + 1),
            );
            self.compile_expr(&args[val_arg], depth + 1);
            self.emit_const(0.0);
            return;
        };
        let Some((base, len)) = self.find_array(arr_name) else {
            self.error(
                args[arr_arg].span(),
                format!("`{arr_name}` is not an array"),
            );
            self.compile_expr(&args[val_arg], depth + 1);
            self.emit_const(0.0);
            return;
        };
        self.compile_expr(&args[val_arg], depth + 1);
        self.code.push(make_op(base, len));
    }

    fn compile_stateful(&mut self, kind: Stateful, args: &[Expr], span: Span, depth: usize) {
        let base = self.alloc_state(kind.state_cells(args.len()), span);
        let d = depth + 1;
        match kind {
            Stateful::Lag => {
                self.compile_expr(&args[0], d); // x
                self.emit_lag_alpha(&args[1], d);
                self.code.push(Op::Lag(base));
            }
            Stateful::Slew => {
                self.compile_expr(&args[0], d);
                self.compile_expr(&args[1], d);
                self.compile_expr(&args[2], d);
                self.code.push(Op::Slew(base));
            }
            Stateful::Sah => {
                self.compile_expr(&args[0], d);
                self.compile_expr(&args[1], d);
                self.code.push(Op::Sah(base));
            }
            Stateful::Accum => {
                self.compile_expr(&args[0], d);
                if args.len() == 2 {
                    self.compile_expr(&args[1], d); // reset
                    self.code.push(Op::AccumReset(base));
                } else {
                    self.code.push(Op::Accum(base));
                }
            }
            Stateful::Delta => {
                self.compile_expr(&args[0], d);
                self.code.push(Op::Delta(base));
            }
            Stateful::Phasor => {
                self.compile_expr(&args[0], d); // rate
                if args.len() == 2 {
                    self.compile_expr(&args[1], d); // sync
                    self.code.push(Op::PhasorSync(base));
                } else {
                    self.code.push(Op::Phasor(base));
                }
            }
            Stateful::Edge => {
                self.compile_expr(&args[0], d);
                self.code.push(Op::Edge(base));
            }
            Stateful::Counter => {
                self.compile_expr(&args[0], d);
                self.code.push(Op::Counter(base));
            }
            Stateful::Rand => {
                if args.len() == 2 {
                    self.compile_expr(&args[0], d);
                    self.compile_expr(&args[1], d);
                } else {
                    self.emit_const(0.0);
                    self.emit_const(1.0);
                }
                self.code.push(Op::Rand);
            }
            Stateful::White => {
                self.emit_const(-1.0);
                self.emit_const(1.0);
                self.code.push(Op::Rand);
            }
            Stateful::RandSmooth => {
                self.compile_expr(&args[0], d); // rate
                self.code.push(Op::RandSmooth(base));
            }
            Stateful::Pulse => {
                // pulse(div) = edge((floor(beat) % div) == 0): a single-block
                // trigger at the start of every `div`-th beat. The level-based
                // edge trick only works for an integer divisor ≥ 2 — `div == 1`
                // makes `% 1` permanently 0 (one fire, never re-armed), and
                // `0`/fractional divisors degenerate the same way. Reject those
                // when the divisor is a constant rather than fail silently.
                if let Some(v) = self.const_eval(&args[0])
                    && !(v >= 2.0 && (v - v.floor()).abs() < f32::EPSILON)
                {
                    self.error(
                        span,
                        "pulse(div) needs an integer divisor ≥ 2 (e.g. pulse(4))",
                    );
                }
                self.push_source(SourceInput::Context(Context::Beat));
                self.code.push(Op::Call(Builtin::Floor));
                self.compile_expr(&args[0], d); // div
                self.code.push(Op::Rem);
                self.emit_const(0.0);
                self.code.push(Op::Eq);
                self.code.push(Op::Edge(base));
            }
            Stateful::Z1 | Stateful::DcBlock => {
                self.emit_const(0.0);
            }
        }
    }

    /// Emit the `lag`/`smooth` smoothing coefficient onto the stack.
    ///
    /// Alpha depends on the *evaluation* rate, i.e. how often the `Lag` op steps:
    /// once per block in a control script (`cr`), once per **sample** in an
    /// audio-rate script (`sr`). Only the control rate is known at compile time
    /// ([`CompileOptions::control_rate`]), so a constant time folds its coefficient
    /// here (coefficient caching) for the control dialect; the audio dialect
    /// derives `alpha = 1 - exp(-1 / (t * sr))` at runtime from the `sr` context
    /// var. That keeps the requested time constant honest at any device / offline
    /// render rate — exactly like `slew`/`phasor`, which take their timing from the
    /// evaluator's `dt` rather than a folded constant. Folding it against `cr`
    /// instead would make an audio-rate `smooth(x, 5ms)` smooth one *block size*
    /// too fast (~80 µs at 48 kHz / 64-sample blocks).
    fn emit_lag_alpha(&mut self, time: &Expr, depth: usize) {
        if let Some(t) = self.const_eval(time) {
            if !self.audio_rate {
                self.emit_const(self.lag_alpha(t));
                return;
            }
            // Audio rate, constant time: `-1/t` still folds; only the rate has to
            // be read at runtime. `t <= 0` degenerates to "follow instantly",
            // matching `lag_alpha`.
            if t <= 0.0 {
                self.emit_const(1.0);
                return;
            }
            self.emit_const(-1.0 / t);
            self.push_source(SourceInput::Context(Context::Sr));
            self.code.push(Op::Div); // -1 / (t * sr)
            self.code.push(Op::Call(Builtin::Exp));
            self.code.push(Op::Neg);
            self.emit_const(1.0);
            self.code.push(Op::Add); // 1 - exp(...)
            return;
        }
        // Runtime: 1 - exp(-1 / (t * rate)).  Stack already has x below.
        let rate = if self.audio_rate {
            Context::Sr
        } else {
            Context::Cr
        };
        self.emit_const(1.0);
        self.compile_expr(time, depth + 1);
        self.push_source(SourceInput::Context(rate));
        self.code.push(Op::Mul); // t * rate
        self.code.push(Op::Div); // 1 / (t * rate)
        self.code.push(Op::Neg);
        self.code.push(Op::Call(Builtin::Exp));
        self.code.push(Op::Neg);
        self.emit_const(1.0);
        self.code.push(Op::Add); // 1 - exp(...)
    }

    fn const_eval(&self, expr: &Expr) -> Option<f32> {
        const_eval(expr, self.portable)
    }

    fn lag_alpha(&self, t_seconds: f32) -> f32 {
        if self.control_rate <= 0.0 || t_seconds <= 0.0 {
            return 1.0;
        }
        let exponent = -1.0 / (self.control_rate * t_seconds);
        let decay = if self.portable {
            libm::expf(exponent)
        } else {
            exponent.exp()
        };
        (1.0 - decay).clamp(0.0, 1.0)
    }

    // ---- emit helpers -----------------------------------------------------

    fn emit_const(&mut self, v: f32) {
        let idx = self.intern_const(v);
        self.code.push(Op::PushConst(idx));
    }

    fn intern_const(&mut self, v: f32) -> u16 {
        if let Some(i) = self.constants.iter().position(|&c| {
            if self.portable {
                c.to_bits() == v.to_bits()
            } else {
                c == v || (c.is_nan() && v.is_nan())
            }
        }) {
            return i as u16;
        }
        self.constants.push(v);
        (self.constants.len() - 1) as u16
    }

    fn push_source(&mut self, input: SourceInput) {
        let slot = if let Some(i) = self.inputs.iter().position(|x| *x == input) {
            i as u16
        } else {
            self.inputs.push(input);
            let i = (self.inputs.len() - 1) as u16;
            if self.inputs.len() > MAX_SOURCES {
                self.error(
                    Span::new(0, 0),
                    format!("too many sources (max {MAX_SOURCES})"),
                );
            }
            i
        };
        self.code.push(Op::PushSource(slot));
    }

    fn alloc_state(&mut self, cells: u16, span: Span) -> u16 {
        let base = self.next_state;
        self.next_state = self.next_state.saturating_add(cells);
        if self.next_state as usize > MAX_STATE {
            self.error(span, format!("too much state (max {MAX_STATE} cells)"));
        }
        base
    }
}

// ---- constant folding (shared scalar math via Builtin::eval) ---------------

fn const_eval(e: &Expr, portable: bool) -> Option<f32> {
    match e {
        Expr::Number { value, unit, .. } => Some(fold_duration(*value, *unit)),
        Expr::Var { name, .. } => constant_value(name),
        Expr::Unary { op, rhs, .. } => {
            let v = const_eval(rhs, portable)?;
            Some(match op {
                UnaryOp::Neg => -v,
                UnaryOp::Not => b2f(v == 0.0),
            })
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let a = const_eval(lhs, portable)?;
            let b = const_eval(rhs, portable)?;
            Some(fold_binary(*op, a, b, portable))
        }
        Expr::Ternary {
            cond, then, els, ..
        } => {
            let c = const_eval(cond, portable)?;
            let t = const_eval(then, portable)?;
            let f = const_eval(els, portable)?;
            Some(if c != 0.0 { t } else { f })
        }
        Expr::Call { name, args, .. } => {
            let spec = resolve_fn(name)?;
            let FnKind::Stateless(builtin) = spec.kind else {
                return None;
            };
            if args.len() != builtin.arity() || args.len() > 3 {
                return None;
            }
            let mut vals = [0.0f32; 3];
            for (k, arg) in args.iter().enumerate() {
                vals[k] = const_eval(arg, portable)?;
            }
            Some(if portable {
                builtin.eval_portable(&vals[..args.len()])
            } else {
                builtin.eval(&vals[..args.len()])
            })
        }
        // Indexing needs the compiler's array registry (the constant pool), which
        // a free function cannot see — it is lowered to `IndexConst`, not folded.
        Expr::Index { .. } | Expr::Error { .. } => None,
    }
}

fn fold_duration(value: f64, unit: Option<DurationUnit>) -> f32 {
    let seconds = match unit {
        Some(DurationUnit::Millis) => value * 0.001,
        Some(DurationUnit::Seconds) | None => value,
    };
    seconds as f32
}

fn fold_binary(op: BinaryOp, a: f32, b: f32, portable: bool) -> f32 {
    match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => safe_div(a, b),
        BinaryOp::Rem => {
            if b == 0.0 {
                0.0
            } else if portable {
                libm::fmodf(a, b)
            } else {
                a % b
            }
        }
        BinaryOp::Pow => {
            if portable {
                libm::powf(a, b)
            } else {
                a.powf(b)
            }
        }
        BinaryOp::Eq => b2f(a == b),
        BinaryOp::Ne => b2f(a != b),
        BinaryOp::Lt => b2f(a < b),
        BinaryOp::Gt => b2f(a > b),
        BinaryOp::Le => b2f(a <= b),
        BinaryOp::Ge => b2f(a >= b),
        BinaryOp::And => b2f(a != 0.0 && b != 0.0),
        BinaryOp::Or => b2f(a != 0.0 || b != 0.0),
    }
}

fn binary_op(op: BinaryOp) -> Op {
    match op {
        BinaryOp::Add => Op::Add,
        BinaryOp::Sub => Op::Sub,
        BinaryOp::Mul => Op::Mul,
        BinaryOp::Div => Op::Div,
        BinaryOp::Rem => Op::Rem,
        BinaryOp::Pow => Op::Call(Builtin::Pow),
        BinaryOp::Eq => Op::Eq,
        BinaryOp::Ne => Op::Ne,
        BinaryOp::Lt => Op::Lt,
        BinaryOp::Gt => Op::Gt,
        BinaryOp::Le => Op::Le,
        BinaryOp::Ge => Op::Ge,
        BinaryOp::And => Op::And,
        BinaryOp::Or => Op::Or,
    }
}

fn b2f(cond: bool) -> f32 {
    if cond { 1.0 } else { 0.0 }
}

/// The diagnostic for an output member used in the wrong dialect. A bare mono
/// `out` only reaches here in `note_event` mode (it is allowed everywhere else).
fn channel_reject_msg(channel: OutChannel) -> String {
    match channel {
        OutChannel::Left | OutChannel::Right => {
            "`out.left`/`out.right` (stereo output) is only available in an audio-rate script"
                .to_string()
        }
        OutChannel::Pitch | OutChannel::Vel | OutChannel::Dur | OutChannel::Gate => {
            "`out.pitch`/`out.vel`/`out.dur`/`out.gate` is only available in a note-event script"
                .to_string()
        }
        OutChannel::Mono => {
            "a note-event script writes `out.pitch`/`out.vel`/`out.dur`/`out.gate`, not a bare `out`"
                .to_string()
        }
        OutChannel::Out(_) => {
            "`out1`..`out4` (numbered CV output) is only available in a control-ports (Script module) script"
                .to_string()
        }
    }
}

/// Whether `name` is a control-ports reserved port token (`in1..in4` /
/// `out1..out4`). Those names belong to the `Script` module's CV ports, so a
/// control-ports script cannot bind (`src`/`let`/`state`/`arr`) or assign over
/// them. The caller ANDs this with its `control_ports` flag.
fn control_ports_reserves(name: &str) -> bool {
    symbols::note_input(name).is_some() || matches!(symbols::output_port_index(name), Some(Ok(_)))
}

//! Compile expressions and resolve variables.
use super::*;

impl<S: Storage> Compiler<S> {
    // ---- expressions ------------------------------------------------------

    pub(super) fn compile_expr(&mut self, e: &Expr, depth: usize) {
        if self.storage.failed() {
            return;
        }
        if depth > MAX_NESTING_DEPTH {
            if !self.depth_error {
                self.error(
                    e.span(),
                    format_args!("expression nesting too deep (max {MAX_NESTING_DEPTH})"),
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
                self.storage.push(
                    &mut self.code,
                    match op {
                        UnaryOp::Neg => Op::Neg,
                        UnaryOp::Not => Op::Not,
                    },
                );
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                self.compile_expr(lhs, depth + 1);
                self.compile_expr(rhs, depth + 1);
                self.storage.push(&mut self.code, binary_op(*op));
            }
            Expr::Ternary {
                cond, then, els, ..
            } => {
                self.compile_expr(cond, depth + 1);
                self.compile_expr(then, depth + 1);
                self.compile_expr(els, depth + 1);
                self.storage.push(&mut self.code, Op::Select);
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
        if let Some(idx) = self.locals.iter().position(|n| n == name) {
            if self.optimize {
                if let Some(Some(v)) = self.local_consts.get(idx).copied() {
                    self.emit_const(v);
                    return;
                }
                let phys = self.local_phys.get(idx).copied().unwrap_or(idx as u16);
                self.storage.push(&mut self.code, Op::LoadLocal(phys));
                return;
            }
            self.storage.push(&mut self.code, Op::LoadLocal(idx as u16));
            return;
        }
        // A bare `state` name reads the cell's current value (`Op::LoadState`).
        if let Some(cell) = self.states.iter().find(|s| s.name == name).map(|s| s.cell) {
            self.storage.push(&mut self.code, Op::LoadState(cell));
            return;
        }
        if self.find_delay(name).is_some() {
            self.error(
                span,
                format_args!(
                    "delay line `{name}` cannot be used as a scalar value (use `delay_read` / `delay_write`)"
                ),
            );
            self.emit_const(0.0);
            return;
        }
        if let Some(b) = self.bindings.iter().find(|b| b.alias == name) {
            let input = SourceInput::Module {
                module: self.storage.text(&b.module),
                instance: b.instance,
                member: self.storage.text(&b.member),
            };
            self.push_source(input);
            return;
        }
        // A declared `param` knob reads its own source register (the voice fills
        // it from the host module's stored knob value each block).
        if self.params.iter().any(|p| p.name == name) {
            let param_name = self.storage.text(name);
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
                    format_args!(
                        "`{name}` is only available in a note-event or control-ports script"
                    ),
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
                format_args!(
                    "arrays cannot be used directly in arithmetic; index it with `{name}[i]`"
                ),
            );
            self.emit_const(0.0);
            return;
        }
        self.error(span, format_args!("unknown identifier `{name}`"));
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
                format_args!("`{name}` is only available in an audio-rate script"),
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
                format_args!("`{name}` is only available in a note-event script"),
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
            format_args!("`{name}` is not available in a note-event script"),
        );
        self.emit_const(0.0);
    }

    /// Resolve an array name to its `(base, len)` in the constant pool, if any.
    pub(super) fn find_array(&self, name: &str) -> Option<(u16, u16)> {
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
                self.error(span, format_args!("`{name}` is not an array"));
            } else {
                self.error(span, format_args!("unknown identifier `{name}`"));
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
                format_args!(
                    "array index {i} is out of bounds for `{name}` (length {len}, valid 0..={last}); it clamps to the nearest element at runtime"
                ),
            );
        }
        self.compile_expr(index, depth + 1);
        self.storage
            .push(&mut self.code, Op::IndexConst { base, len });
    }

    pub(super) fn push_source(&mut self, input: SourceInput) {
        let slot = if let Some(i) = self.inputs.iter().position(|x| *x == input) {
            i as u16
        } else {
            self.storage.push(&mut self.inputs, input);
            if self.storage.failed() {
                return;
            }
            let i = (self.inputs.len() - 1) as u16;
            if self.inputs.len() > MAX_SOURCES {
                self.error(
                    Span::new(0, 0),
                    format_args!("too many sources (max {MAX_SOURCES})"),
                );
            }
            i
        };
        self.storage.push(&mut self.code, Op::PushSource(slot));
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

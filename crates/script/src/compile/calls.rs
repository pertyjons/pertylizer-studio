//! Compile function, array and delay calls.
use super::*;

impl<S: Storage> Compiler<S> {
    pub(super) fn compile_call(&mut self, name: &str, args: &[Expr], span: Span, depth: usize) {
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
        if name == "table_wrap" {
            self.compile_array_fn(name, args, span, depth, 0, |base, len| Op::TableWrap {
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
        if name == "delay_read" {
            self.compile_delay_read(args, span, depth);
            return;
        }
        if name == "delay_write" {
            self.error(
                span,
                "`delay_write` is a statement, not an expression (write `delay_write(d, expr)` on its own line)",
            );
            for arg in args {
                self.compile_expr(arg, depth + 1);
            }
            self.emit_const(0.0);
            return;
        }
        let Some(spec) = resolve_fn(name) else {
            self.error(span, format_args!("unknown function `{name}`"));
            self.emit_const(0.0);
            return;
        };
        if !spec.accepts_arity(args.len()) {
            self.error(span, format_args!("wrong number of arguments to `{name}`"));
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
                self.storage.push(&mut self.code, Op::Call(builtin));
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
            self.error(span, format_args!("wrong number of arguments to `{name}`"));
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
                format_args!("`{name}` expects an array name as argument {}", arr_arg + 1),
            );
            self.compile_expr(&args[val_arg], depth + 1);
            self.emit_const(0.0);
            return;
        };
        let Some((base, len)) = self.find_array(arr_name) else {
            self.error(
                args[arr_arg].span(),
                format_args!("`{arr_name}` is not an array"),
            );
            self.compile_expr(&args[val_arg], depth + 1);
            self.emit_const(0.0);
            return;
        };
        self.compile_expr(&args[val_arg], depth + 1);
        self.storage.push(&mut self.code, make_op(base, len));
    }

    fn compile_delay_read(&mut self, args: &[Expr], span: Span, depth: usize) {
        if !self.audio_rate {
            self.error(span, "`delay_read` is only available in audio-rate scripts");
            self.emit_const(0.0);
            return;
        }
        if args.len() != 2 {
            self.error(span, "wrong number of arguments to `delay_read`");
            self.emit_const(0.0);
            return;
        }
        let Expr::Var {
            name: delay_name,
            span: name_span,
        } = &args[0]
        else {
            self.error(
                args[0].span(),
                "`delay_read` expects a delay line name as argument 1",
            );
            self.compile_expr(&args[1], depth + 1);
            self.emit_const(0.0);
            return;
        };
        let Some(idx) = self.find_delay(delay_name) else {
            self.error(
                *name_span,
                format_args!("`{delay_name}` is not a declared delay line"),
            );
            self.compile_expr(&args[1], depth + 1);
            self.emit_const(0.0);
            return;
        };
        self.compile_expr(&args[1], depth + 1);
        self.storage.push(&mut self.code, Op::DelayRead(idx as u8));
    }
}

//! Compile stateful functions and their state cells.
use super::*;

impl<S: Storage> Compiler<S> {
    pub(super) fn compile_stateful(
        &mut self,
        kind: Stateful,
        args: &[Expr],
        span: Span,
        depth: usize,
    ) {
        let cells = if kind == Stateful::Pulse && self.note_event {
            0
        } else {
            kind.state_cells(args.len())
        };
        let base = if cells > 0 {
            self.alloc_state(cells, span)
        } else {
            0
        };
        let d = depth + 1;
        match kind {
            Stateful::Lag => {
                self.compile_expr(&args[0], d); // x
                self.emit_lag_alpha(&args[1], d);
                self.storage.push(&mut self.code, Op::Lag(base));
            }
            Stateful::Slew => {
                self.compile_expr(&args[0], d);
                self.compile_expr(&args[1], d);
                self.compile_expr(&args[2], d);
                self.storage.push(&mut self.code, Op::Slew(base));
            }
            Stateful::Sah => {
                self.compile_expr(&args[0], d);
                self.compile_expr(&args[1], d);
                self.storage.push(&mut self.code, Op::Sah(base));
            }
            Stateful::Accum => {
                self.compile_expr(&args[0], d);
                if args.len() == 2 {
                    self.compile_expr(&args[1], d); // reset
                    self.storage.push(&mut self.code, Op::AccumReset(base));
                } else {
                    self.storage.push(&mut self.code, Op::Accum(base));
                }
            }
            Stateful::Delta => {
                self.compile_expr(&args[0], d);
                self.storage.push(&mut self.code, Op::Delta(base));
            }
            Stateful::Phasor => {
                self.compile_expr(&args[0], d); // rate
                if args.len() == 2 {
                    self.compile_expr(&args[1], d); // sync
                    self.storage.push(&mut self.code, Op::PhasorSync(base));
                } else {
                    self.storage.push(&mut self.code, Op::Phasor(base));
                }
            }
            Stateful::Edge => {
                self.compile_expr(&args[0], d);
                self.storage.push(&mut self.code, Op::Edge(base));
            }
            Stateful::Counter => {
                self.compile_expr(&args[0], d);
                self.storage.push(&mut self.code, Op::Counter(base));
            }
            Stateful::Rand => {
                if args.len() == 2 {
                    self.compile_expr(&args[0], d);
                    self.compile_expr(&args[1], d);
                } else {
                    self.emit_const(0.0);
                    self.emit_const(1.0);
                }
                self.storage.push(&mut self.code, Op::Rand);
            }
            Stateful::White => {
                self.emit_const(-1.0);
                self.emit_const(1.0);
                self.storage.push(&mut self.code, Op::Rand);
            }
            Stateful::RandSmooth => {
                self.compile_expr(&args[0], d); // rate
                self.storage.push(&mut self.code, Op::RandSmooth(base));
            }
            Stateful::Pulse => {
                // `pulse(div)` accepts any positive divisor (including 1, 0.5,
                // 0.25, 1/3, and dynamic divisors). Reject constant div <= 0.
                if let Some(v) = const_eval(&args[0], self.portable)
                    && (!v.is_finite() || v <= 0.0)
                {
                    self.error(
                        span,
                        "pulse(div) needs a positive divisor (e.g. pulse(4), pulse(0.5))",
                    );
                }
                self.push_source(SourceInput::Context(Context::Beat));
                self.compile_expr(&args[0], d); // div
                if self.note_event {
                    self.storage.push(&mut self.code, Op::PulseNote);
                } else {
                    self.storage.push(&mut self.code, Op::Pulse(base));
                }
            }
            Stateful::Z1 => {
                if self.note_event {
                    self.error(span, "`z1`/`prev` is not available in note-event scripts");
                }
                self.compile_expr(&args[0], d);
                self.storage.push(&mut self.code, Op::Z1(base));
            }
            Stateful::DcBlock => {
                if !self.audio_rate {
                    self.error(span, "`dc_block` is only available in audio-rate scripts");
                }
                self.compile_expr(&args[0], d);
                if self.fixed_audio_rate {
                    let r = if self.control_rate > 0.0 {
                        (-core::f32::consts::TAU * 10.0 / self.control_rate)
                            .exp()
                            .clamp(0.0, 0.9999)
                    } else {
                        0.0
                    };
                    let coeff_idx = self.intern_const(r);
                    self.storage.push(
                        &mut self.code,
                        Op::DcBlockFixed {
                            state: base,
                            coeff_idx,
                        },
                    );
                } else {
                    self.storage.push(&mut self.code, Op::DcBlock(base));
                }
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
        let direct_const = const_eval(time, self.portable);
        let propagated_const = if direct_const.is_some() {
            direct_const
        } else {
            self.const_eval(time)
        };
        if let Some(t) = propagated_const {
            if !self.audio_rate {
                self.emit_const(self.lag_alpha(t));
                return;
            }
            // Audio rate, constant time: `t <= 0` degenerates to "follow instantly".
            if t <= 0.0 {
                self.emit_const(1.0);
                return;
            }
            if self.fixed_audio_rate {
                // Account for the ops, `Context::Sr` slot, and extra transient
                // stack entry (`d + 2` vs `d + 1`) that generic audio compilation
                // would use so admission matches authoring checks.
                self.rate_bound_omitted_sr = true;
                self.rate_bound_saved_ops = self
                    .rate_bound_saved_ops
                    .saturating_add(if direct_const.is_some() { 6 } else { 2 });
                self.rate_bound_alpha_sites.push(self.code.len());
                if self.control_rate <= 0.0 {
                    self.emit_const(1.0);
                    return;
                }
                // Preserve exact arithmetic order:
                // - direct constant time used `(-1.0 / t) / sr` -> `1.0 - exp(...)`
                // - local-propagated time previously took the dynamic path
                //   `-1.0 / (t * sr)` -> `(1.0 - exp(...)).clamp(0.0, 1.0)`
                let alpha = if direct_const.is_some() {
                    let exponent = (-1.0_f32 / t) / self.control_rate;
                    1.0_f32 - exponent.exp()
                } else {
                    let exponent = -1.0_f32 / (t * self.control_rate);
                    (1.0_f32 - exponent.exp()).clamp(0.0, 1.0)
                };
                self.emit_const(alpha);
                return;
            }
            if direct_const.is_some() {
                self.emit_const(-1.0 / t);
                self.push_source(SourceInput::Context(Context::Sr));
                self.storage.push(&mut self.code, Op::Div); // -1 / (t * sr)
                self.storage.push(&mut self.code, Op::Call(Builtin::Exp));
                self.storage.push(&mut self.code, Op::Neg);
                self.emit_const(1.0);
                self.storage.push(&mut self.code, Op::Add); // 1 - exp(...)
                return;
            }
            // Generic audio rate with a local-propagated time: keep the exact
            // dynamic `Op::LagAlpha` arithmetic order (`-1 / (t * sr)`).
            self.emit_const(t);
            self.push_source(SourceInput::Context(Context::Sr));
            self.storage.push(&mut self.code, Op::LagAlpha);
            return;
        }
        let rate = if self.audio_rate {
            Context::Sr
        } else {
            Context::Cr
        };
        // Both Host and Portable lower dynamic `lag`/`smooth` to `Op::LagAlpha`,
        // matching constant-time `lag_alpha` (including `t <= 0 -> alpha = 1`).
        self.compile_expr(time, depth + 1);
        self.push_source(SourceInput::Context(rate));
        self.storage.push(&mut self.code, Op::LagAlpha);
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

    pub(super) fn alloc_state(&mut self, cells: u16, span: Span) -> u16 {
        let base = self.next_state;
        self.next_state = self.next_state.saturating_add(cells);
        if self.next_state as usize > MAX_STATE {
            self.error(span, format_args!("too much state (max {MAX_STATE} cells)"));
        }
        base
    }
}

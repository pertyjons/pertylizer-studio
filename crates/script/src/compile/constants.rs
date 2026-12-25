//! Fold and intern constant expressions.
use super::*;

impl<S: Storage> Compiler<S> {
    pub(super) fn const_eval(&self, expr: &Expr) -> Option<f32> {
        if self.optimize {
            self.const_eval_host(expr, 0)
        } else {
            const_eval(expr, self.portable)
        }
    }

    /// Host-mode constant evaluator: extends pure `const_eval` with immutable
    /// compile-time constant `let` bindings and `len(arr)` inside compound
    /// constant expressions. Preserves exact `f32` bits and never folds
    /// side-effecting or array-indexing expressions (so out-of-bounds array
    /// index warnings remain intact).
    fn const_eval_host(&self, e: &Expr, depth: usize) -> Option<f32> {
        if depth > MAX_CONST_EVAL_DEPTH {
            return None;
        }
        match e {
            Expr::Number { value, unit, .. } => Some(fold_duration(*value, *unit)),
            Expr::Var { name, .. } => {
                if let Some(idx) = self.locals.iter().position(|n| n == name) {
                    return self.local_consts.get(idx).copied().flatten();
                }
                constant_value(name)
            }
            Expr::Unary { op, rhs, .. } => {
                let v = self.const_eval_host(rhs, depth + 1)?;
                Some(match op {
                    UnaryOp::Neg => -v,
                    UnaryOp::Not => b2f(v == 0.0),
                })
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let a = self.const_eval_host(lhs, depth + 1)?;
                let b = self.const_eval_host(rhs, depth + 1)?;
                Some(fold_binary(*op, a, b, false))
            }
            Expr::Ternary {
                cond, then, els, ..
            } => {
                let c = self.const_eval_host(cond, depth + 1)?;
                let t = self.const_eval_host(then, depth + 1)?;
                let f = self.const_eval_host(els, depth + 1)?;
                Some(if c != 0.0 { t } else { f })
            }
            Expr::Call { name, args, .. } => {
                if name == "len"
                    && args.len() == 1
                    && let Expr::Var { name: arr_name, .. } = &args[0]
                    && let Some((_, len)) = self.find_array(arr_name)
                {
                    return Some(f32::from(len));
                }
                let spec = resolve_fn(name)?;
                let FnKind::Stateless(builtin) = spec.kind else {
                    return None;
                };
                if args.len() != builtin.arity() || args.len() > 3 {
                    return None;
                }
                let mut vals = [0.0f32; 3];
                for (k, arg) in args.iter().enumerate() {
                    vals[k] = self.const_eval_host(arg, depth + 1)?;
                }
                Some(builtin.eval(&vals[..args.len()]))
            }
            Expr::Index { .. } | Expr::Error { .. } => None,
        }
    }

    // ---- emit helpers -----------------------------------------------------

    pub(super) fn emit_const(&mut self, v: f32) {
        let idx = self.intern_const(v);
        self.storage.push(&mut self.code, Op::PushConst(idx));
    }

    pub(super) fn intern_const(&mut self, v: f32) -> u16 {
        if let Some(i) = self
            .constants
            .iter()
            .position(|&c| c.to_bits() == v.to_bits() || (c.is_nan() && v.is_nan()))
        {
            return i as u16;
        }
        let index = self.constants.len() as u16;
        self.storage.push(&mut self.constants, v);
        index
    }
}

pub(super) const MAX_CONST_EVAL_DEPTH: usize = 64;

pub(super) fn const_eval(e: &Expr, portable: bool) -> Option<f32> {
    const_eval_depth(e, portable, 0)
}

fn const_eval_depth(e: &Expr, portable: bool, depth: usize) -> Option<f32> {
    if depth > MAX_CONST_EVAL_DEPTH {
        return None;
    }
    match e {
        Expr::Number { value, unit, .. } => Some(fold_duration(*value, *unit)),
        Expr::Var { name, .. } => constant_value(name),
        Expr::Unary { op, rhs, .. } => {
            let v = const_eval_depth(rhs, portable, depth + 1)?;
            Some(match op {
                UnaryOp::Neg => -v,
                UnaryOp::Not => b2f(v == 0.0),
            })
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let a = const_eval_depth(lhs, portable, depth + 1)?;
            let b = const_eval_depth(rhs, portable, depth + 1)?;
            Some(fold_binary(*op, a, b, portable))
        }
        Expr::Ternary {
            cond, then, els, ..
        } => {
            let c = const_eval_depth(cond, portable, depth + 1)?;
            let t = const_eval_depth(then, portable, depth + 1)?;
            let f = const_eval_depth(els, portable, depth + 1)?;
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
                vals[k] = const_eval_depth(arg, portable, depth + 1)?;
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

pub(super) fn fold_duration(value: f64, unit: Option<DurationUnit>) -> f32 {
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

fn b2f(cond: bool) -> f32 {
    if cond { 1.0 } else { 0.0 }
}

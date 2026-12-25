//! Stack bounds and the last use of each local.
use super::*;

/// Check whether any rate-bound specialized `PushConst(alpha)` site would have
/// exceeded `MAX_STACK` under generic audio compilation (which pushes one extra
/// transient operand `Context::Sr` on top of the alpha/time constant).
pub(super) fn generic_rate_bound_stack_overflow(
    code: &[Op],
    alpha_sites: &[usize],
) -> Option<usize> {
    let mut depth = 0usize;
    let mut next_site = 0usize;
    for (idx, op) in code.iter().enumerate() {
        let (pops, pushes) = op.stack_effect();
        depth = depth.checked_sub(pops)?.checked_add(pushes)?;
        if alpha_sites.get(next_site).copied() == Some(idx) {
            next_site += 1;
            let generic_peak = depth.saturating_add(1);
            if generic_peak > MAX_STACK {
                return Some(generic_peak);
            }
        }
    }
    None
}

// ---- constant folding (shared scalar math via Builtin::eval) ---------------

/// Find the last statement index in `program` where local `name` is read
/// (`stmt_idx` if never read later; `program.body.len()` if read in any output).
pub(super) fn local_last_use(name: &str, def_idx: usize, program: &Program) -> usize {
    let mut last = def_idx;
    for (idx, stmt) in program.body.iter().enumerate().skip(def_idx + 1) {
        let expr = match stmt {
            BodyStmt::Local(l) => &l.expr,
            BodyStmt::Assign(a) => &a.expr,
            BodyStmt::DelayWrite(w) => &w.expr,
        };
        if expr_uses_var(expr, name, 0) {
            last = idx;
        }
    }
    for out in &program.outputs {
        if expr_uses_var(&out.expr, name, 0) {
            return program.body.len();
        }
    }
    last
}

fn expr_uses_var(expr: &Expr, name: &str, depth: usize) -> bool {
    if depth > MAX_CONST_EVAL_DEPTH {
        return true; // conservative fallback keeps slot live
    }
    match expr {
        Expr::Var { name: n, .. } => n == name,
        Expr::Unary { rhs, .. } => expr_uses_var(rhs, name, depth + 1),
        Expr::Binary { lhs, rhs, .. } => {
            expr_uses_var(lhs, name, depth + 1) || expr_uses_var(rhs, name, depth + 1)
        }
        Expr::Ternary {
            cond, then, els, ..
        } => {
            expr_uses_var(cond, name, depth + 1)
                || expr_uses_var(then, name, depth + 1)
                || expr_uses_var(els, name, depth + 1)
        }
        Expr::Call { args, .. } => args.iter().any(|a| expr_uses_var(a, name, depth + 1)),
        Expr::Index { index, .. } => expr_uses_var(index, name, depth + 1),
        Expr::Number { .. } | Expr::Error { .. } => false,
    }
}

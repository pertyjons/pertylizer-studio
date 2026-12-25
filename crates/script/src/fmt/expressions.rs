//! Render expressions with the fewest parentheses.
use super::*;

#[derive(Clone, Copy)]
enum Assoc {
    Left,
    Right,
    None,
}

fn binary_assoc(op: BinaryOp) -> Assoc {
    match op {
        BinaryOp::Pow => Assoc::Right,
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge => {
            Assoc::None
        }
        BinaryOp::Add
        | BinaryOp::Sub
        | BinaryOp::Mul
        | BinaryOp::Div
        | BinaryOp::Rem
        | BinaryOp::And
        | BinaryOp::Or => Assoc::Left,
    }
}

/// Whether rendering `e` ends in an unparenthesized bare identifier token,
/// which would be misparsed as array indexing if followed immediately by `[`.
pub(super) fn ends_with_var(e: &Expr) -> bool {
    match e {
        Expr::Var { .. } => true,
        Expr::Unary { rhs, .. } => !needs_parens(rhs, 8, false, Assoc::Right) && ends_with_var(rhs),
        Expr::Binary { op, rhs, .. } => {
            !needs_parens(rhs, prec(e), false, binary_assoc(*op)) && ends_with_var(rhs)
        }
        Expr::Ternary { els, .. } => ends_with_var(els),
        Expr::Number { .. } | Expr::Call { .. } | Expr::Index { .. } | Expr::Error { .. } => false,
    }
}

pub(super) fn render_expr(e: &Expr) -> String {
    match e {
        Expr::Number { value, unit, .. } => render_number(*value, *unit),
        Expr::Var { name, .. } => name.clone(),
        Expr::Call { name, args, .. } => {
            let rendered: Vec<String> = args.iter().map(render_expr).collect();
            format!("{name}({})", rendered.join(", "))
        }
        Expr::Index { name, index, .. } => format!("{name}[{}]", render_expr(index)),
        Expr::Unary { op, rhs, .. } => {
            let sym = match op {
                UnaryOp::Neg => "-",
                UnaryOp::Not => "!",
            };
            // Unary is right-associative at level 8 (`--x` parses as `-(-x)`),
            // so avoid redundant parens around nested unary operands that would
            // double parser descent depth on long unary chains.
            format!("{sym}{}", child(rhs, 8, false, Assoc::Right))
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let p = prec(e);
            let assoc = binary_assoc(*op);
            let ls = child(lhs, p, true, assoc);
            let rs = child(rhs, p, false, assoc);
            format!("{ls} {} {rs}", binary_symbol(*op))
        }
        Expr::Ternary {
            cond, then, els, ..
        } => {
            // Ternary is right-associative at level 1: a ternary in `cond`
            // must be parenthesized (`Assoc::Right` parenthesizes an equal-prec
            // left child), while `then` and `els` parse full `expr`/`ternary`.
            format!(
                "{} ? {} : {}",
                child(cond, 1, true, Assoc::Right),
                render_expr(then),
                render_expr(els)
            )
        }
        Expr::Error { .. } => "0".to_string(),
    }
}

fn needs_parens(e: &Expr, parent_prec: u8, is_left: bool, assoc: Assoc) -> bool {
    let cp = prec(e);
    cp < parent_prec
        || (cp == parent_prec
            && match assoc {
                Assoc::Left => !is_left,
                Assoc::Right => is_left,
                Assoc::None => true,
            })
}

/// Render `e` as a child at the given parent precedence, adding parentheses
/// only when precedence/associativity require them.
fn child(e: &Expr, parent_prec: u8, is_left: bool, assoc: Assoc) -> String {
    let s = render_expr(e);
    if needs_parens(e, parent_prec, is_left, assoc) {
        format!("({s})")
    } else {
        s
    }
}

fn prec(e: &Expr) -> u8 {
    match e {
        Expr::Ternary { .. } => 1,
        Expr::Binary { op, .. } => match op {
            BinaryOp::Or => 2,
            BinaryOp::And => 3,
            BinaryOp::Eq | BinaryOp::Ne => 4,
            BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge => 5,
            BinaryOp::Add | BinaryOp::Sub => 6,
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => 7,
            BinaryOp::Pow => 9,
        },
        Expr::Unary { .. } => 8,
        Expr::Number { .. }
        | Expr::Var { .. }
        | Expr::Call { .. }
        | Expr::Index { .. }
        | Expr::Error { .. } => 10,
    }
}

fn binary_symbol(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
        BinaryOp::Pow => "^",
        BinaryOp::Eq => "==",
        BinaryOp::Ne => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Gt => ">",
        BinaryOp::Le => "<=",
        BinaryOp::Ge => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
    }
}

fn render_number(value: f64, unit: Option<crate::ast::DurationUnit>) -> String {
    use crate::ast::DurationUnit;
    // f64 Display already gives the canonical spelling: leading zero present,
    // no trailing zeros, integers without a fraction. The value is raw (50 for
    // `50ms`), so the unit suffix is just appended.
    let n = format!("{value}");
    match unit {
        Some(DurationUnit::Millis) => format!("{n}ms"),
        Some(DurationUnit::Seconds) => format!("{n}s"),
        None => n,
    }
}

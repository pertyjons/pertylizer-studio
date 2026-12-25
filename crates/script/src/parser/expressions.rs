//! Expressions by precedence, with bounded nesting.
use super::*;

impl<S: ParserStorage> Parser<S> {
    // Bound recursive expression descent and constructed subtree depth in both
    // portable (descent 64, tree 32) and Host (descent 128, tree 64) modes so
    // adversarial inputs cannot overflow the call stack while valid 32-deep
    // Host expressions remain accepted by the parser.
    fn enter_expression(&mut self) -> bool {
        let limit = if self.bounded { 64 } else { MAX_HOST_DESCENT };
        if self.descent >= limit {
            let msg = if self.bounded {
                "native note parser descent exceeds 64"
            } else {
                "parser descent exceeds 128"
            };
            self.abort_bounded(msg);
            return false;
        }
        self.descent += 1;
        true
    }

    fn bound_expression(&mut self, expr: Expr) -> Expr {
        let limit = if self.bounded {
            crate::bytecode::MAX_NESTING_DEPTH
        } else {
            MAX_HOST_TREE_DEPTH
        };
        if expression_exceeds_depth(&expr, 1, limit) {
            let msg = if self.bounded {
                "native note expression tree exceeds 32 levels"
            } else {
                "expression tree exceeds 64 levels"
            };
            self.abort_bounded(msg);
            return Expr::Error { span: expr.span() };
        }
        expr
    }
    fn binary(&mut self, op: BinaryOp, lhs: Expr, rhs: Expr) -> Expr {
        let span = lhs.span().to(rhs.span());
        Expr::Binary {
            op,
            lhs: self.storage.child(lhs),
            rhs: self.storage.child(rhs),
            span,
        }
    }
    fn bound_binary(&mut self, op: BinaryOp, lhs: Expr, rhs: Expr) -> Expr {
        let expr = self.binary(op, lhs, rhs);
        self.bound_expression(expr)
    }

    // ---- expressions ------------------------------------------------------

    pub(super) fn expr(&mut self) -> Expr {
        self.ternary()
    }

    fn ternary(&mut self) -> Expr {
        if !self.enter_expression() {
            return Expr::Error {
                span: self.cur_span(),
            };
        }
        let cond = self.logic_or();
        let expr = if self.eat(&TokenKind::Question) {
            let then = self.expr();
            if !self.eat(&TokenKind::Colon) {
                self.error_here("expected ':' in ternary");
            }
            let els = self.ternary();
            let span = cond.span().to(els.span());
            Expr::Ternary {
                cond: self.storage.child(cond),
                then: self.storage.child(then),
                els: self.storage.child(els),
                span,
            }
        } else {
            cond
        };
        self.descent -= 1;
        self.bound_expression(expr)
    }

    fn logic_or(&mut self) -> Expr {
        let mut lhs = self.logic_and();
        while self.eat(&TokenKind::OrOr) {
            let rhs = self.logic_and();
            lhs = self.bound_binary(BinaryOp::Or, lhs, rhs);
        }
        lhs
    }

    fn logic_and(&mut self) -> Expr {
        let mut lhs = self.equality();
        while self.eat(&TokenKind::AndAnd) {
            let rhs = self.equality();
            lhs = self.bound_binary(BinaryOp::And, lhs, rhs);
        }
        lhs
    }

    fn equality(&mut self) -> Expr {
        let lhs = self.relational();
        let op = match self.cur_kind() {
            TokenKind::EqEq => Some(BinaryOp::Eq),
            TokenKind::BangEq => Some(BinaryOp::Ne),
            _ => None,
        };
        let Some(op) = op else { return lhs };
        self.advance();
        let rhs = self.relational();
        let node = self.bound_binary(op, lhs, rhs);
        if matches!(self.cur_kind(), TokenKind::EqEq | TokenKind::BangEq) {
            self.chained_comparison_error(|k| matches!(k, TokenKind::EqEq | TokenKind::BangEq));
        }
        node
    }

    fn relational(&mut self) -> Expr {
        let lhs = self.additive();
        let op = match self.cur_kind() {
            TokenKind::Lt => Some(BinaryOp::Lt),
            TokenKind::Gt => Some(BinaryOp::Gt),
            TokenKind::Le => Some(BinaryOp::Le),
            TokenKind::Ge => Some(BinaryOp::Ge),
            _ => None,
        };
        let Some(op) = op else { return lhs };
        self.advance();
        let rhs = self.additive();
        let node = self.bound_binary(op, lhs, rhs);
        if is_relational(self.cur_kind()) {
            self.chained_comparison_error(is_relational);
        }
        node
    }

    /// Report a non-associative comparison chain and consume the rest of the
    /// chain (so the remaining operands are not re-reported as stray tokens).
    fn chained_comparison_error(&mut self, is_op: fn(&TokenKind) -> bool) {
        self.error_here("comparison operators cannot be chained; parenthesize");
        while is_op(self.cur_kind()) {
            self.advance();
            // Discard the extra operand to keep recovering.
            let _ = self.additive();
        }
    }

    fn additive(&mut self) -> Expr {
        let mut lhs = self.multiplicative();
        loop {
            let op = match self.cur_kind() {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let rhs = self.multiplicative();
            lhs = self.bound_binary(op, lhs, rhs);
        }
        lhs
    }

    fn multiplicative(&mut self) -> Expr {
        let mut lhs = self.unary();
        loop {
            let op = match self.cur_kind() {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Rem,
                _ => break,
            };
            self.advance();
            let rhs = self.unary();
            lhs = self.bound_binary(op, lhs, rhs);
        }
        lhs
    }

    fn unary(&mut self) -> Expr {
        if !self.enter_expression() {
            return Expr::Error {
                span: self.cur_span(),
            };
        }
        let op = match self.cur_kind() {
            TokenKind::Minus => Some(UnaryOp::Neg),
            TokenKind::Bang => Some(UnaryOp::Not),
            _ => None,
        };
        let expr = if let Some(op) = op {
            let start = self.cur_span();
            self.advance();
            let rhs = self.unary();
            let span = start.to(rhs.span());
            Expr::Unary {
                op,
                rhs: self.storage.child(rhs),
                span,
            }
        } else {
            self.power()
        };
        self.descent -= 1;
        self.bound_expression(expr)
    }

    fn power(&mut self) -> Expr {
        let base = self.primary();
        if self.eat(&TokenKind::Caret) {
            // Right-associative: the exponent is a full `unary`.
            let exp = self.unary();
            return self.bound_binary(BinaryOp::Pow, base, exp);
        }
        base
    }

    fn primary(&mut self) -> Expr {
        let span = self.cur_span();
        match self.cur_kind() {
            TokenKind::Number { value, unit, .. } => {
                let (value, unit) = (*value, *unit);
                self.advance();
                Expr::Number { value, unit, span }
            }
            TokenKind::Ident(_) => {
                let name = self.copy_current_text();
                self.advance();
                if self.eat(&TokenKind::LParen) {
                    let (args, end) = self.parse_args();
                    Expr::Call {
                        name,
                        args,
                        span: span.to(end),
                    }
                } else if self.eat(&TokenKind::LBracket) {
                    let index = self.expr();
                    let end = self.cur_span();
                    if !self.eat(&TokenKind::RBracket) {
                        self.error_here("expected ']' to close the index");
                    }
                    Expr::Index {
                        name,
                        index: self.storage.child(index),
                        span: span.to(end),
                    }
                } else {
                    Expr::Var { name, span }
                }
            }
            TokenKind::LParen => {
                self.advance();
                let inner = self.expr();
                if !self.eat(&TokenKind::RParen) {
                    self.error_here("expected ')'");
                }
                // Grouping is structural in the tree; return the inner node.
                inner
            }
            _ => {
                self.error_here("expected an expression");
                Expr::Error { span }
            }
        }
    }

    /// Parse a `(`-opened argument list up to and including `)`. Returns the
    /// args and the span of the closing token (or the error site).
    fn parse_args(&mut self) -> (Vec<Expr>, Span) {
        let mut args = Vec::new();
        if !self.is(&TokenKind::RParen) {
            loop {
                let expr = self.expr();
                self.storage.push_list(&mut args, expr);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let end = self.cur_span();
        if !self.eat(&TokenKind::RParen) {
            self.error_here("expected ',' or ')' in argument list");
        }
        (args, end)
    }
}

const MAX_HOST_DESCENT: usize = 128;
const MAX_HOST_TREE_DEPTH: usize = 64;

fn expression_exceeds_depth(expr: &Expr, depth: usize, limit: usize) -> bool {
    if depth > limit {
        return true;
    }
    match expr {
        Expr::Unary { rhs, .. } | Expr::Index { index: rhs, .. } => {
            expression_exceeds_depth(rhs, depth + 1, limit)
        }
        Expr::Binary { lhs, rhs, .. } => {
            expression_exceeds_depth(rhs, depth + 1, limit)
                || expression_exceeds_depth(lhs, depth + 1, limit)
        }
        Expr::Ternary {
            cond, then, els, ..
        } => {
            expression_exceeds_depth(els, depth + 1, limit)
                || expression_exceeds_depth(then, depth + 1, limit)
                || expression_exceeds_depth(cond, depth + 1, limit)
        }
        Expr::Call { args, .. } => args
            .iter()
            .rev()
            .any(|arg| expression_exceeds_depth(arg, depth + 1, limit)),
        Expr::Number { .. } | Expr::Var { .. } | Expr::Error { .. } => false,
    }
}

fn is_relational(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Lt | TokenKind::Gt | TokenKind::Le | TokenKind::Ge
    )
}

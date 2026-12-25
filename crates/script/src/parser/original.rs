//! Frozen parser from d6495f71; caller visibility, original lexer and child constructor adapters only.
use super::*;
use crate::ast::ExprChild;
use crate::lexer::original::lex;
/// Parse YAMS source into a [`Program`] plus all diagnostics (lexer + parser).
#[must_use]
pub(super) fn parse(src: &str) -> (Program, Vec<Diagnostic>) {
    let (tokens, diags) = lex(src);
    parse_tokens(tokens, diags, false)
}

pub(super) fn parse_bounded_note(
    src: &str,
) -> Result<(Program, Vec<Diagnostic>), PortableScriptStorageError> {
    let (tokens, diags) = lex_bounded_note(src)?;
    Ok(parse_tokens(tokens, diags, true))
}

fn parse_tokens(
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
    bounded: bool,
) -> (Program, Vec<Diagnostic>) {
    let mut parser = Parser {
        tokens,
        pos: 0,
        diags,
        bounded,
        descent: 0,
    };
    let program = parser.program();
    (program, parser.diags)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    diags: Vec<Diagnostic>,
    bounded: bool,
    descent: usize,
}

impl Parser {
    // Only the new native note profile has these additional acceptance limits.
    // Bound every recursive expression cycle and every constructed subtree,
    // including operands discarded during recovery, before it can grow deeper.
    fn enter_expression(&mut self) -> bool {
        if self.bounded && self.descent >= 64 {
            self.abort_bounded("native note parser descent exceeds 64");
            return false;
        }
        self.descent += 1;
        true
    }

    fn abort_bounded(&mut self, message: &str) {
        self.error_here(message);
        self.pos = self.tokens.len().saturating_sub(1);
    }

    fn bound_expression(&mut self, expr: Expr) -> Expr {
        if !self.bounded {
            return expr;
        }
        let mut pending = vec![(&expr, 1usize)];
        while let Some((node, depth)) = pending.pop() {
            if depth > crate::bytecode::MAX_NESTING_DEPTH {
                self.abort_bounded("native note expression tree exceeds 32 levels");
                return Expr::Error { span: expr.span() };
            }
            match node {
                Expr::Unary { rhs, .. } | Expr::Index { index: rhs, .. } => {
                    pending.push((rhs, depth + 1))
                }
                Expr::Binary { lhs, rhs, .. } => {
                    pending.push((lhs, depth + 1));
                    pending.push((rhs, depth + 1));
                }
                Expr::Ternary {
                    cond, then, els, ..
                } => {
                    pending.push((cond, depth + 1));
                    pending.push((then, depth + 1));
                    pending.push((els, depth + 1));
                }
                Expr::Call { args, .. } => pending.extend(args.iter().map(|arg| (arg, depth + 1))),
                Expr::Number { .. } | Expr::Var { .. } | Expr::Error { .. } => {}
            }
        }
        expr
    }

    // ---- cursor -----------------------------------------------------------

    fn cur_kind(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn cur_span(&self) -> Span {
        self.tokens[self.pos].span
    }

    fn advance(&mut self) {
        if !self.is_eof() {
            self.pos += 1;
        }
    }

    fn is_eof(&self) -> bool {
        matches!(self.cur_kind(), TokenKind::Eof)
    }

    fn is(&self, kind: &TokenKind) -> bool {
        self.cur_kind() == kind
    }

    /// Consume the current token if it equals `kind` (unit variants only).
    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.is(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, message));
    }

    fn error_here(&mut self, message: impl Into<String>) {
        let span = self.cur_span();
        self.error(span, message);
    }

    /// Skip tokens until a separator or EOF, then consume the separator. Used
    /// to resynchronize after a statement-level parse error.
    fn recover_to_sep(&mut self) {
        while !matches!(self.cur_kind(), TokenKind::Sep | TokenKind::Eof) {
            self.advance();
        }
        self.eat(&TokenKind::Sep);
    }

    fn skip_seps(&mut self) {
        while self.eat(&TokenKind::Sep) {}
    }

    /// Consume the statement terminator: a separator, or EOF (a missing final
    /// newline is tolerated). Anything else is an error + recovery.
    fn expect_terminator(&mut self) {
        match self.cur_kind() {
            TokenKind::Sep => self.advance(),
            TokenKind::Eof => {}
            _ => {
                self.error_here("expected end of statement");
                self.recover_to_sep();
            }
        }
    }

    fn eat_ident(&mut self) -> Option<Ident> {
        if let TokenKind::Ident(name) = self.cur_kind() {
            let id = Ident {
                name: name.clone(),
                span: self.cur_span(),
            };
            self.advance();
            Some(id)
        } else {
            None
        }
    }

    /// Like [`Self::eat_ident`] but also accepts keyword spellings (`out`,
    /// `src`, `let`) — used for member names so `lfo-1.out` works.
    fn eat_member(&mut self) -> Option<Ident> {
        if let Some(text) = self.cur_kind().ident_text() {
            let id = Ident {
                name: text.to_string(),
                span: self.cur_span(),
            };
            self.advance();
            Some(id)
        } else {
            None
        }
    }

    // ---- program / statements --------------------------------------------

    fn program(&mut self) -> Program {
        self.skip_seps();
        let (bindings, arrays, states, params) = self.parse_header();
        let (body, outputs) = self.parse_body();
        self.skip_seps();
        if !self.is_eof() {
            self.error_here("unexpected token after the 'out' statement");
            while !self.is_eof() {
                self.advance();
            }
        }
        Program {
            bindings,
            arrays,
            states,
            params,
            delays: Vec::new(),
            body,
            outputs,
        }
    }

    /// Parse the header section: `src` bindings, `arr` const-table declarations,
    /// `state` cell declarations, and `param` knob declarations, in any order,
    /// until the body (`let` / assignment / `out`) begins.
    #[allow(clippy::type_complexity)]
    fn parse_header(&mut self) -> (Vec<Binding>, Vec<ArrayDecl>, Vec<StateDecl>, Vec<ParamDecl>) {
        let mut bindings = Vec::new();
        let mut arrays = Vec::new();
        let mut states = Vec::new();
        let mut params = Vec::new();
        loop {
            match self.cur_kind() {
                TokenKind::Src => match self.parse_binding() {
                    Some(b) => bindings.push(b),
                    None => self.recover_to_sep(),
                },
                TokenKind::Arr => match self.parse_array_decl() {
                    Some(a) => arrays.push(a),
                    None => self.recover_to_sep(),
                },
                TokenKind::State => match self.parse_state_decl() {
                    Some(s) => states.push(s),
                    None => self.recover_to_sep(),
                },
                TokenKind::Param => match self.parse_param_decl() {
                    Some(p) => params.push(p),
                    None => self.recover_to_sep(),
                },
                _ => break,
            }
        }
        (bindings, arrays, states, params)
    }

    /// `param <name> = <default> [ '[' <min> ',' <max> ']' ] [ <str> [ <str> ] ]`
    /// — a user-facing knob declaration (dialect-checked by the compiler).
    fn parse_param_decl(&mut self) -> Option<ParamDecl> {
        let start = self.cur_span();
        self.advance(); // `param`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name after 'param'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in param declaration");
            return None;
        }
        let default = self.expr();
        // Optional `[min, max]` range.
        let range = if self.eat(&TokenKind::LBracket) {
            let min = self.expr();
            if !self.eat(&TokenKind::Comma) {
                self.error_here("expected ',' between the param's min and max");
                return None;
            }
            let max = self.expr();
            if !self.eat(&TokenKind::RBracket) {
                self.error_here("expected ']' to close the param range");
                return None;
            }
            Some((min, max))
        } else {
            None
        };
        // Optional positional strings: label first, then tooltip.
        let label = self.eat_str();
        let tooltip = if label.is_some() {
            self.eat_str()
        } else {
            None
        };
        // Optional `unit <token>` clause (e.g. `unit hz`) — a bare `unit`
        // identifier followed by a unit token. An unrecognized token maps to
        // `None`, so scripts stay forward-compatible.
        let unit = if matches!(self.cur_kind(), TokenKind::Ident(n) if n == "unit") {
            self.advance(); // `unit`
            match self.eat_ident() {
                Some(tok) => crate::unit::ParameterUnit::from_token(&tok.name),
                None => {
                    self.error_here("expected a unit token after 'unit' (e.g. hz, db, ms)");
                    crate::unit::ParameterUnit::None
                }
            }
        } else {
            crate::unit::ParameterUnit::None
        };
        let span = start.to(self.cur_span());
        self.expect_terminator();
        Some(ParamDecl {
            name,
            default,
            range,
            label,
            tooltip,
            unit,
            span,
        })
    }

    /// Consume a string-literal token, returning its content (or `None` if the
    /// current token is not a string). Used for the optional `param` label/tooltip.
    fn eat_str(&mut self) -> Option<String> {
        if let TokenKind::Str(s) = self.cur_kind() {
            let s = s.clone();
            self.advance();
            Some(s)
        } else {
            None
        }
    }

    /// `state <name> = <expr>` — declare a persistent state cell.
    fn parse_state_decl(&mut self) -> Option<StateDecl> {
        let start = self.cur_span();
        self.advance(); // `state`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name after 'state'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in state declaration");
            return None;
        }
        let init = self.expr();
        let span = start.to(init.span());
        self.expect_terminator();
        Some(StateDecl { name, init, span })
    }

    fn parse_array_decl(&mut self) -> Option<ArrayDecl> {
        let start = self.cur_span();
        self.advance(); // `arr`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected an array name after 'arr'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in arr declaration");
            return None;
        }
        if !self.eat(&TokenKind::LBracket) {
            self.error_here("expected '[' to begin the array elements");
            return None;
        }
        let mut elements = Vec::new();
        if !self.is(&TokenKind::RBracket) {
            loop {
                elements.push(self.expr());
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let end = self.cur_span();
        if !self.eat(&TokenKind::RBracket) {
            self.error_here("expected ',' or ']' in array elements");
            return None;
        }
        let span = start.to(end);
        self.expect_terminator();
        Some(ArrayDecl {
            name,
            elements,
            span,
        })
    }

    fn parse_binding(&mut self) -> Option<Binding> {
        let start = self.cur_span();
        self.advance(); // `src`
        let Some(alias) = self.eat_ident() else {
            self.error_here("expected an alias name after 'src'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in src binding");
            return None;
        }
        let address = self.parse_address()?;
        let span = start.to(address.span);
        self.expect_terminator();
        Some(Binding {
            alias,
            address,
            span,
        })
    }

    fn parse_address(&mut self) -> Option<ModuleRef> {
        let Some(module) = self.eat_ident() else {
            self.error_here("expected a module name");
            return None;
        };
        let mut instance = None;
        if self.eat(&TokenKind::Minus) {
            match self.cur_kind() {
                TokenKind::Number {
                    value,
                    is_int: true,
                    ..
                } => {
                    instance = Some(*value as u32);
                    self.advance();
                }
                _ => {
                    self.error_here("expected an integer instance number after '-'");
                    return None;
                }
            }
        }
        if !self.eat(&TokenKind::Dot) {
            self.error_here("expected '.' before the member name");
            return None;
        }
        let Some(member) = self.eat_member() else {
            self.error_here("expected a member (port or param) name");
            return None;
        };
        let span = module.span.to(member.span);
        Some(ModuleRef {
            module: module.name,
            instance,
            member: member.name,
            span,
        })
    }

    /// Parse the body: an ordered sequence of `let` locals and `<name> = expr`
    /// state assignments, terminated by one or more `out` statements (a single
    /// mono `out`, or `out.left` / `out.right`). Order is preserved (it matters
    /// for state).
    fn parse_body(&mut self) -> (Vec<BodyStmt>, Vec<Output>) {
        let mut body = Vec::new();
        // Phase 1: body statements (`let` locals, `s = expr` state assigns), up to
        // the first output. A numbered-output identifier (`out1..out4`) ends the
        // body just like the `out` keyword does — both are handled by the output
        // loop below, so outputs always form one contiguous trailing block.
        loop {
            match self.cur_kind() {
                TokenKind::Let => match self.parse_local() {
                    Some(l) => body.push(BodyStmt::Local(l)),
                    None => self.recover_to_sep(),
                },
                // A bare identifier is either a `state` assignment (`s = expr`) or
                // a numbered CV output; the latter ends the body block.
                TokenKind::Ident(_) if self.peek_numbered_output().is_none() => {
                    match self.parse_assign() {
                        Some(a) => body.push(BodyStmt::Assign(a)),
                        None => self.recover_to_sep(),
                    }
                }
                _ => break,
            }
        }
        // Phase 2: the trailing output block — keyword outputs (`out`, `out.left`,
        // `out.pitch`, …) and numbered CV outputs (`out1..out4 = expr`, the
        // control-ports Script module), interleaved in any order. Numbered outputs
        // route here regardless of dialect; the compiler rejects them outside the
        // control-ports dialect (like `out.left` outside audio-rate).
        let mut outputs = Vec::new();
        loop {
            match self.cur_kind() {
                TokenKind::Out => match self.parse_output() {
                    Some(o) => outputs.push(o),
                    None => self.recover_to_sep(),
                },
                TokenKind::Ident(_) => match self.peek_numbered_output() {
                    Some(Ok(slot)) => match self.parse_numbered_output(OutChannel::Out(slot)) {
                        Some(o) => outputs.push(o),
                        None => self.recover_to_sep(),
                    },
                    Some(Err(())) => {
                        self.error_here("only out1..out4 are available (max 4 CV outputs)");
                        self.recover_to_sep();
                    }
                    // An ordinary identifier here is a stray statement after the
                    // output block; stop and let the caller flag the leftover.
                    None => break,
                },
                _ => break,
            }
        }
        if outputs.is_empty() {
            self.error_here("expected 'out = …'");
        }
        (body, outputs)
    }

    /// Classify the current identifier token as a numbered CV output port, if it
    /// spells one (`out1..out4` → `Ok(slot)`, any other all-digit `out<N>` →
    /// `Err`, an ordinary identifier → `None`). Borrows only inside this method so
    /// the caller can dispatch to a `&mut self` parse without a borrow conflict.
    fn peek_numbered_output(&self) -> Option<Result<u8, ()>> {
        if let TokenKind::Ident(name) = self.cur_kind() {
            crate::symbols::output_port_index(name)
        } else {
            None
        }
    }

    /// `out<N> = <expr>` — a numbered CV output statement (control-ports Script
    /// module). The current token is the `out<N>` identifier; `channel` is its
    /// already-resolved [`OutChannel::Out`] slot.
    fn parse_numbered_output(&mut self, channel: OutChannel) -> Option<Output> {
        let start = self.cur_span();
        self.advance(); // the `out<N>` identifier
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' after output port name");
            return None;
        }
        let expr = self.expr();
        let span = start.to(expr.span());
        self.expect_terminator();
        Some(Output {
            channel,
            expr,
            span,
        })
    }

    /// `<name> = <expr>` — a state-cell assignment statement.
    fn parse_assign(&mut self) -> Option<Assign> {
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' (a bare statement must be a `state` assignment)");
            return None;
        }
        let expr = self.expr();
        let span = name.span.to(expr.span());
        self.expect_terminator();
        Some(Assign { name, expr, span })
    }

    fn parse_local(&mut self) -> Option<Local> {
        let start = self.cur_span();
        self.advance(); // `let`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name after 'let'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in let binding");
            return None;
        }
        let expr = self.expr();
        let span = start.to(expr.span());
        self.expect_terminator();
        Some(Local { name, expr, span })
    }

    fn parse_output(&mut self) -> Option<Output> {
        let start = self.cur_span();
        self.advance(); // `out`
        // Optional member selector after `out.`: the stereo multi-out
        // (`left`/`right`, audio-rate) or a note-event field
        // (`pitch`/`vel`/`dur`/`gate`, `note_event`). A bare `out` is mono. The
        // parser is dialect-agnostic; the compiler rejects members that do not
        // belong to the active dialect.
        let channel = if self.eat(&TokenKind::Dot) {
            match self.eat_member() {
                Some(id) if id.name == "left" => OutChannel::Left,
                Some(id) if id.name == "right" => OutChannel::Right,
                Some(id) if id.name == "pitch" => OutChannel::Pitch,
                Some(id) if id.name == "vel" => OutChannel::Vel,
                Some(id) if id.name == "dur" => OutChannel::Dur,
                Some(id) if id.name == "gate" => OutChannel::Gate,
                Some(id) => {
                    self.error(
                        id.span,
                        "expected `left`, `right`, `pitch`, `vel`, `dur`, or `gate` after `out.`",
                    );
                    OutChannel::Mono
                }
                None => {
                    self.error_here("expected a channel or field name after `out.`");
                    return None;
                }
            }
        } else {
            OutChannel::Mono
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in 'out' statement");
            return None;
        }
        let expr = self.expr();
        let span = start.to(expr.span());
        // Outputs need a terminator now that several may follow one another.
        self.expect_terminator();
        Some(Output {
            channel,
            expr,
            span,
        })
    }

    // ---- expressions ------------------------------------------------------

    fn expr(&mut self) -> Expr {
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
                cond: ExprChild::new(cond),
                then: ExprChild::new(then),
                els: ExprChild::new(els),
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
            lhs = self.bound_expression(binary(BinaryOp::Or, lhs, rhs));
        }
        lhs
    }

    fn logic_and(&mut self) -> Expr {
        let mut lhs = self.equality();
        while self.eat(&TokenKind::AndAnd) {
            let rhs = self.equality();
            lhs = self.bound_expression(binary(BinaryOp::And, lhs, rhs));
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
        let node = self.bound_expression(binary(op, lhs, rhs));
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
        let node = self.bound_expression(binary(op, lhs, rhs));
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
            lhs = self.bound_expression(binary(op, lhs, rhs));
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
            lhs = self.bound_expression(binary(op, lhs, rhs));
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
                rhs: ExprChild::new(rhs),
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
            return self.bound_expression(binary(BinaryOp::Pow, base, exp));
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
            TokenKind::Ident(name) => {
                let name = name.clone();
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
                        index: ExprChild::new(index),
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
                args.push(self.expr());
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

fn binary(op: BinaryOp, lhs: Expr, rhs: Expr) -> Expr {
    let span = lhs.span().to(rhs.span());
    Expr::Binary {
        op,
        lhs: ExprChild::new(lhs),
        rhs: ExprChild::new(rhs),
        span,
    }
}

fn is_relational(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Lt | TokenKind::Gt | TokenKind::Le | TokenKind::Ge
    )
}

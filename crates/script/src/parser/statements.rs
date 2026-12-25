//! Locals, assignments, delay writes and outputs.
use super::*;

impl<S: ParserStorage> Parser<S> {
    /// Parse the body: an ordered sequence of `let` locals and `<name> = expr`
    /// state assignments, terminated by one or more `out` statements (a single
    /// mono `out`, or `out.left` / `out.right`). Order is preserved (it matters
    /// for state).
    pub(super) fn parse_body(&mut self) -> (Vec<BodyStmt>, Vec<Output>) {
        let mut body = self.storage.root(Root::Body);
        // Phase 1: body statements (`let` locals, `s = expr` state assigns), up to
        // the first output. A numbered-output identifier (`out1..out4`) ends the
        // body just like the `out` keyword does — both are handled by the output
        // loop below, so outputs always form one contiguous trailing block.
        loop {
            match self.cur_kind() {
                TokenKind::Let => match self.parse_local() {
                    Some(l) => self.storage.push_root(&mut body, BodyStmt::Local(l)),
                    None => self.recover_to_sep(),
                },
                // `delay_write(<name>, <expr>)` statement.
                TokenKind::Ident(name)
                    if name == "delay_write" && matches!(self.peek_kind(1), TokenKind::LParen) =>
                {
                    match self.parse_delay_write() {
                        Some(w) => self.storage.push_root(&mut body, BodyStmt::DelayWrite(w)),
                        None => self.recover_to_sep(),
                    }
                }
                // A bare identifier is either a `state` assignment (`s = expr`) or
                // a numbered CV output; the latter ends the body block.
                TokenKind::Ident(_) if self.peek_numbered_output().is_none() => {
                    match self.parse_assign() {
                        Some(a) => self.storage.push_root(&mut body, BodyStmt::Assign(a)),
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
        let mut outputs = self.storage.root(Root::Outputs);
        loop {
            match self.cur_kind() {
                TokenKind::Out => match self.parse_output() {
                    Some(o) => self.storage.push_root(&mut outputs, o),
                    None => self.recover_to_sep(),
                },
                TokenKind::Ident(_) => match self.peek_numbered_output() {
                    Some(Ok(slot)) => match self.parse_numbered_output(OutChannel::Out(slot)) {
                        Some(o) => self.storage.push_root(&mut outputs, o),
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

    /// `delay_write(<name>, <expr>)` — write one sample into a declared delay line.
    fn parse_delay_write(&mut self) -> Option<DelayWrite> {
        let start = self.cur_span();
        self.advance(); // `delay_write`
        if !self.eat(&TokenKind::LParen) {
            self.error_here("expected '(' after 'delay_write'");
            return None;
        }
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a delay line name as the first argument to 'delay_write'");
            return None;
        };
        if !self.eat(&TokenKind::Comma) {
            self.error_here("expected ',' after delay line name in 'delay_write'");
            return None;
        }
        let expr = self.expr();
        let end = self.cur_span();
        if !self.eat(&TokenKind::RParen) {
            self.error_here("expected ')' to close 'delay_write'");
            return None;
        }
        let span = start.to(end);
        self.expect_terminator();
        Some(DelayWrite { name, expr, span })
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
}

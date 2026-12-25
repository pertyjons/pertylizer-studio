//! Recursive-descent parser: tokens → [`Program`].
//!
//! Follows the grammar documented in `docs/yams.md`. Key behaviours:
//! - **All errors collected** (decision #9): a malformed statement emits a
//!   diagnostic and recovers to the next separator, so later statements still
//!   parse. Lexer diagnostics are threaded in, so callers see one list.
//! - **Comparison operators are non-associative**: `a < b < c` and
//!   `a == b == c` are errors, not silent `(a < b) < c`.
//! - Operator precedence matches the grammar's ten-level ladder.

use crate::ast::{
    ArrayDecl, Assign, BinaryOp, Binding, BodyStmt, DelayDecl, DelayWrite, Expr, Ident, Local,
    ModuleRef, OutChannel, Output, ParamDecl, Program, StateDecl, UnaryOp,
};
use crate::diag::Diagnostic;
use crate::lexer::{Token, TokenKind, lex, lex_bounded_note};
use crate::parser_storage::{Bounded, Host, ParserStorage, PortableParserStorageQuote, Root};
use crate::portable_storage::PortableScriptStorageError;
use crate::span::Span;

mod declarations;
mod expressions;
mod statements;

/// Parse YAMS source into a [`Program`] plus all diagnostics (lexer + parser).
#[must_use]
pub fn parse(src: &str) -> (Program, Vec<Diagnostic>) {
    let (tokens, diags) = lex(src);
    match parse_tokens(tokens, diags, false, Host) {
        Ok(output) => output,
        Err(error) => match error {},
    }
}

/// Parse the portable Note profile with bounded AST storage. Syntax errors
/// stay in diagnostics; resource failures return Err without a partial Program.
pub fn parse_note_portable(
    src: &str,
) -> Result<(Program, Vec<Diagnostic>), PortableScriptStorageError> {
    let quote = PortableParserStorageQuote::for_source(src)?;
    let (tokens, diags) = lex_bounded_note(src)?;
    let (storage, diags) = Bounded::new(quote, diags)?;
    parse_tokens(tokens, diags, true, storage)
}
fn parse_tokens<S: ParserStorage>(
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
    bounded: bool,
    storage: S,
) -> Result<(Program, Vec<Diagnostic>), S::Error> {
    let mut parser = Parser {
        tokens,
        pos: 0,
        diags,
        bounded,
        descent: 0,
        storage,
    };
    let program = parser.program();
    let diags = parser.storage.compact(parser.diags);
    parser.storage.finish()?;
    Ok((program, diags))
}
struct Parser<S: ParserStorage> {
    tokens: Vec<Token>,
    pos: usize,
    diags: Vec<Diagnostic>,
    bounded: bool,
    descent: usize,
    storage: S,
}

impl<S: ParserStorage> Parser<S> {
    fn abort_bounded(&mut self, message: &'static str) {
        self.error_here(message);
        self.pos = self.tokens.len().saturating_sub(1);
    }

    // ---- cursor -----------------------------------------------------------

    fn cur_kind(&self) -> &TokenKind {
        if self.storage.failed() {
            return &TokenKind::Eof;
        }
        &self.tokens[self.pos].kind
    }

    fn peek_kind(&self, offset: usize) -> &TokenKind {
        if self.storage.failed() {
            return &TokenKind::Eof;
        }
        self.tokens
            .get(self.pos.saturating_add(offset))
            .map_or(&TokenKind::Eof, |t| &t.kind)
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

    fn error(&mut self, span: Span, message: &'static str) {
        self.storage.diagnostic(&mut self.diags, span, message);
    }

    fn error_here(&mut self, message: &'static str) {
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
        if matches!(self.cur_kind(), TokenKind::Ident(_)) {
            let id = Ident {
                name: self.copy_current_text(),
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
        if self.cur_kind().ident_text().is_some() {
            let id = Ident {
                name: self.copy_current_text(),
                span: self.cur_span(),
            };
            self.advance();
            Some(id)
        } else {
            None
        }
    }

    fn copy_current_text(&mut self) -> String {
        let kind = &self.tokens[self.pos].kind;
        let source = match kind {
            TokenKind::Str(value) => value.as_str(),
            _ => kind.ident_text().unwrap_or(""),
        };
        self.storage.text(source)
    }
    // ---- program / statements --------------------------------------------

    fn program(&mut self) -> Program {
        self.skip_seps();
        let (bindings, arrays, states, params, delays) = self.parse_header();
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
            delays,
            body,
            outputs,
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod original;
#[cfg(test)]
mod storage_tests;

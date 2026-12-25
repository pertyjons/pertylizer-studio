//! Lexer: source text → tokens with byte spans.
//!
//! Whitespace and comments are skipped — the compiler path does not need
//! trivia (the formatter, decision #11, walks a lossless CST instead). Errors
//! are collected into diagnostics, never fatal: an unknown character emits a
//! diagnostic and lexing resumes at the next character.

use crate::diag::Diagnostic;
use crate::portable_storage::{
    Bounded, Growing, LexStorage, PortableLexStorageQuote, PortableScriptStorageError, reserve,
};
use crate::span::Span;

/// A time-unit suffix on a numeric literal. Folds to seconds at compile time
/// (`ms` ×0.001, `s` ×1) — the lexer keeps the raw value + unit so the
/// formatter can preserve `50ms` rather than `0.05`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurationUnit {
    Millis,
    Seconds,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Keywords.
    Src,
    Let,
    Out,
    Arr,
    /// `state` — declares a persistent, author-addressable difference-equation
    /// cell (custom IIR/feedback memory).
    State,
    /// `param` — declares a user-facing knob (`param drive = 0.5`), Script /
    /// AudioScript modules only.
    Param,
    // Identifier (not a keyword).
    Ident(String),
    /// A double-quoted string literal (`"Drive"`), used for optional `param`
    /// display label / tooltip. No escape sequences (v1).
    Str(String),
    /// Numeric literal. `unit` is set for durations; `is_int` is true for a
    /// bare non-negative integer (used for module instance numbers like the
    /// `1` in `lfo-1`).
    Number {
        value: f64,
        unit: Option<DurationUnit>,
        is_int: bool,
    },
    // Punctuation / operators.
    Question,
    Colon,
    OrOr,
    AndAnd,
    EqEq,
    BangEq,
    Lt,
    Gt,
    Le,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Caret,
    Eq,
    LParen,
    RParen,
    Comma,
    Dot,
    LBracket,
    RBracket,
    /// A run of newlines and/or semicolons (the `separator` production), with
    /// interleaved inline whitespace/comments folded in.
    Sep,
    /// End of input — always the final token.
    Eof,
}

impl TokenKind {
    /// The identifier-or-keyword spelling, if this token is one. Returns the
    /// text for [`TokenKind::Ident`] and for the keyword tokens (`src`, `let`,
    /// `out`) — the parser uses this to accept a keyword spelling as a member
    /// name (e.g. the very common port `lfo-1.out`).
    #[must_use]
    pub fn ident_text(&self) -> Option<&str> {
        match self {
            Self::Ident(name) => Some(name),
            Self::Src => Some("src"),
            Self::Let => Some("let"),
            Self::Out => Some("out"),
            Self::Arr => Some("arr"),
            Self::State => Some("state"),
            Self::Param => Some("param"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// Tokenize `src`, returning the tokens (always ending in [`TokenKind::Eof`])
/// and any diagnostics collected along the way.
#[must_use]
pub fn lex(src: &str) -> (Vec<Token>, Vec<Diagnostic>) {
    match (Lexer::<Growing> {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: Vec::new(),
        diags: Vec::new(),
        policy: std::marker::PhantomData,
    })
    .run()
    {
        Ok(output) => output,
        Err(error) => match error {},
    }
}

/// Native lexical storage only; parser/AST/compiler owners remain separate.
pub fn lex_bounded_note(
    src: &str,
) -> Result<(Vec<Token>, Vec<Diagnostic>), PortableScriptStorageError> {
    let quote = PortableLexStorageQuote::for_source(src)?;
    Lexer::<Bounded> {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: reserve(quote.token_slots().get(), "lexer tokens")?,
        diags: reserve(quote.diagnostic_slots().get(), "lexer diagnostics")?,
        policy: std::marker::PhantomData,
    }
    .run()
}

struct Lexer<'a, S: LexStorage> {
    policy: std::marker::PhantomData<S>,
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
}

impl<S: LexStorage> Lexer<'_, S> {
    fn run(mut self) -> Result<(Vec<Token>, Vec<Diagnostic>), S::Error> {
        loop {
            self.skip_inline();
            let start = self.pos;
            let Some(c) = self.byte_at(self.pos) else {
                self.push(TokenKind::Eof, start, self.pos)?;
                break;
            };
            match c {
                b'\n' | b';' => self.lex_separator(start),
                b'0'..=b'9' => self.lex_number(start),
                b'"' => self.lex_string(start),
                c if is_ident_start(c) => self.lex_ident(start),
                c => self.lex_symbol(start, c),
            }?;
        }
        Ok((self.tokens, self.diags))
    }

    /// Skip spaces, tabs, carriage returns, and `#` comments (to end of line,
    /// without consuming the terminating newline — that is a separator).
    fn skip_inline(&mut self) {
        loop {
            match self.byte_at(self.pos) {
                Some(b' ' | b'\t' | b'\r') => self.pos += 1,
                Some(b'#') => {
                    while !matches!(self.byte_at(self.pos), None | Some(b'\n')) {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn lex_separator(&mut self, start: usize) -> Result<(), S::Error> {
        // Track the end of the last actual separator char so the token span
        // covers the separator run only — not the trailing inline whitespace /
        // comments that `skip_inline` skips past while looking for more.
        let mut end = self.pos;
        loop {
            while matches!(self.byte_at(self.pos), Some(b'\n' | b';')) {
                self.pos += 1;
                end = self.pos;
            }
            self.skip_inline();
            if !matches!(self.byte_at(self.pos), Some(b'\n' | b';')) {
                break;
            }
        }
        self.push(TokenKind::Sep, start, end)
    }

    fn lex_ident(&mut self, start: usize) -> Result<(), S::Error> {
        while matches!(self.byte_at(self.pos), Some(c) if is_ident_continue(c)) {
            self.pos += 1;
        }
        let text = &self.src[start..self.pos];
        let kind = match text {
            "src" => TokenKind::Src,
            "let" => TokenKind::Let,
            "out" => TokenKind::Out,
            "arr" => TokenKind::Arr,
            "state" => TokenKind::State,
            "param" => TokenKind::Param,
            _ => TokenKind::Ident(S::text(text)?),
        };
        self.push(kind, start, self.pos)
    }

    /// Lex a double-quoted string literal (`"Drive"`) for an optional `param`
    /// label / tooltip. No escapes and no multi-line strings (v1): a newline or
    /// EOF before the closing quote is an "unterminated string" error, but a
    /// best-effort [`TokenKind::Str`] with the text so far is still emitted so the
    /// rest of the program keeps parsing (decision #9: collect, don't abort).
    fn lex_string(&mut self, start: usize) -> Result<(), S::Error> {
        self.pos += 1; // opening quote
        let content_start = self.pos;
        while let Some(c) = self.byte_at(self.pos) {
            match c {
                b'"' => {
                    let text = S::text(&self.src[content_start..self.pos])?;
                    self.pos += 1; // closing quote
                    return self.push(TokenKind::Str(text), start, self.pos);
                }
                b'\n' => break,
                _ => self.pos += 1,
            }
        }
        // Unterminated (newline or EOF before the closing quote).
        let text = S::text(&self.src[content_start..self.pos])?;
        S::diagnostic(
            &mut self.diags,
            Span::new(start as u32, self.pos as u32),
            "unterminated string literal",
        )?;
        self.push(TokenKind::Str(text), start, self.pos)
    }

    fn lex_number(&mut self, start: usize) -> Result<(), S::Error> {
        while matches!(self.byte_at(self.pos), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        let mut is_int = true;
        // Fractional part — only if '.' is immediately followed by a digit, so
        // `1.out` lexes as `1` `.` `out` (an address), not `1.` `out`.
        if self.byte_at(self.pos) == Some(b'.')
            && matches!(self.byte_at(self.pos + 1), Some(b'0'..=b'9'))
        {
            is_int = false;
            self.pos += 1;
            while matches!(self.byte_at(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        // Exponent — only when a digit (optionally signed) follows, so `2exp`
        // lexes as `2` `exp`, not a broken exponent.
        if matches!(self.byte_at(self.pos), Some(b'e' | b'E')) && self.exponent_follows() {
            is_int = false;
            self.pos += 1;
            if matches!(self.byte_at(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while matches!(self.byte_at(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let num_end = self.pos;
        let unit = self.lex_unit();
        if unit.is_some() {
            is_int = false;
        }
        let value = match self.src[start..num_end].parse::<f64>() {
            Ok(value) => value,
            Err(_) => {
                S::diagnostic(
                    &mut self.diags,
                    Span::new(start as u32, num_end as u32),
                    "invalid number literal",
                )?;
                0.0
            }
        };
        self.push(
            TokenKind::Number {
                value,
                unit,
                is_int,
            },
            start,
            self.pos,
        )
    }

    /// Whether an exponent (`e`/`E` already at `pos`) is followed by a digit,
    /// possibly with a leading sign.
    fn exponent_follows(&self) -> bool {
        match self.byte_at(self.pos + 1) {
            Some(b'0'..=b'9') => true,
            Some(b'+' | b'-') => matches!(self.byte_at(self.pos + 2), Some(b'0'..=b'9')),
            _ => false,
        }
    }

    /// Try to consume a `ms`/`s` duration suffix at `pos`. Only matches when
    /// the suffix is not followed by an identifier char, so `2sin` stays
    /// `2` `sin`.
    fn lex_unit(&mut self) -> Option<DurationUnit> {
        let followed_by_ident = |b: Option<u8>| matches!(b, Some(c) if is_ident_continue(c));
        if self.byte_at(self.pos) == Some(b'm')
            && self.byte_at(self.pos + 1) == Some(b's')
            && !followed_by_ident(self.byte_at(self.pos + 2))
        {
            self.pos += 2;
            return Some(DurationUnit::Millis);
        }
        if self.byte_at(self.pos) == Some(b's') && !followed_by_ident(self.byte_at(self.pos + 1)) {
            self.pos += 1;
            return Some(DurationUnit::Seconds);
        }
        None
    }

    fn lex_symbol(&mut self, start: usize, c: u8) -> Result<(), S::Error> {
        let two = self.byte_at(self.pos + 1);
        let two_char = match (c, two) {
            (b'|', Some(b'|')) => Some(TokenKind::OrOr),
            (b'&', Some(b'&')) => Some(TokenKind::AndAnd),
            (b'=', Some(b'=')) => Some(TokenKind::EqEq),
            (b'!', Some(b'=')) => Some(TokenKind::BangEq),
            (b'<', Some(b'=')) => Some(TokenKind::Le),
            (b'>', Some(b'=')) => Some(TokenKind::Ge),
            _ => None,
        };
        if let Some(kind) = two_char {
            self.pos += 2;
            return self.push(kind, start, self.pos);
        }
        let single = match c {
            b'?' => Some(TokenKind::Question),
            b':' => Some(TokenKind::Colon),
            b'<' => Some(TokenKind::Lt),
            b'>' => Some(TokenKind::Gt),
            b'+' => Some(TokenKind::Plus),
            b'-' => Some(TokenKind::Minus),
            b'*' => Some(TokenKind::Star),
            b'/' => Some(TokenKind::Slash),
            b'%' => Some(TokenKind::Percent),
            b'!' => Some(TokenKind::Bang),
            b'^' => Some(TokenKind::Caret),
            b'=' => Some(TokenKind::Eq),
            b'(' => Some(TokenKind::LParen),
            b')' => Some(TokenKind::RParen),
            b',' => Some(TokenKind::Comma),
            b'.' => Some(TokenKind::Dot),
            b'[' => Some(TokenKind::LBracket),
            b']' => Some(TokenKind::RBracket),
            _ => None,
        };
        if let Some(kind) = single {
            self.pos += 1;
            return self.push(kind, start, self.pos);
        }
        // Unknown character, or a lone `|` / `&`. Emit a diagnostic and skip
        // exactly one character so lexing can resume.
        let next = start + self.char_len_at(start);
        self.pos = next;
        let message = match c {
            b'|' => "expected '||'",
            b'&' => "expected '&&'",
            _ => "unexpected character",
        };
        S::diagnostic(
            &mut self.diags,
            Span::new(start as u32, next as u32),
            message,
        )
    }

    fn byte_at(&self, i: usize) -> Option<u8> {
        self.bytes.get(i).copied()
    }

    /// UTF-8 length in bytes of the character starting at `pos`.
    fn char_len_at(&self, pos: usize) -> usize {
        self.src[pos..].chars().next().map_or(1, char::len_utf8)
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize) -> Result<(), S::Error> {
        S::token(
            &mut self.tokens,
            Token {
                kind,
                span: Span::new(start as u32, end as u32),
            },
        )
    }
}

fn is_ident_start(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphabetic()
}

fn is_ident_continue(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphanumeric()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod original;
#[cfg(test)]
mod storage_tests;

//! Synchronous, non-real-time YAMS completion for incomplete editor buffers.
//! Parse only completed statements for scope. Use tokens for the unfinished
//! statement so a missing expression or closing delimiter needs no repair.

use crate::ast::{BodyStmt, OutChannel, Program};
use crate::lexer::{Token, TokenKind as K, lex};
use crate::symbols::{
    CONTEXT_CATALOG, Context, FUNCTION_CATALOG, FnKind, MACRO_CATALOG, Stateful, context_from_name,
};
use crate::{MAX_SOURCE_LEN, Span, parse};
use std::num::NonZeroU32;

mod candidates;
use candidates::*;
mod cursor;
pub use cursor::*;
mod signatures;
pub use signatures::*;

/// A member exposed by the graph for a one-based module instance.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleMember {
    module: String,
    instance: NonZeroU32,
    member: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("module or member cannot be spelled in a YAMS source binding")]
pub struct InvalidModuleMember;

impl ModuleMember {
    pub fn new(
        module: &str,
        instance: NonZeroU32,
        member: &str,
    ) -> Result<Self, InvalidModuleMember> {
        // Only the member may be a keyword, e.g. lfo-1.out.
        if !matches!(lex(module).0.first().map(|t| &t.kind), Some(K::Ident(name)) if name == module)
            || lex(member)
                .0
                .first()
                .and_then(|token| token.kind.ident_text())
                != Some(member)
        {
            return Err(InvalidModuleMember);
        }
        Ok(Self {
            module: module.to_owned(),
            instance,
            member: member.to_owned(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    Output,
    Function,
    Constant,
    Input,
    Local,
    Parameter,
    State,
    Array,
    Delay,
    Source,
    Address,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Item {
    /// Exact replacement text, without automatically adding parentheses.
    pub text: String,
    pub kind: Kind,
    /// Argument list without the surrounding parentheses for callables.
    pub arguments: Option<&'static str>,
}

#[derive(Debug)]
pub struct Completion {
    /// Replace the entire identifier, even when the cursor is in its middle.
    pub replace: Span,
    pub items: Vec<Item>,
    pub signature: Option<Signature>,
}

fn in_text(before: &str) -> bool {
    // Strings have no escapes and end at a newline. A quoted '#' is literal.
    let mut quoted = false;
    for byte in before.rsplit('\n').next().unwrap_or_default().bytes() {
        match byte {
            b'"' => quoted = !quoted,
            b'#' if !quoted => return true,
            _ => {}
        }
    }
    quoted
}

fn expects_value(last: &K) -> bool {
    matches!(
        last,
        K::Eq
            | K::LParen
            | K::LBracket
            | K::Comma
            | K::Question
            | K::Colon
            | K::Plus
            | K::Minus
            | K::Star
            | K::Slash
            | K::Percent
            | K::Caret
            | K::Bang
            | K::OrOr
            | K::AndAnd
            | K::EqEq
            | K::BangEq
            | K::Lt
            | K::Gt
            | K::Le
            | K::Ge
    )
}

/// Complete a buffer at the given cursor. Supply the available module members
/// for `src` bindings, or an empty slice when no patch is available.
#[must_use]
pub fn complete(cursor: Cursor<'_>, dialect: Dialect, addresses: &[ModuleMember]) -> Completion {
    let Cursor { source, position } = cursor;
    let before = &source[..position as usize];
    let mut result = Completion {
        replace: Span::new(position, position),
        items: Vec::new(),
        signature: None,
    };
    if in_text(before) {
        return result;
    }
    let (tokens, _) = lex(source);
    // A separator can span several lines, including the cursor's blank line.
    let end = tokens.partition_point(|token| {
        token.span.start < position
            && (token.span.end < position || token.kind.ident_text().is_none())
    });
    if let Some(token) = tokens.get(end)
        && token.span.start <= position
        && token.kind.ident_text().is_some()
    {
        result.replace = token.span;
    }
    let prior = &tokens[..end];
    let start = prior
        .iter()
        .rposition(|t| t.kind == K::Sep)
        .map_or(0, |i| i + 1);
    let statement = &prior[start..];
    let scope_end = prior
        .get(start)
        .map_or(result.replace.start, |t| t.span.start);
    let (program, _) = parse(&source[..scope_end as usize]);
    let mut choices = Candidates {
        prefix: &before[result.replace.start as usize..],
        items: Vec::new(),
    };
    match statement {
        [] => choices.statements(&program, dialect, false),
        [out, dot] if out.kind == K::Out && dot.kind == K::Dot => {
            choices.statements(&program, dialect, true)
        }
        [src, _, eq, rest @ ..] if src.kind == K::Src && eq.kind == K::Eq && !dialect.is_note() => {
            // The lexer splits an address into name, minus and instance.
            // Replace the whole module ID even before an existing "-1".
            if rest.iter().any(|token| token.kind == K::Dot) {
                choices.addresses(rest, source, addresses);
            } else {
                if let [base, minus, tail @ ..] = &tokens[start + 3..]
                    && base.kind.ident_text().is_some()
                    && base.span.start <= position
                    && minus.kind == K::Minus
                {
                    let end = match tail.first() {
                        Some(number) if matches!(number.kind, K::Number { is_int: true, .. }) => {
                            number.span.end
                        }
                        _ => minus.span.end,
                    };
                    if position <= end {
                        result.replace = Span::new(base.span.start, end);
                        choices.prefix = &before[base.span.start as usize..];
                    }
                }
                if rest
                    .first()
                    .is_none_or(|base| base.span.start == result.replace.start)
                {
                    choices.addresses(&[], source, addresses);
                }
            }
        }
        [first, .., last] if first.kind != K::Src => {
            let delay_decl = first.kind.ident_text() == Some("delay")
                && matches!(statement[1].kind, K::Ident(_));
            let write =
                first.kind.ident_text() == Some("delay_write") && statement[1].kind == K::LParen;
            if delay_decl || write || statement.iter().any(|t| t.kind == K::Eq) {
                let constant = delay_decl || matches!(first.kind, K::State | K::Param | K::Arr);
                result.signature = signature(statement, dialect, constant);
                if expects_value(&last.kind) {
                    choices.expression(&program, dialect, constant, result.signature.as_ref());
                }
            }
        }
        _ => {}
    }
    result.items = choices.items;
    result
}

#[cfg(test)]
mod tests;

//! What playback refuses in a control or audio Script that compiles.
//!
//! The renderer and Studio's editor share these rules. A Script that breaks one
//! stays in the project and does not play.
use crate::{
    Diagnostic, SourceInput, Span,
    ast::OutChannel,
    lexer::{Token, TokenKind, lex},
    parse,
    symbols::{Context, context_from_name},
};

/// How many values a program's `out` statements can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct OutputSlots(u8);

impl OutputSlots {
    /// `out` or `out1`.
    pub const ONE: Self = Self(1);
    /// `out.left` and `out.right`.
    pub const STEREO: Self = Self(2);
    /// Every field of a note.
    pub const NOTE: Self = Self(4);

    const fn holds(self, slot: u8) -> bool {
        slot < self.0
    }
}

impl Context {
    /// Whether playback gives control and audio Scripts this value.
    #[must_use]
    pub const fn plays(self) -> bool {
        matches!(self, Self::Cr | Self::Sr | Self::FirstSample)
    }
}

/// Every source that playback does not supply, at its first use.
#[must_use]
pub fn refused_sources(source: &str, inputs: &[SourceInput]) -> Vec<Diagnostic> {
    let (tokens, _) = lex(source);
    let reads = value_names(&tokens);
    let mut refused: Vec<_> = inputs
        .iter()
        .filter_map(|input| match input {
            SourceInput::Context(context) if !context.plays() => Some(*context),
            _ => None,
        })
        .map(|context| {
            let matches = |name: &str| {
                context_from_name(name) == Some(context)
                    || context == Context::Beat && name == "pulse"
            };
            reads
                .iter()
                .find(|(name, _)| matches(name))
                .map(|&(name, span)| {
                    Diagnostic::error(
                        span,
                        format!("playback does not supply `{name}` to this Script"),
                    )
                })
                .unwrap_or_else(|| {
                    Diagnostic::error(Span::new(0, 0), "playback does not supply a source")
                })
        })
        .collect();
    refused.sort_by_key(|diagnostic| diagnostic.span.start);
    refused
}

/// The names that an expression can read, without module references (`clk-1.gate`) and
/// `param` declarations.
fn value_names(tokens: &[Token]) -> Vec<(&str, Span)> {
    let mut names = Vec::new();
    let mut parameter = false;
    let mut member = false;
    for (index, token) in tokens.iter().enumerate() {
        let next = |step: usize| tokens.get(index + step).map(|token| &token.kind);
        match &token.kind {
            TokenKind::Param => parameter = true,
            TokenKind::Sep => parameter = false,
            TokenKind::Ident(name) if !parameter && !member => {
                let module = matches!(next(1), Some(TokenKind::Dot))
                    || matches!(
                        (next(1), next(2), next(3)),
                        (
                            Some(TokenKind::Minus),
                            Some(TokenKind::Number { .. }),
                            Some(TokenKind::Dot)
                        )
                    );
                if !module {
                    names.push((name.as_str(), token.span));
                }
            }
            _ => {}
        }
        member = matches!(token.kind, TokenKind::Dot);
    }
    names
}

/// Every output statement past the ones that playback reads.
#[must_use]
pub fn refused_outputs(source: &str, slots: OutputSlots) -> Vec<Diagnostic> {
    let (program, _) = parse(source);
    program
        .outputs
        .iter()
        .filter_map(|output| {
            let (slot, name) = match output.channel {
                OutChannel::Mono | OutChannel::Left | OutChannel::Pitch => (0, "out"),
                OutChannel::Right => (1, "out.right"),
                OutChannel::Vel => (1, "out.vel"),
                OutChannel::Dur => (2, "out.dur"),
                OutChannel::Gate => (3, "out.gate"),
                OutChannel::Out(slot) => (
                    slot,
                    ["out1", "out2", "out3", "out4"]
                        .get(usize::from(slot))
                        .copied()
                        .unwrap_or("out"),
                ),
            };
            (!slots.holds(slot)).then(|| {
                Diagnostic::error(
                    output.span,
                    format!("playback does not read `{name}` from this Script"),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;

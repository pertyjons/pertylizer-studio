//! Function signatures and the active argument.
use super::*;

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgumentIndex(usize);

impl ArgumentIndex {
    /// Zero-based argument position, including an unfinished argument.
    #[must_use]
    pub fn as_usize(self) -> usize {
        self.0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Signature {
    pub name: &'static str,
    pub arguments: &'static str,
    pub active: ArgumentIndex,
}

const SPECIAL: &[(&str, &str)] = &[
    ("len", "arr"),
    ("table_lin", "arr, x"),
    ("table_wrap", "arr, x"),
    ("scale_snap", "x, arr"),
    ("delay_read", "d, tap"),
    ("delay_write", "d, x"),
];

pub(super) fn functions(
    dialect: Dialect,
    constant: bool,
) -> impl Iterator<Item = (&'static str, &'static str)> {
    FUNCTION_CATALOG
        .iter()
        .filter_map(move |&(name, spec, args)| {
            let allowed = match spec.kind {
                FnKind::Stateless(_) => true,
                FnKind::Stateful(_) if constant => false,
                FnKind::Stateful(Stateful::DcBlock) => dialect.is_audio(),
                FnKind::Stateful(Stateful::Z1) => !dialect.is_note(),
                // It reads `beat`, which playback does not supply. See `crate::playback`.
                FnKind::Stateful(Stateful::Pulse) => dialect.is_note(),
                FnKind::Stateful(_) => true,
            };
            allowed.then_some((name, args))
        })
        .chain(SPECIAL.iter().copied().filter(move |&(name, _)| {
            if constant {
                name == "len"
            } else {
                dialect.is_audio() || !name.starts_with("delay_")
            }
        }))
}

/// Walk outwards past finished calls and index expressions. Commas in a
/// nested call never advance the enclosing function's argument.
pub(super) fn signature(tokens: &[Token], dialect: Dialect, constant: bool) -> Option<Signature> {
    let mut depth = 0;
    let mut index = 0;
    for (pos, token) in tokens.iter().enumerate().rev() {
        match token.kind {
            K::RParen | K::RBracket => depth += 1,
            K::LParen | K::LBracket if depth > 0 => depth -= 1,
            K::Comma if depth == 0 => index += 1,
            K::LParen
                if pos > 0
                    && let K::Ident(callee) = &tokens[pos - 1].kind =>
            {
                let (name, arguments) =
                    functions(dialect, constant).find(|(name, _)| name == callee)?;
                return Some(Signature {
                    name,
                    arguments,
                    active: ArgumentIndex(index),
                });
            }
            _ => {}
        }
    }
    None
}

/// Look up the active call when the caret moves without requesting candidates.
#[must_use]
pub fn signature_at(cursor: Cursor<'_>, dialect: Dialect) -> Option<Signature> {
    let before = &cursor.source[..cursor.position as usize];
    if in_text(before) {
        return None;
    }
    let statement = before.rsplit(['\n', ';']).next()?;
    if !statement.contains('(') {
        return None;
    }
    let (tokens, _) = lex(statement);
    let first = &tokens.first()?.kind;
    let constant = matches!(first, K::State | K::Param | K::Arr)
        || (first.ident_text() == Some("delay")
            && matches!(tokens.get(1).map(|t| &t.kind), Some(K::Ident(_))));
    signature(&tokens, dialect, constant)
}

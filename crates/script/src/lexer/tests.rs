use super::*;

/// Token kinds only (drop spans) for terse assertions.
fn kinds(src: &str) -> Vec<TokenKind> {
    let (toks, diags) = lex(src);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    toks.into_iter().map(|t| t.kind).collect()
}

fn num(value: f64, unit: Option<DurationUnit>, is_int: bool) -> TokenKind {
    TokenKind::Number {
        value,
        unit,
        is_int,
    }
}

#[test]
fn simple_expression() {
    assert_eq!(
        kinds("out = lfo * 0.45"),
        vec![
            TokenKind::Out,
            TokenKind::Eq,
            TokenKind::Ident("lfo".to_string()),
            TokenKind::Star,
            num(0.45, None, false),
            TokenKind::Eof,
        ]
    );
}

#[test]
fn duration_suffixes() {
    assert_eq!(
        kinds("50ms"),
        vec![num(50.0, Some(DurationUnit::Millis), false), TokenKind::Eof]
    );
    assert_eq!(
        kinds("2s"),
        vec![num(2.0, Some(DurationUnit::Seconds), false), TokenKind::Eof]
    );
}

#[test]
fn s_suffix_does_not_swallow_identifier() {
    // `2sin(x)` must not read `s` as a unit.
    assert_eq!(
        kinds("2sin"),
        vec![
            num(2.0, None, true),
            TokenKind::Ident("sin".to_string()),
            TokenKind::Eof,
        ]
    );
}

#[test]
fn module_address_keeps_the_dot() {
    // `lfo-1.out` → ident, minus, int 1, dot, `out` keyword — the dot must
    // survive. `out` lexes as the keyword token; the parser accepts it as a
    // member name via `ident_text` (see `keyword_member_text`).
    assert_eq!(
        kinds("lfo-1.out"),
        vec![
            TokenKind::Ident("lfo".to_string()),
            TokenKind::Minus,
            num(1.0, None, true),
            TokenKind::Dot,
            TokenKind::Out,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn keyword_member_text() {
    // The parser reads `.out` as the port named "out" through `ident_text`.
    assert_eq!(TokenKind::Out.ident_text(), Some("out"));
    assert_eq!(
        TokenKind::Ident("cutoff".to_string()).ident_text(),
        Some("cutoff")
    );
    assert_eq!(TokenKind::Plus.ident_text(), None);
}

#[test]
fn exponent_vs_identifier() {
    assert_eq!(kinds("1e3"), vec![num(1000.0, None, false), TokenKind::Eof]);
    assert_eq!(
        kinds("2exp"),
        vec![
            num(2.0, None, true),
            TokenKind::Ident("exp".to_string()),
            TokenKind::Eof,
        ]
    );
}

#[test]
fn array_decl_and_index_tokens() {
    assert_eq!(
        kinds("arr seq = [0, 0.5]"),
        vec![
            TokenKind::Arr,
            TokenKind::Ident("seq".to_string()),
            TokenKind::Eq,
            TokenKind::LBracket,
            num(0.0, None, true),
            TokenKind::Comma,
            num(0.5, None, false),
            TokenKind::RBracket,
            TokenKind::Eof,
        ]
    );
    assert_eq!(
        kinds("seq[i]"),
        vec![
            TokenKind::Ident("seq".to_string()),
            TokenKind::LBracket,
            TokenKind::Ident("i".to_string()),
            TokenKind::RBracket,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn two_char_operators() {
    assert_eq!(
        kinds("<= >= == != && ||"),
        vec![
            TokenKind::Le,
            TokenKind::Ge,
            TokenKind::EqEq,
            TokenKind::BangEq,
            TokenKind::AndAnd,
            TokenKind::OrOr,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn separator_run_collapses_blank_lines_and_comments() {
    // Two statements separated by blank lines and a comment → one Sep.
    let kinds = kinds("out = 1\n\n   # a comment\n\nlet x = 2");
    let seps = kinds.iter().filter(|k| **k == TokenKind::Sep).count();
    assert_eq!(seps, 1, "blank lines + comment should fold to a single Sep");
}

#[test]
fn semicolon_is_a_separator() {
    assert_eq!(
        kinds("a;b"),
        vec![
            TokenKind::Ident("a".to_string()),
            TokenKind::Sep,
            TokenKind::Ident("b".to_string()),
            TokenKind::Eof,
        ]
    );
}

#[test]
fn separator_span_excludes_trailing_whitespace() {
    // `a;  b` — the Sep span must cover only `;`, not the two spaces after.
    let (toks, _diags) = lex("a;  b");
    let sep = toks
        .iter()
        .find(|t| t.kind == TokenKind::Sep)
        .expect("a separator");
    assert_eq!(sep.span, Span::new(1, 2));
}

#[test]
fn comment_to_end_of_line_is_skipped() {
    assert_eq!(
        kinds("out = 1 # trailing"),
        vec![
            TokenKind::Out,
            TokenKind::Eq,
            num(1.0, None, true),
            TokenKind::Eof
        ]
    );
}

#[test]
fn unknown_character_reports_and_recovers() {
    let (toks, diags) = lex("a @ b");
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].message, "unexpected character");
    // Lexing recovered: both identifiers are present.
    let idents = toks
        .iter()
        .filter(|t| matches!(t.kind, TokenKind::Ident(_)))
        .count();
    assert_eq!(idents, 2);
}

#[test]
fn lone_pipe_suggests_or() {
    let (_toks, diags) = lex("a | b");
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].message, "expected '||'");
}

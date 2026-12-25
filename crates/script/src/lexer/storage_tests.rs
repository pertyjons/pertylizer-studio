//! Full lexical results against the pre-policy implementation.
use super::*;
use crate::bytecode::MAX_SOURCE_LEN;
fn compare(source: &str) {
    let old = original::lex(source);
    assert_eq!(lex(source), old);
    let actual = lex_bounded_note(source).unwrap();
    assert_eq!(actual, old);
    let quote = PortableLexStorageQuote::for_source(source).unwrap();
    assert_eq!(actual.0.capacity(), quote.token_slots().get());
    assert_eq!(actual.1.capacity(), quote.diagnostic_slots().get());
    let mut text = 0usize;
    for token in &actual.0 {
        if let TokenKind::Ident(s) | TokenKind::Str(s) = &token.kind {
            assert_eq!(s.capacity(), s.len());
            text += s.capacity();
        }
    }
    assert!(text <= source.len());
    for diag in &actual.1 {
        assert_eq!(diag.message.capacity(), diag.message.len());
        assert!(diag.message.len() <= crate::portable_storage::MAX_LEX_MESSAGE_BYTES);
    }
    for (a, b) in actual.0.iter().zip(&old.0) {
        if let (TokenKind::Number { value: a, .. }, TokenKind::Number { value: b, .. }) =
            (&a.kind, &b.kind)
        {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}
#[test]
fn portable_and_host_tokens_spans_numbers_and_diagnostics_match_frozen_lexer() {
    let pieces = [
        "",
        " ",
        "\t\r",
        "# comment",
        "\n; # folded\n",
        "src let out arr state param unit",
        "foo _x foo1 lfo-1.out",
        "0 1 1.0 0.5 .5 1. 1.out",
        "1e2 1e+2 1e-2 2exp 2e+ 1e99999",
        "5ms 5s 2sin 2msx",
        "? : || && == != <= >= < > + - * / % ! ^ = ( ) , . [ ]",
        "| & @ ",
        "\"\" \"Drive\"",
        "\"unterminated",
        "\"unterminated\n out = 0",
        "é 🦀 你好",
        "\"é 🦀\"",
        "out.vel = rand(0,1)",
    ];
    for a in pieces {
        compare(a);
        for b in pieces {
            compare(&format!("{a}\n{b}"));
        }
    }
    for byte in 0_u8..=127 {
        compare(std::str::from_utf8(&[byte]).unwrap());
    }
}
#[test]
fn maximal_native_sources_and_each_diagnostic_spelling_keep_full_results() {
    for source in [
        "x".repeat(MAX_SOURCE_LEN),
        "@".repeat(MAX_SOURCE_LEN),
        "+".repeat(MAX_SOURCE_LEN),
        " ".repeat(MAX_SOURCE_LEN),
        format!("\"{}", "a".repeat(MAX_SOURCE_LEN - 1)),
        "é".repeat(MAX_SOURCE_LEN / 2),
        "#".repeat(MAX_SOURCE_LEN),
    ] {
        compare(&source);
    }
    let over = "x".repeat(MAX_SOURCE_LEN + 1);
    assert!(matches!(
        lex_bounded_note(&over),
        Err(PortableScriptStorageError::SourceLength { .. })
    ));
    assert!(lex(&over).1.is_empty());
}
struct FailText;
impl LexStorage for FailText {
    type Error = PortableScriptStorageError;
    fn text(_: &str) -> Result<String, Self::Error> {
        Err(PortableScriptStorageError::Allocation(
            "injected lexer text",
        ))
    }
    fn token(out: &mut Vec<Token>, token: Token) -> Result<(), Self::Error> {
        Bounded::token(out, token)
    }
    fn diagnostic(
        out: &mut Vec<Diagnostic>,
        span: Span,
        message: &'static str,
    ) -> Result<(), Self::Error> {
        Bounded::diagnostic(out, span, message)
    }
}
#[test]
fn actual_scanner_propagates_policy_failure_instead_of_returning_partial_tokens() {
    let source = "out = x";
    let quote = PortableLexStorageQuote::for_source(source).unwrap();
    let result = Lexer::<FailText> {
        src: source,
        bytes: source.as_bytes(),
        pos: 0,
        tokens: reserve(quote.token_slots().get(), "test tokens").unwrap(),
        diags: reserve(quote.diagnostic_slots().get(), "test diagnostics").unwrap(),
        policy: std::marker::PhantomData,
    }
    .run();
    assert_eq!(
        result,
        Err(PortableScriptStorageError::Allocation(
            "injected lexer text"
        ))
    );
    let result = Lexer::<Bounded> {
        src: "+",
        bytes: b"+",
        pos: 0,
        tokens: Vec::new(),
        diags: Vec::new(),
        policy: std::marker::PhantomData,
    }
    .run();
    assert_eq!(
        result,
        Err(PortableScriptStorageError::Capacity("lexer tokens"))
    );
}

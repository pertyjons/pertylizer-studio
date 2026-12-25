use super::*;
fn expr() -> Expr {
    Expr::Number {
        value: 1.0,
        unit: None,
        span: Span::new(0, 1),
    }
}
#[test]
fn real_list_growth_preserves_old_items_on_allocator_and_grant_refusal() {
    let fail = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    let mut out = reserve(1, "test list").unwrap();
    push(&mut out, expr(), "test list").unwrap();
    assert_eq!(
        grow_list_with(&mut out, 2, |_, _| Err(fail)),
        Err(PortableScriptStorageError::Allocation("parser list"))
    );
    assert_eq!(
        grow_list_with(&mut out, 2, |out, n| out.try_reserve_exact(n + 1)),
        Err(PortableScriptStorageError::Capacity("parser list grant"))
    );
    assert_eq!(out, [expr()]);
    assert_eq!(
        bytes::<Expr>(usize::MAX),
        Err(PortableScriptStorageError::Layout)
    );
}
#[test]
fn aggregate_counters_root_capacity_and_message_guard_refuse_without_partial_acceptance() {
    let quote = PortableParserStorageQuote::for_source("out = 1").unwrap();
    let (mut storage, _) = Bounded::new(quote, Vec::new()).unwrap();
    storage.quote.children = ParserStorageEntries(0);
    let child = storage.child(expr());
    assert_eq!(child.capacity(), 0);
    assert!(storage.finish().is_err());
    let (mut storage, _) = Bounded::new(quote, Vec::new()).unwrap();
    storage.quote.lists = ParserStorageEntries(0);
    let mut list = Vec::new();
    storage.push_list(&mut list, expr());
    assert!(list.is_empty());
    assert!(storage.finish().is_err());
    let (mut storage, _) = Bounded::new(quote, Vec::new()).unwrap();
    storage.copied = quote.lexer.source_bytes().get();
    assert_eq!(storage.text("x"), "");
    assert!(storage.finish().is_err());
    let (mut storage, _) = Bounded::new(quote, Vec::new()).unwrap();
    let mut roots: Vec<Expr> = Vec::new();
    storage.push_root(&mut roots, expr());
    assert!(roots.is_empty());
    assert!(storage.finish().is_err());
    let (mut storage, _) = Bounded::new(quote, Vec::new()).unwrap();
    let mut diagnostics = Vec::new();
    storage.diagnostic(&mut diagnostics, Span::new(0, 0), "expected expression");
    assert!(diagnostics.is_empty());
    assert!(storage.finish().is_err());
}

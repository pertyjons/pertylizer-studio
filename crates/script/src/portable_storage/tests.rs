use super::*;
#[test]
fn real_vector_text_and_diagnostic_helpers_refuse_layout_allocator_grant_and_fill_failures() {
    assert_eq!(
        bytes::<Token>(usize::MAX),
        Err(PortableScriptStorageError::Layout)
    );
    assert_eq!(
        ScriptStorageBytes(u64::MAX).add(ScriptStorageBytes(1)),
        Err(PortableScriptStorageError::Layout)
    );
    let fail = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        reserve_with::<u64>(1, "injected", |_, _| Err(fail)),
        Err(PortableScriptStorageError::Allocation("injected"))
    );
    assert_eq!(
        reserve_with::<u64>(1, "injected", |out, n| out.try_reserve_exact(n + 1)),
        Err(PortableScriptStorageError::Capacity("injected"))
    );
    let fail = String::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        text_with("x", |_, _| Err(fail)),
        Err(PortableScriptStorageError::Allocation("lexer text"))
    );
    assert_eq!(
        text_with("x", |out, n| out.try_reserve_exact(n + 1)),
        Err(PortableScriptStorageError::Capacity("lexer text"))
    );
    let mut out = reserve::<u64>(1, "fixed").unwrap();
    push(&mut out, 7, "fixed").unwrap();
    assert_eq!(
        push(&mut out, 8, "fixed"),
        Err(PortableScriptStorageError::Capacity("fixed"))
    );
    assert_eq!(out, [7]);
    let mut diagnostics = reserve(1, "diagnostics").unwrap();
    assert_eq!(
        Bounded::diagnostic(
            &mut diagnostics,
            Span::new(0, 0),
            "a deliberately oversized lexer diagnostic"
        ),
        Err(PortableScriptStorageError::Capacity("lexer message length"))
    );
    Bounded::diagnostic(&mut diagnostics, Span::new(0, 0), "unexpected character").unwrap();
    assert_eq!(
        Bounded::diagnostic(&mut diagnostics, Span::new(0, 0), "unexpected character"),
        Err(PortableScriptStorageError::Capacity("lexer diagnostics"))
    );
}

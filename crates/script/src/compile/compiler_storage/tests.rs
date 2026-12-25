use super::*;
#[test]
fn actual_formatted_storage_rejects_allocator_grant_write_count_and_layout_faults() {
    let failure = String::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        formatted_with(&"x", 1, |_, _| Err(failure)),
        Err(PortableScriptStorageError::Allocation(
            "compiler formatted text"
        ))
    );
    assert_eq!(
        formatted_with(&"x", 1, |out, n| out.try_reserve_exact(n + 1)),
        Err(PortableScriptStorageError::Capacity(
            "compiler formatted grant"
        ))
    );
    assert_eq!(
        formatted(&"xx", 1),
        Err(PortableScriptStorageError::Capacity(
            "compiler formatted write"
        ))
    );
    assert_eq!(
        formatted(&"x", 2),
        Err(PortableScriptStorageError::Capacity(
            "compiler formatted length"
        ))
    );
    assert_eq!(
        formatted_len(&"xxx", 2),
        Err(PortableScriptStorageError::Capacity(
            "compiler formatted message"
        ))
    );
    assert!(
        Count {
            bytes: usize::MAX,
            max: usize::MAX
        }
        .write_str("x")
        .is_err()
    );
    assert_eq!(
        formatted(&"x", usize::MAX),
        Err(PortableScriptStorageError::Layout)
    );
    assert_eq!(
        bytes::<Op>(usize::MAX),
        Err(PortableScriptStorageError::Layout)
    );
    assert_eq!(
        formatted(
            &format_args!("index {} {}", f32::MAX, -f32::MAX),
            formatted_len(&format_args!("index {} {}", f32::MAX, -f32::MAX), 128).unwrap()
        )
        .unwrap(),
        format!("index {} {}", f32::MAX, -f32::MAX)
    );
}
#[test]
fn actual_compiler_aggregate_and_insert_guards_latch_without_publishing_owned_text() {
    let quote = PortableCompileStorageQuote::for_source("out.vel = 1").unwrap();
    let mut storage = Bounded::new(quote);
    storage.quote.source_bytes = PortableLexStorageQuote::for_source("")
        .unwrap()
        .source_bytes();
    assert_eq!(storage.text("x"), "");
    assert!(storage.finish().is_err());
    let mut storage = Bounded::new(quote);
    storage.quote.messages = CompilerMessageBytes::new(0).unwrap();
    let mut diags = storage.root(Table::Diagnostics);
    storage.diagnostic(&mut diags, Span::new(0, 0), Severity::Warning, "x");
    assert!(diags.is_empty());
    assert!(storage.finish().is_err());
    let mut storage = Bounded::new(quote);
    let mut empty = Vec::new();
    storage.push(&mut empty, 1u8);
    assert!(empty.is_empty());
    assert!(storage.finish().is_err());
    let mut storage = Bounded::new(quote);
    storage.quote.message_max = CompilerMessageBytes::new(0).unwrap();
    let mut diags = storage.root(Table::Diagnostics);
    storage.diagnostic(&mut diags, Span::new(0, 0), Severity::Error, "x");
    assert!(diags.is_empty());
    assert!(storage.finish().is_err());
    let mut storage = Bounded::new(quote);
    storage.quote.messages = CompilerMessageBytes::new(0).unwrap();
    let out = storage.migrate(vec![Diagnostic::error(Span::new(0, 0), "x")]);
    assert!(out.is_empty());
    assert!(storage.finish().is_err());
}

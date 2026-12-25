use super::*;
#[test]
fn portable_entrypoint_keeps_resource_errors_distinct_from_compilation_diagnostics() {
    let output = compile_note_portable_with_parser("out.vel = 1", |_| {
        Err(PortableScriptStorageError::Allocation(
            "injected parser input",
        ))
    });
    assert!(matches!(
        output,
        Err(PortableScriptStorageError::Allocation(
            "injected parser input"
        ))
    ));
    let (program, diags) = compile_note_portable("out.vel = missing").unwrap();
    assert!(program.is_none());
    assert!(diags.iter().any(Diagnostic::is_error));
    let (program, diags) =
        compile_note_portable_with_parser(&" ".repeat(MAX_SOURCE_LEN + 1), |_| {
            panic!("oversized source must not enter lexer")
        })
        .unwrap();
    assert!(program.is_none());
    assert_eq!(diags.len(), 1);
    assert!(diags[0].message.starts_with("script is too long"));
}

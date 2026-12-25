use super::*;
use crate::authoring::recording::{RuntimeProgramLimit, RuntimeStorageLimits};

fn storage(bytes: u64) -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(bytes),
        programs: RuntimeProgramLimit::try_new(1).unwrap(),
    })
}

struct Broken;
impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("partial diagnostic")?;
        Err(fmt::Error)
    }
}

#[test]
fn checked_limits_and_byte_short_denial_leave_no_allocation_or_loan() {
    let minimum = EMPTY_FAILURE
        .len()
        .max(FORMAT_FAILURE.len())
        .max(TRUNCATION.len());
    assert_eq!(
        RuntimeDiagnosticTextLimit::try_new(minimum - 1),
        Err(RuntimeDiagnosticStorageError::TextLimit)
    );
    assert_eq!(
        RuntimeDiagnosticTextLimit::try_new(usize::MAX),
        Err(RuntimeDiagnosticStorageError::TextLimit)
    );
    let limit = RuntimeDiagnosticTextLimit::try_new(minimum).unwrap();
    let ledger = storage(u64::MAX);
    let buffer = RuntimeDiagnosticBuffer::reserve(&ledger, limit).unwrap();
    let charged = ledger.snapshot().charged.as_u64();
    drop(buffer);
    assert!(ledger.snapshot().is_empty());
    let short = storage(charged - 1);
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            RuntimeDiagnosticBuffer::reserve(&short, limit),
            Err(RuntimeDiagnosticStorageError::Storage(
                RuntimeStorageError::Bytes { .. }
            ))
        ));
    });
    assert_eq!(info.count_total, 0);
    assert!(short.snapshot().is_empty());
}

#[test]
fn utf8_and_chunked_output_have_explicit_bounded_loss_and_nonempty_fallbacks() {
    let limit = RuntimeDiagnosticTextLimit::try_new(64).unwrap();
    let ledger = storage(1_000_000);
    let input = "é".repeat(100);
    let diagnostics = RuntimeDiagnosticBuffer::reserve(&ledger, limit)
        .unwrap()
        .finish(RuntimeDiagnosticCode::CompilationFailed, &input);
    let message = diagnostics.as_slice()[0].message.clone();
    assert_eq!(
        message,
        format!(
            "{}{}",
            "é".repeat((limit.get() - TRUNCATION.len()) / 2),
            TRUNCATION
        )
    );
    assert!(message.len() <= limit.get());
    drop(diagnostics);

    // Exhaustively split at every UTF-8 boundary, including after a first
    // chunk filled space needed by the eventual truncation suffix.
    for split in (0..=input.len()).filter(|index| input.is_char_boundary(*index)) {
        let buffer = RuntimeDiagnosticBuffer::reserve(&ledger, limit).unwrap();
        let diagnostics = buffer.finish(
            RuntimeDiagnosticCode::CompilationFailed,
            &format_args!("{}{}", &input[..split], &input[split..]),
        );
        assert_eq!(diagnostics.as_slice()[0].message, message);
    }
    for (text, expected) in [
        ("", EMPTY_FAILURE),
        (" \t\n", EMPTY_FAILURE),
        ("valid", "valid"),
    ] {
        let buffer = RuntimeDiagnosticBuffer::reserve(&ledger, limit).unwrap();
        assert_eq!(
            buffer
                .finish(RuntimeDiagnosticCode::CompilationFailed, &text)
                .as_slice()[0]
                .message,
            expected
        );
    }
    let buffer = RuntimeDiagnosticBuffer::reserve(&ledger, limit).unwrap();
    assert_eq!(
        buffer
            .finish(RuntimeDiagnosticCode::CompilationFailed, &Broken)
            .as_slice()[0]
            .message,
        FORMAT_FAILURE
    );
    assert!(ledger.snapshot().is_empty());
}

#[test]
fn finalizing_reserved_output_never_allocates_and_actual_backing_fits_quote() {
    let ledger = storage(1_000_000);
    let limit = RuntimeDiagnosticTextLimit::try_new(128).unwrap();
    let mut buffer = None;
    let info = allocation_counter::measure(|| {
        buffer = Some(RuntimeDiagnosticBuffer::reserve(&ledger, limit).unwrap());
    });
    assert_eq!(info.count_total, 2);
    assert_eq!(
        info.bytes_total,
        u64::try_from(limit.get() + size_of::<RuntimeDiagnostic>()).unwrap()
    );
    let buffer = buffer.unwrap();
    let input = "🦀".repeat(300);
    let mut diagnostics = None;
    let info = allocation_counter::measure(|| {
        diagnostics = Some(buffer.finish(RuntimeDiagnosticCode::CompilationFailed, &input));
    });
    assert_eq!(info.count_total, 0);
    let diagnostics = diagnostics.unwrap();
    assert_eq!(diagnostics.charged_bytes(), Some(ledger.snapshot().charged));
    assert!(ledger.snapshot().programs_released());
    assert!(!ledger.snapshot().is_empty());
    drop(diagnostics);
    assert!(ledger.snapshot().is_empty());
}

#[test]
fn owner_identity_body_quote_matches_actual_supported_build_allocation() {
    let mut owner = None;
    let allocation = allocation_counter::measure(|| {
        owner = Some(super::super::RuntimeOwnerIdentity(std::sync::Arc::new(())));
    });
    assert_eq!(allocation.count_total, 1);
    assert_eq!(
        allocation.bytes_total,
        super::super::RuntimeOwnerIdentity::backing_bytes()
            .unwrap()
            .as_u64()
    );
    drop(owner);
}

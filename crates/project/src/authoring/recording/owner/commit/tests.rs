use super::*;

#[test]
fn backend_diagnostic_formats_into_bounded_storage_without_full_message_copy() {
    let error = RecordingError::Backend(BackendError::Message("é".repeat(1_000_000)));
    let mut result = None;
    let allocation = allocation_counter::measure(|| {
        result = Some(recording_diagnostic(&error));
    });
    let result = result.unwrap();
    assert!(result.message.len() <= 512);
    assert!(result.message.starts_with("capture backend refused: "));
    assert!(allocation.bytes_total <= 512);
}

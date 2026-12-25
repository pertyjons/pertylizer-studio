use super::*;

#[test]
fn failed_arm_reports_both_the_original_and_cleanup_errors() {
    let error = arm_failure(
        RecordingError::Backend(BackendError::State("activation failed")),
        Err(RecordingError::Unresolved),
    );
    let message = error.to_string();
    assert!(message.contains("activation failed"));
    assert!(message.contains(&RecordingError::Unresolved.to_string()));
    let NativeServiceError::LoopArmRollback { arm, close } = error else {
        panic!("expected both failures")
    };
    assert!(matches!(
        *arm,
        RecordingError::Backend(BackendError::State("activation failed"))
    ));
    assert!(matches!(*close, RecordingError::Unresolved));
}

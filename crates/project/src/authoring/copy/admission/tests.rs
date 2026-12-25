use super::*;
#[test]
fn measured_byte_totals_allow_the_boundary_and_refuse_overflow() {
    assert_eq!(
        add_bytes(CopyByteCount::new(u64::MAX - 1), CopyByteCount::new(1)).unwrap(),
        CopyByteCount::new(u64::MAX)
    );
    assert!(matches!(
        add_bytes(CopyByteCount::new(u64::MAX), CopyByteCount::new(1)),
        Err(CopyAdmissionError::ArithmeticOverflow)
    ));
}

use super::*;
#[test]
fn humanize_duration_uses_exact_products_and_checked_overflow() {
    for (duration, factor, expected) in [
        (0, 2.0, Some(0)),
        (1, 0.0, Some(1)),
        (5, 0.5, Some(3)),
        (u64::MAX, 1.0, Some(u64::MAX)),
        (u64::MAX, 0.5, Some(1_u64 << 63)),
        (u64::MAX, 0.75, Some((3_u64 << 62) - 1)),
        (u64::MAX, 2.0, None),
    ] {
        assert_eq!(
            humanized_duration(TickSpan::new(duration), factor),
            expected.map(TickSpan::new)
        );
    }
}

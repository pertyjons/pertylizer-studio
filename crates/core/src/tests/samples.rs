//! Sample-count domain and arithmetic.
use super::*;

#[test]
fn sample_count_domain_and_arithmetic() {
    assert!(SampleCount::ZERO.is_zero());
    assert_eq!(SampleCount::ZERO.as_usize(), 0);

    let count = SampleCount::new(512);
    assert!(!count.is_zero());
    assert_eq!(count.as_usize(), 512);
    assert_eq!(usize::from(count), 512);
    assert_eq!(SampleCount::from(512), count);

    assert_eq!(
        count.checked_add(SampleCount::new(128)),
        Some(SampleCount::new(640))
    );
    assert_eq!(
        SampleCount::new(usize::MAX).checked_add(SampleCount::new(1)),
        None
    );
    assert_eq!(
        SampleCount::new(usize::MAX).saturating_add(SampleCount::new(1)),
        SampleCount::new(usize::MAX)
    );
    assert_eq!(
        count.checked_sub(SampleCount::new(128)),
        Some(SampleCount::new(384))
    );
    assert_eq!(SampleCount::ZERO.checked_sub(SampleCount::new(1)), None);
    assert_eq!(
        SampleCount::ZERO.saturating_sub(SampleCount::new(1)),
        SampleCount::ZERO
    );
    assert_eq!(count.to_string(), "512 samples");
}

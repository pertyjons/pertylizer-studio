use super::*;

/// Each type admits exactly its document domain, and gives back the
/// number it was made from.
#[test]
fn values_keep_their_domain_and_their_number() {
    fn admits<N: Native>(value: f32) -> bool {
        native::<N>("/field", value).is_ok_and(|n| n.control().to_bits() == value.to_bits())
    }
    assert!(admits::<AuthoredSeconds>(0.0) && admits::<AuthoredSeconds>(90.5));
    assert!(!admits::<AuthoredSeconds>(-0.001));
    assert!(admits::<UnitValue>(0.0) && admits::<UnitValue>(1.0));
    assert!(!admits::<UnitValue>(1.001) && !admits::<UnitValue>(-0.001));
    assert!(admits::<CurveShape>(-1.0) && admits::<CurveShape>(1.0));
    assert!(!admits::<CurveShape>(1.5));
    assert!(admits::<TimeMultiplier>(0.01) && admits::<TimeMultiplier>(10.0));
    assert!(!admits::<TimeMultiplier>(0.0) && !admits::<TimeMultiplier>(-1.0));
    assert!(admits::<SignedAmplitude>(-1.5) && admits::<SignedAmplitude>(3.0));
    assert!(admits::<LinearGain>(2.5) && !admits::<LinearGain>(-0.25));
    for value in [f32::NAN, f32::INFINITY] {
        assert!(!admits::<AuthoredSeconds>(value) && !admits::<SignedAmplitude>(value));
    }
}

/// A refused value names the field and the value instead of becoming
/// another one.
#[test]
fn a_refused_value_is_reported() {
    let error = native::<UnitValue>("/sustain", 1.5)
        .map(|_| ())
        .unwrap_err();
    let text = format!("{error:?}");
    assert!(text.contains("/sustain") && text.contains("1.5"), "{text}");
}

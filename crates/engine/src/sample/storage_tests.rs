use super::*;
#[test]
fn pcm_constructor_preserves_values_digest_errors_and_report_semantics() {
    let rate = SampleRate::new(44_100.0).unwrap();
    for channels in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        for count in [0, 1, 2, 3, 8, 127, 128] {
            let mut frames: Vec<_> = (0..count)
                .map(|i| if i % 2 == 0 { 0.25 } else { -0.0 })
                .collect();
            for invalid in [false, true] {
                if invalid && !frames.is_empty() {
                    frames[0] = f32::NAN;
                }
                let new = PreparedSample::prepare(frames.clone(), channels, rate);
                let old = PreparedSample::prepare_original(frames.clone(), channels, rate);
                match (new, old) {
                    (Ok(a), Ok(b)) => {
                        assert_eq!(a, b);
                        assert_eq!(a.prepared_bytes(), b.prepared_bytes());
                        assert_eq!(a.frames.len(), b.frames.len());
                    }
                    (
                        Err(SampleError::NotFinite {
                            index: a,
                            value: a_value,
                        }),
                        Err(SampleError::NotFinite {
                            index: b,
                            value: b_value,
                        }),
                    ) => {
                        assert_eq!(a, b);
                        assert_eq!(a_value.to_bits(), b_value.to_bits());
                    }
                    (Err(a), Err(b)) => assert_eq!(a, b),
                    _ => panic!("PCM constructor changed acceptance"),
                }
            }
        }
    }
    assert!(
        PreparedSampleStorageQuote::for_buffer(SampleValueCount::new(2), SampleValueCount::new(1))
            .is_err()
    );
    assert!(PreparedSampleStorageQuote::for_values(SampleValueCount::new(usize::MAX)).is_err());
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            let _quote =
                PreparedSampleStorageQuote::for_values(SampleValueCount::new(1000)).unwrap();
        }),
        0
    );
}

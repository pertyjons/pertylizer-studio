//! Physical PCM allocation witnesses; input Vec deallocation is separately reconciled.
use perty_engine::{
    quantities::{ChannelLayout, SampleRate},
    sample::{PreparedSample, PreparedSampleStorageQuote, SampleError, SampleValueCount},
};
#[test]
fn shared_pcm_control_header_and_conversion_peak_fit_quote_on_actual_allocator() {
    let rate = SampleRate::new(44_100.0).unwrap();
    for channels in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        for count in [2, 4, 6, 8, 128, 1024, 4098] {
            let values = SampleValueCount::new(count);
            let mut quote = None;
            let info = allocation_counter::measure(|| {
                quote = Some(PreparedSampleStorageQuote::for_values(values).unwrap())
            });
            assert_eq!(info.count_total, 0);
            let quote = quote.unwrap();
            assert_eq!(quote.values(), values);
            assert_eq!(quote.input_capacity(), values);
            let mut output = None;
            let info = allocation_counter::measure(|| {
                let mut input = Vec::new();
                input.try_reserve_exact(count).unwrap();
                assert_eq!(input.capacity(), count);
                input.resize(count, 0.25);
                output = Some(PreparedSample::prepare(input, channels, rate).unwrap());
            });
            let output = output.unwrap();
            assert_eq!(info.bytes_max, quote.construction_backing_bound().get());
            assert_eq!(
                u64::try_from(info.bytes_current).unwrap(),
                quote.retained_backing_bound().get()
            );
            assert_eq!(
                output.storage_backing_bytes().unwrap(),
                quote.retained_backing_bound()
            );
            assert!(quote.staging_backing_bound().get() > 0);
        }
    }
    // Odd scalar counts exercise padding after the f32 tail, independently of channels.
    for count in [1, 3, 5, 127] {
        let quote = PreparedSampleStorageQuote::for_values(SampleValueCount::new(count)).unwrap();
        let mut output = None;
        let info = allocation_counter::measure(|| {
            let mut input = Vec::new();
            input.try_reserve_exact(count).unwrap();
            input.resize(count, 0.25);
            output = Some(PreparedSample::prepare(input, ChannelLayout::Mono, rate).unwrap());
        });
        assert_eq!(info.bytes_max, quote.construction_backing_bound().get());
        assert_eq!(
            u64::try_from(info.bytes_current).unwrap(),
            output.unwrap().storage_backing_bytes().unwrap().get()
        );
    }
}
#[test]
fn spare_input_capacity_and_semantic_failure_deallocation_are_not_hidden_retention() {
    let mut input = Vec::with_capacity(31);
    input.extend([0.25, -0.0, 0.5]);
    let capacity = input.capacity();
    let quote = PreparedSampleStorageQuote::for_buffer(
        SampleValueCount::new(3),
        SampleValueCount::new(capacity),
    )
    .unwrap();
    let mut output = None;
    let info = allocation_counter::measure(|| {
        output = Some(
            PreparedSample::prepare(
                input,
                ChannelLayout::Mono,
                SampleRate::new(44_100.0).unwrap(),
            )
            .unwrap(),
        )
    });
    assert_eq!(info.bytes_max, quote.retained_backing_bound().get());
    assert_eq!(
        info.bytes_current + i64::try_from(capacity * size_of::<f32>()).unwrap(),
        i64::try_from(output.unwrap().storage_backing_bytes().unwrap().get()).unwrap()
    );
    let mut invalid = Vec::with_capacity(17);
    invalid.extend([0.25, f32::INFINITY]);
    let capacity = invalid.capacity();
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            PreparedSample::prepare(
                invalid,
                ChannelLayout::Mono,
                SampleRate::new(44_100.0).unwrap()
            ),
            Err(SampleError::NotFinite { index: 1, .. })
        ))
    });
    assert_eq!(info.count_total, 0);
    assert_eq!(
        info.bytes_current,
        -i64::try_from(capacity * size_of::<f32>()).unwrap()
    );
}

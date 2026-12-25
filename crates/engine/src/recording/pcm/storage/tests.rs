use super::*;
use crate::{
    quantities::ChannelLayout,
    recording::pcm::tests as pcm,
    tempo::{Bpm, MusicalTick},
};

#[test]
fn quote_is_pure_and_covers_real_first_and_retained_takes_with_plain_or_projected_pcm() {
    for channels in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        for frames in [1, 63, 64, 65, 400] {
            for projected in [false, true] {
                for source_extra in [false, true] {
                    for descriptors_extra in [false, true] {
                        let (mut control, _audio) = pcm::setup();
                        let limits = pcm::limits(1_000_000, 1024);
                        let mut request = pcm::request();
                        request.source_at = SampleTime::ZERO;
                        request.start = SampleTime::new(if source_extra { 13 } else { 0 });
                        request.end = request.start.checked_add(FrameCount::new(frames)).unwrap();
                        request.format.layout = channels;
                        let descriptors =
                            (request.end.as_u64() - 1) / 64 - request.start.as_u64() / 64 + 1;
                        request.descriptors = RecordCount::limit(
                            u32::try_from(descriptors + if descriptors_extra { 3 } else { 0 })
                                .unwrap(),
                        )
                        .unwrap();
                        let source_frames = frames + if source_extra { 32 } else { 0 };
                        let original = vec![
                            0.25;
                            usize::try_from(source_frames).unwrap()
                                * channels.channels()
                        ];
                        let tempo =
                            TempoMap::new(Bpm::new(120.0).unwrap(), &[], request.format.rate)
                                .unwrap();
                        let interval =
                            ProjectionInterval::new(MusicalTick::ZERO, MusicalTick::new(20))
                                .unwrap();
                        let mut quote = None;
                        assert_eq!(
                            crate::tests::render_allocation::count_allocs(|| quote = Some(
                                PcmCaptureStorageQuote::for_frames(
                                    request,
                                    FrameCount::new(source_frames),
                                    projected.then_some(PcmProjectionStorageInput::new(
                                        &tempo, interval
                                    )),
                                    limits
                                )
                                .unwrap()
                            )),
                            0
                        );
                        assert!(control.pcm_capture_usage().unwrap().is_none());
                        let quote = quote.unwrap();
                        let mut takes = Vec::with_capacity(2);
                        for number in 1..=2 {
                            let mut take = None;
                            let allocation =
                                crate::tests::render_allocation::measure_allocations(|| {
                                    take = Some(if projected {
                                        control
                                            .prepare_projected_pcm_capture(
                                                request,
                                                &original,
                                                PcmProjectionInput::new(tempo.clone(), interval),
                                                limits,
                                            )
                                            .unwrap()
                                    } else {
                                        control
                                            .prepare_pcm_capture(request, &original, limits)
                                            .unwrap()
                                    });
                                });
                            assert!(
                                allocation.bytes_max <= quote.construction_backing_bound().get()
                            );
                            assert!(
                                u64::try_from(allocation.bytes_current).unwrap()
                                    <= quote.retained_backing_bound().get()
                            );
                            let take = take.unwrap();
                            assert_eq!(take.bytes_reserved(), quote.payload_backing_bound());
                            takes.push(take);
                            let usage = control.pcm_capture_usage().unwrap().unwrap();
                            assert_eq!(usage.retained.get(), number);
                            assert_eq!(
                                usage.bytes.get(),
                                quote.custody_baseline().get()
                                    + quote.payload_backing_bound().get() * u64::from(number)
                            );
                        }
                        drop(takes);
                        let usage = control.pcm_capture_usage().unwrap().unwrap();
                        assert_eq!(usage.retained.get(), 0);
                        assert_eq!(usage.bytes, quote.custody_baseline());
                    }
                }
            }
        }
    }
}

#[test]
fn invalid_pcm_quotes_allocate_nothing_and_leave_the_actual_session_custody_unopened() {
    let (control, _audio) = pcm::setup();
    for case in 0..8 {
        let mut request = pcm::request();
        let mut frames = FrameCount::new(400);
        let limits = if case == 4 {
            pcm::limits(1, 1024)
        } else {
            pcm::limits(1_000_000, 1024)
        };
        match case {
            0 => request.end = request.start,
            1 => frames = FrameCount::ZERO,
            2 => request.descriptors = RecordCount::limit(1).unwrap(),
            3 => frames = FrameCount::new(2048),
            4 => {}
            5 => frames = FrameCount::new(1),
            6 => request.source_at = request.end,
            7 => request.source_first = crate::host::audio_input::InputFrame::new(u64::MAX),
            _ => unreachable!(),
        }
        let mut result = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| result = Some(
                PcmCaptureStorageQuote::for_frames(request, frames, None, limits)
            )),
            0
        );
        let error = result.take().unwrap().unwrap_err();
        match case {
            0 | 5 | 6 | 7 => assert!(matches!(error, PcmCaptureError::Range)),
            1 => assert!(matches!(error, PcmCaptureError::SourceShape)),
            2 => assert!(matches!(error, PcmCaptureError::DescriptorBudget)),
            3 => assert!(matches!(error, PcmCaptureError::FrameBudget)),
            4 => assert!(matches!(
                error,
                PcmCaptureError::Storage(CaptureError::ByteBudget { .. })
            )),
            _ => unreachable!(),
        }
        assert!(control.pcm_capture_usage().unwrap().is_none());
    }
}

#[test]
fn projection_rate_and_tick_ceiling_refusals_are_pure_before_copying_a_map() {
    let request = pcm::request();
    let interval = ProjectionInterval::new(MusicalTick::ZERO, MusicalTick::new(2048)).unwrap();
    let tempo = TempoMap::new(Bpm::new(120.0).unwrap(), &[], request.format.rate).unwrap();
    let mut result = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| result =
            Some(PcmCaptureStorageQuote::for_frames(
                request,
                FrameCount::new(400),
                Some(PcmProjectionStorageInput::new(&tempo, interval)),
                pcm::limits(1_000_000, 1024)
            ))),
        0
    );
    assert!(matches!(
        result.take().unwrap(),
        Err(PcmCaptureError::Projection(
            crate::recording::projection::FrameProjectionError::TickBudget { .. }
        ))
    ));
    let wrong_rate = crate::quantities::SampleRate::new(44_100.0).unwrap();
    let tempo = TempoMap::new(Bpm::new(120.0).unwrap(), &[], wrong_rate).unwrap();
    let interval = ProjectionInterval::new(MusicalTick::ZERO, MusicalTick::new(20)).unwrap();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| result =
            Some(PcmCaptureStorageQuote::for_frames(
                request,
                FrameCount::new(400),
                Some(PcmProjectionStorageInput::new(&tempo, interval)),
                pcm::limits(1_000_000, 1024)
            ))),
        0
    );
    assert!(matches!(
        result.take().unwrap(),
        Err(PcmCaptureError::ProjectionRate)
    ));
}

#[test]
fn fresh_minimum_uses_actual_custody_cost_and_does_not_authorize_another_retained_take() {
    let (mut control, _audio) = pcm::setup();
    let request = pcm::request();
    let quote = PcmCaptureStorageQuote::for_frames(
        request,
        FrameCount::new(400),
        None,
        pcm::limits(1_000_000, 1024),
    )
    .unwrap();
    let minimum = quote.custody_baseline().get() + quote.payload_backing_bound().get();
    let short = pcm::limits(minimum - 1, 1024);
    assert!(
        matches!(PcmCaptureStorageQuote::for_frames(request, FrameCount::new(400), None, short), Err(PcmCaptureError::Storage(CaptureError::ByteBudget { required, available })) if required.get() == minimum && available.get() == minimum - 1)
    );
    let (mut short_control, _short_audio) = pcm::setup();
    assert!(
        matches!(short_control.prepare_pcm_capture(request, &pcm::original(), short), Err(PcmCaptureError::Storage(CaptureError::ByteBudget { required, available })) if required.get() == minimum && available.get() == minimum - 1)
    );
    assert_eq!(
        short_control
            .pcm_capture_usage()
            .unwrap()
            .unwrap()
            .retained
            .get(),
        0
    );
    let tight = pcm::limits(minimum, 1024);
    assert_eq!(
        PcmCaptureStorageQuote::for_frames(request, FrameCount::new(400), None, tight).unwrap(),
        quote
    );
    let original = pcm::original();
    let first = control
        .prepare_pcm_capture(request, &original, tight)
        .unwrap();
    let before = control.pcm_capture_usage().unwrap().unwrap();
    assert_eq!(before.bytes.get(), minimum);
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| assert!(matches!(
            control.prepare_pcm_capture(request, &original, tight),
            Err(PcmCaptureError::Storage(CaptureError::ByteBudget { .. }))
        ))),
        0
    );
    assert_eq!(control.pcm_capture_usage().unwrap().unwrap(), before);
    assert_eq!(first.status(), PcmCaptureStatus::Armed);
    assert_eq!(first.bytes_reserved(), quote.payload_backing_bound());
}

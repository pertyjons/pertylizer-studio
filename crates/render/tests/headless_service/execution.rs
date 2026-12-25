//! Analysis, audio and images within the reply limit.
use super::*;

#[test]
fn headless_v2_service_executes_symbolic_analysis_offline_audio_and_svg_within_16kib_default() {
    let (service, pattern_id, instrument_id) = open_reference_service();
    // Uses DEFAULT 16 KiB `MCP-INV-003` reply ceiling — every built-in SVG view must fit!
    let mut host = LocalServiceHost::try_new(service, HostDeliveryLimits::default()).unwrap();
    let session = host.attach(full_test_grants()).unwrap();
    let rev = host.owner().read().snapshot().revision().expected();
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let frames = RenderFrameLimit::new(8_192).unwrap();

    // 1. Symbolic + canonical Note Grid analysis.
    let _ = host
        .submit(
            session,
            ServiceRequest::AnalyzePattern {
                expected: rev,
                pattern: pattern_id,
            },
        )
        .unwrap();
    host.dispatch_next().unwrap();
    let ServiceResponse::PatternAnalysis(analysis) =
        deliver_next(&mut host, session, 0).outcome.unwrap()
    else {
        panic!("expected PatternAnalysis");
    };
    assert_eq!(analysis.pattern, pattern_id);
    assert!(analysis.realized_interval_count.get() > 0);

    // 2. Offline pattern audio measurement (Level + Stereo + Spectrum + Tuner + SHA-256 digest).
    let _ = host
        .submit(
            session,
            ServiceRequest::AnalyzePatternAudio {
                expected: rev,
                pattern: pattern_id,
                instrument: instrument_id,
                sample_rate: rate,
                frames,
            },
        )
        .unwrap();
    host.dispatch_next().unwrap();
    let ServiceResponse::PatternAudioMeasurement(audio) =
        deliver_next(&mut host, session, 0).outcome.unwrap()
    else {
        panic!("expected PatternAudioMeasurement");
    };
    assert_eq!(audio.rendered_frames.as_u64(), 8_192);
    assert!(audio.level.peak_db[0] > -60.0 || audio.level.peak_db[1] > -60.0);

    // 3. Deterministic 2D SVG rendering across ALL 5 built-in views inside the default 16 KiB cap!
    for view in [
        PatternVizView::WaveformOverview,
        PatternVizView::Spectrum,
        PatternVizView::LevelMeter,
        PatternVizView::Vectorscope,
        PatternVizView::Tuner,
    ] {
        let _ = host
            .submit(
                session,
                ServiceRequest::RenderPatternSvg {
                    expected: rev,
                    pattern: pattern_id,
                    instrument: instrument_id,
                    sample_rate: rate,
                    frames,
                    view,
                },
            )
            .unwrap();
        host.dispatch_next().unwrap();
        let ServiceResponse::PatternSvg(svg_a) =
            deliver_next(&mut host, session, 0).outcome.unwrap()
        else {
            panic!("expected PatternSvg for {view:?}");
        };
        assert!(svg_a.svg.starts_with("<svg"));
        assert!(svg_a.svg.trim_end().ends_with("</svg>"));
        assert!(
            svg_a.svg.len() < MAX_REPLY_BYTES,
            "{view:?} SVG {} bytes must fit within 16 KiB",
            svg_a.svg.len()
        );
        assert_eq!(svg_a.pcm_digest, audio.pcm_digest);
    }

    // 4. Oversized SVG reply is cleanly refused with ReplyTooLarge rather than truncated.
    let (service2, pattern_id2, instrument_id2) = open_reference_service();
    let mut tight_host = LocalServiceHost::try_new(
        service2,
        HostDeliveryLimits {
            max_reply_bytes: ReplyByteBudget::new(MIN_REPLY_BYTES + 64).unwrap(),
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let tight_session = tight_host.attach(full_test_grants()).unwrap();
    let rev2 = tight_host.owner().read().snapshot().revision().expected();
    let _ = tight_host
        .submit(
            tight_session,
            ServiceRequest::RenderPatternSvg {
                expected: rev2,
                pattern: pattern_id2,
                instrument: instrument_id2,
                sample_rate: rate,
                frames,
                view: PatternVizView::WaveformOverview,
            },
        )
        .unwrap();
    tight_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut tight_host, tight_session, 0).outcome,
        Err(ServiceError::ReplyTooLarge { .. })
    ));
}

//! Scales and scene builders.
use super::*;

// ============================================================================
// 3. Renderer-agnostic 2D visualization runtime & SVG determinism
// ============================================================================

#[test]
fn viz_scales_roundtrip_and_all_scene_builders_emit_valid_deterministic_svg() {
    let freq = LogFrequencyScale::audio_default();
    let n440 = freq.hz_to_norm(440.0);
    assert!((freq.norm_to_hz(n440) - 440.0).abs() < 0.05);
    assert!(freq.format_readout(n440).contains("A4"));

    let db = DecibelScale::SPECTRUM;
    let n24 = db.db_to_norm(-24.0);
    assert!((db.norm_to_db(n24) - (-24.0)).abs() < 1e-3);

    let ts = TimeScale::new(0.0, 20.0, TimeUnit::Milliseconds).unwrap();
    assert!((ts.norm_to_time(ts.time_to_norm(12.5)) - 12.5).abs() < 1e-4);

    let sr = DeviceSampleRate::DVD_QUALITY;
    let sig_stereo = sine_stereo(440.0, sr.as_u32(), 4096, 0.7, 0.5);
    let sig_mono = sine_mono(440.0, sr.as_u32(), 4096, 0.7, 0.0);

    let mut scene = VizScene::default();
    let assert_valid_svg = |s: &VizScene, label: &str| {
        assert!(!s.primitives.is_empty(), "{label} emitted empty scene");
        let svg_a = s.to_svg(640, 360);
        let svg_b = s.to_svg(640, 360);
        assert_eq!(svg_a, svg_b, "{label} SVG must be deterministic");
        assert!(svg_a.starts_with("<svg ") && svg_a.ends_with("</svg>\n"));
        assert!(
            !svg_a.contains("NaN") && !svg_a.contains("inf"),
            "{label} non-finite SVG"
        );
    };

    // 1. Oscilloscope scene
    let mut scope = OscilloscopeAnalyzer::new(OscilloscopeConfig::default_for(sr)).unwrap();
    scope.push_interleaved_stereo(&sig_stereo);
    build_oscilloscope_scene(
        scope.frame(),
        &OscilloscopeViewSpec {
            trigger_overlay: Some(TriggerMode::RisingEdge(TriggerLevel::ZERO)),
            ..OscilloscopeViewSpec::default()
        },
        &mut scene,
    );
    assert_valid_svg(&scene, "oscilloscope");

    // 2. Spectrum (Magnitude + A/B Delta)
    let mut spec = SpectrumAnalyzer::new(SpectrumConfig::default_for(sr)).unwrap();
    spec.push_mono(&sig_mono);
    let reference = spec.capture_reference();
    build_spectrum_scene(
        &spec,
        Some(&reference),
        &SpectrumViewSpec::default(),
        &mut scene,
    );
    assert_valid_svg(&scene, "spectrum_magnitude");

    build_spectrum_scene(
        &spec,
        Some(&reference),
        &SpectrumViewSpec {
            mode: SpectrumViewMode::Delta,
            ..SpectrumViewSpec::default()
        },
        &mut scene,
    );
    assert_valid_svg(&scene, "spectrum_delta");

    // 3. Spectrogram
    let mut sg = SpectrogramAnalyzer::new(SpectrogramConfig::default_for(sr)).unwrap();
    sg.push_mono(&sig_mono);
    build_spectrogram_scene(&sg, &SpectrogramViewSpec::default(), &mut scene);
    assert!(
        scene
            .primitives
            .iter()
            .any(|p| matches!(p, VizPrimitive::Heatmap2D { width, height, .. } if *width > 0 && *height == 64))
    );
    assert_valid_svg(&scene, "spectrogram");

    // 4. Level meter
    let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(sr)).unwrap();
    meter.push_interleaved_stereo(&sig_stereo);
    build_level_meter_scene(&meter.reading(), &LevelMeterViewSpec::default(), &mut scene);
    assert_valid_svg(&scene, "level_meter");

    // 5. Vectorscope
    let mut vs = VectorscopeAnalyzer::new(VectorscopeConfig::default()).unwrap();
    vs.push_interleaved_stereo(&sig_stereo);
    build_vectorscope_scene(&vs, &VectorscopeViewSpec::default(), &mut scene);
    assert_valid_svg(&scene, "vectorscope");

    // 6. Tuner
    let mut tuner = TunerAnalyzer::new(TunerConfig::default_for(sr)).unwrap();
    tuner.push_mono(&sig_mono);
    build_tuner_scene(tuner.estimate(), &mut scene);
    assert_valid_svg(&scene, "tuner");

    // 7. Waveform overview
    let mipmap = WaveformMipmap::build(&sig_mono, 1).unwrap();
    build_waveform_overview_scene(
        &mipmap,
        &WaveformViewSpec {
            channel: WaveformChannel::LEFT,
            start_frame: WaveformFrame::ZERO,
            end_frame: WaveformFrame::new(sig_mono.len()),
            target_buckets: WaveformBucketCount::new(128).unwrap(),
            playhead_frame: Some(WaveformFrame::new(1024)),
            loop_range: Some((WaveformFrame::new(512), WaveformFrame::new(2048))),
        },
        &mut scene,
    );
    assert_valid_svg(&scene, "waveform_overview");

    // 8. Generic filter/ADSR response curve
    let curve = vec![
        ResponseCurvePoint {
            x_domain: 20.0,
            y_domain: 0.0,
        },
        ResponseCurvePoint {
            x_domain: 1000.0,
            y_domain: -3.0,
        },
        ResponseCurvePoint {
            x_domain: 10_000.0,
            y_domain: -24.0,
        },
    ];
    build_response_curve_scene(
        "Filter Response",
        &curve,
        &ResponseCurveSpec {
            x_scale: AxisScale::LogFrequency(LogFrequencyScale::audio_default()),
            y_scale: AxisScale::Decibel(DecibelScale::SPECTRUM),
            fill_under_curve: true,
        },
        &mut scene,
    );
    assert_valid_svg(&scene, "response_curve");
    assert_eq!(LinearScale::BIPOLAR.domain_to_norm(0.0), 0.5);
}

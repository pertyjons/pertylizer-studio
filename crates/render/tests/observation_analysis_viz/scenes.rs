//! Scales and scene builders.
use super::*;

// ============================================================================
// 3. Renderer-agnostic 2D visualization runtime
// ============================================================================

#[test]
fn viz_scales_roundtrip_and_all_scene_builders_emit_finite_scenes() {
    let freq = LogFrequencyScale::audio_default();
    let n440 = freq.hz_to_norm(440.0);
    assert!((freq.norm_to_hz(n440) - 440.0).abs() < 0.05);
    assert!(freq.format_readout(n440).contains("A4"));

    let db = DecibelScale::SPECTRUM;
    let n24 = db.db_to_norm(-24.0);
    assert!((db.norm_to_db(n24) - (-24.0)).abs() < 1e-3);

    let sr = DeviceSampleRate::DVD_QUALITY;
    let sig_stereo = sine_stereo(440.0, sr.as_u32(), 4096, 0.7, 0.5);
    let sig_mono = sine_mono(440.0, sr.as_u32(), 4096, 0.7, 0.0);

    let mut scene = VizScene::default();
    let assert_drawn = |s: &VizScene, label: &str| {
        assert!(!s.primitives.is_empty(), "{label} emitted empty scene");
        let drawn = format!("{:?}", s.primitives);
        assert!(
            !drawn.contains("NaN") && !drawn.contains("inf"),
            "{label} is not finite"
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
    assert_drawn(&scene, "oscilloscope");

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
    assert_drawn(&scene, "spectrum_magnitude");

    build_spectrum_scene(
        &spec,
        Some(&reference),
        &SpectrumViewSpec {
            mode: SpectrumViewMode::Delta,
            ..SpectrumViewSpec::default()
        },
        &mut scene,
    );
    assert_drawn(&scene, "spectrum_delta");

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
    assert_drawn(&scene, "spectrogram");

    // 4. Level meter
    let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(sr)).unwrap();
    meter.push_interleaved_stereo(&sig_stereo);
    build_level_meter_scene(&meter.reading(), &LevelMeterViewSpec::default(), &mut scene);
    assert_drawn(&scene, "level_meter");

    // 5. Vectorscope
    let mut vs = VectorscopeAnalyzer::new(VectorscopeConfig::default()).unwrap();
    vs.push_interleaved_stereo(&sig_stereo);
    build_vectorscope_scene(&vs, &VectorscopeViewSpec::default(), &mut scene);
    assert_drawn(&scene, "vectorscope");

    // 6. Waveform overview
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
    assert_drawn(&scene, "waveform_overview");

    assert_eq!(LinearScale::BIPOLAR.domain_to_norm(0.0), 0.5);
}

//! Oscilloscope, spectrum, vectorscope and tuner.
use super::*;

// ============================================================================
// 2. DSP-exact verification of all 7 off-thread audio analyzers
// ============================================================================

#[test]
fn oscilloscope_triggers_with_subsample_alignment_and_respects_freeze() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let cfg = OscilloscopeConfig {
        sample_rate: sr,
        window_frames: 256,
        trigger: TriggerMode::RisingEdge(TriggerLevel::ZERO),
        hysteresis: 0.02,
        gain: DisplayGain::UNITY,
        initially_frozen: false,
    };
    let mut scope = OscilloscopeAnalyzer::new(cfg).unwrap();

    // Feed a phase-shifted 440 Hz sine wave.
    let signal = sine_mono(440.0, sr.as_u32(), 1024, 0.8, 1.23);
    scope.push_mono(&signal);
    let frame = scope.frame().clone();
    assert!(frame.triggered, "rising zero crossing should trigger");
    assert_eq!(frame.left.len(), 256);
    assert!(
        frame.left[0].abs() < 0.02,
        "sub-sample trigger alignment should place sample 0 at ~0.0, got {}",
        frame.left[0]
    );
    assert!(
        frame.left[1] > frame.left[0],
        "rising edge should ascend immediately after trigger"
    );

    // Freeze holds the captured frame even when silence arrives.
    scope.set_frozen(true);
    scope.push_mono(&vec![0.0; 1024]);
    assert_eq!(scope.frame().left, frame.left);
}

#[test]
fn spectrum_calibrates_0dbfs_tone_and_computes_exact_ab_delta() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let bin_freq = FftSize::N2048.bin_frequency_hz(sr, 43); // Exact bin ~1007.8 Hz
    let cfg = SpectrumConfig {
        sample_rate: sr,
        fft_size: FftSize::N2048,
        window: WindowFunction::BlackmanHarris,
        hop_size: 512,
        smoothing: SmoothingFactor::NONE,
        floor: DecibelFloor::STANDARD,
        gain: DisplayGain::UNITY,
        peak_decay_db_per_sec: 0.0,
    };
    let mut spec = SpectrumAnalyzer::new(cfg).unwrap();

    let full_scale = sine_mono(f64::from(bin_freq), sr.as_u32(), 4096, 1.0, 0.0);
    spec.push_mono(&full_scale);
    let peak_db = spec.magnitudes_db()[43];
    assert!(
        peak_db.abs() < 0.25,
        "0 dBFS bin-centered sine should read ~0.0 dBFS, got {peak_db:.3}"
    );
    // Blackman-Harris far sidelobe check.
    let far_bin_db = spec.magnitudes_db()[200];
    assert!(
        far_bin_db < -80.0,
        "Blackman-Harris sidelobe should stay < -80 dB, got {far_bin_db:.2}"
    );

    // Capture A/B reference, then feed a -6.02 dB (0.5 amplitude) tone and diff.
    let reference = spec.capture_reference();
    let half_scale = sine_mono(f64::from(bin_freq), sr.as_u32(), 4096, 0.5, 0.0);
    spec.push_mono(&half_scale);
    let mut delta = Vec::new();
    spec.diff_against(&reference, &mut delta).unwrap();
    let diff_at_peak = delta[43];
    assert!(
        (diff_at_peak - (-6.0206)).abs() < 0.15,
        "A/B delta for 0.5x amplitude must be ~-6.02 dB, got {diff_at_peak:.3}"
    );
    // Peak hold should retain the 0 dBFS peak since decay = 0.
    assert!(spec.peak_hold_db()[43].abs() < 0.25);
}

#[test]
fn spectrogram_tracks_frequency_sweep_and_incremental_slices() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let cfg = SpectrogramConfig::default_for(sr);
    let mut sg = SpectrogramAnalyzer::new(cfg).unwrap();

    let low = sine_mono(440.0, sr.as_u32(), 2048, 0.8, 0.0);
    sg.push_mono(&low);
    let rev1 = sg.slices_written();
    assert!(rev1 > 0);

    let high = sine_mono(3520.0, sr.as_u32(), 2048, 0.8, 0.0);
    sg.push_mono(&high);
    let rev2 = sg.slices_written();
    assert!(rev2 > rev1);

    let incremental: Vec<_> = sg.slices_since(rev1).collect();
    assert_eq!(incremental.len() as u64, rev2 - rev1);

    let argmax = |vals: &[f32]| -> usize {
        vals.iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map_or(0, |(i, _)| i)
    };
    let low_bin = argmax(sg.slice(0).unwrap().magnitudes_db);
    let high_bin = argmax(sg.slice(sg.retained_slices() - 1).unwrap().magnitudes_db);
    assert!(
        high_bin > low_bin * 4,
        "peak bin should rise from {low_bin} to {high_bin}"
    );
}

#[test]
fn vectorscope_computes_correlation_width_balance_and_ms_axes() {
    let mut vs = VectorscopeAnalyzer::new(VectorscopeConfig::default()).unwrap();

    // Mono signal: correlation +1, width 0, balance 0, M/S points vertical (x == 0).
    let mono = sine_stereo(440.0, 48_000, 2048, 0.7, 0.7);
    vs.push_interleaved_stereo(&mono);
    let m = vs.metrics();
    assert!((m.correlation - 1.0).abs() < 1e-4);
    assert!(m.width < 1e-4);
    assert!(m.balance.abs() < 1e-4);
    let mut pts = Vec::new();
    vs.points(&mut pts);
    assert!(pts.iter().all(|p| p.x.abs() < 1e-5));

    // Anti-phase signal: correlation -1, width 1, M/S points horizontal (y == 0).
    vs.reset();
    let anti = sine_stereo(440.0, 48_000, 2048, 0.7, -0.7);
    vs.push_interleaved_stereo(&anti);
    let m = vs.metrics();
    assert!((m.correlation - (-1.0)).abs() < 1e-4);
    assert!((m.width - 1.0).abs() < 1e-4);
    vs.points(&mut pts);
    assert!(pts.iter().all(|p| p.y.abs() < 1e-5));

    // Hard-left signal: balance -1.
    vs.reset();
    let left = sine_stereo(440.0, 48_000, 2048, 0.8, 0.0);
    vs.push_interleaved_stereo(&left);
    assert!((vs.metrics().balance - (-1.0)).abs() < 1e-4);
}

#[test]
fn yin_tuner_tracks_exact_pitch_cents_and_silence() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let mut tuner = TunerAnalyzer::new(TunerConfig::default_for(sr)).unwrap();

    // Pure A4 (440.0 Hz).
    let a4 = sine_mono(440.0, sr.as_u32(), 4096, 0.5, 0.0);
    tuner.push_mono(&a4);
    let est = tuner.estimate().expect("A4 should lock");
    assert_eq!(est.midi_note, MidiNote::new(69).unwrap());
    assert_eq!(est.note_name(), "A4");
    assert!(
        (est.frequency.as_f32() - 440.0).abs() < 0.3,
        "A4 freq={}",
        est.frequency
    );
    assert!(est.cents.abs() < 1.5, "A4 cents={}", est.cents);
    assert!(est.confidence > 0.95);

    // Detuned C4 (+25 cents).
    tuner.reset();
    let c4_sharp = 261.625_565 * 2.0_f64.powf(25.0 / 1200.0);
    let sig = sine_mono(c4_sharp, sr.as_u32(), 4096, 0.5, 0.0);
    tuner.push_mono(&sig);
    let est2 = tuner.estimate().expect("detuned C4 should lock");
    assert_eq!(est2.note_name(), "C4");
    assert!(
        (est2.cents - 25.0).abs() < 2.0,
        "expected +25 cents, got {}",
        est2.cents
    );

    // Silence clears estimate.
    tuner.push_mono(&vec![0.0; 4096]);
    assert!(tuner.estimate().is_none());
}

#[test]
fn spectrum_gain_preserves_digital_silence_floor_and_rejects_mismatched_reference_rate() {
    let sr_48 = DeviceSampleRate::DVD_QUALITY;
    let sr_44 = DeviceSampleRate::CD_QUALITY;
    let cfg = SpectrumConfig {
        sample_rate: sr_48,
        fft_size: FftSize::N2048,
        window: WindowFunction::Hann,
        hop_size: 512,
        smoothing: SmoothingFactor::NONE,
        floor: DecibelFloor::STANDARD, // -120 dBFS
        gain: DisplayGain::new(10.0).unwrap(),
        peak_decay_db_per_sec: 0.0,
    };
    let mut spec_48 = SpectrumAnalyzer::new(cfg).unwrap();
    spec_48.push_mono(&vec![0.0; 4096]);
    for &db in spec_48.magnitudes_db() {
        assert!(
            (db - DecibelFloor::STANDARD.as_f32()).abs() < 1e-4,
            "digital silence must remain at floor (-120 dBFS) even with 10x gain, got {db}"
        );
    }

    // Reference captured at 44.1 kHz with same FFT size must NOT render onto a 48 kHz scene.
    let mut spec_44 = SpectrumAnalyzer::new(SpectrumConfig::default_for(sr_44)).unwrap();
    spec_44.push_mono(&sine_mono(1000.0, sr_44.as_u32(), 4096, 0.5, 0.0));
    let ref_44 = spec_44.capture_reference();

    let mut scene = VizScene::default();
    build_spectrum_scene(
        &spec_48,
        Some(&ref_44),
        &SpectrumViewSpec::default(),
        &mut scene,
    );
    assert!(
        !scene.primitives.iter().any(|p| matches!(
            p,
            VizPrimitive::Polyline {
                role: perty_render::viz::VizRole::ReferenceTrace,
                ..
            }
        )),
        "incompatible sample-rate reference trace must not be plotted on live frequency axis"
    );
}

#[test]
fn oscilloscope_triggers_at_exact_window_plus_one_and_spectrogram_revision_invalidates() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    // 1. Oscilloscope with exactly `window_frames + 1` samples triggers on sample 0 -> 1 crossing.
    let cfg = OscilloscopeConfig {
        sample_rate: sr,
        window_frames: 16,
        trigger: TriggerMode::RisingEdge(TriggerLevel::ZERO),
        hysteresis: 0.0,
        gain: DisplayGain::UNITY,
        initially_frozen: false,
    };
    let mut scope = OscilloscopeAnalyzer::new(cfg).unwrap();
    let mut exact = vec![0.5_f32; 17];
    exact[0] = -0.5;
    scope.push_mono(&exact);
    assert!(
        scope.frame().triggered,
        "trigger at max_start = 0 must fire when exactly window_frames + 1 samples are present"
    );

    // 2. Spectrogram heatmap revision changes on view-mapping changes and after reset().
    let mut sg = SpectrogramAnalyzer::new(SpectrogramConfig::default_for(sr)).unwrap();
    let tone = sine_mono(1000.0, sr.as_u32(), 2048, 0.5, 0.0);
    sg.push_mono(&tone);

    let extract_rev = |scene: &VizScene| -> u64 {
        scene
            .primitives
            .iter()
            .find_map(|p| match p {
                VizPrimitive::Heatmap2D { revision, .. } => Some(*revision),
                _ => None,
            })
            .expect("heatmap primitive")
    };

    let mut scene = VizScene::default();
    let default_spec = SpectrogramViewSpec::default();
    build_spectrogram_scene(&sg, &default_spec, &mut scene);
    let rev_initial = extract_rev(&scene);

    // Zoomed frequency scale must produce a distinct revision.
    let zoomed_spec = SpectrogramViewSpec {
        freq_scale: LogFrequencyScale::new(100.0, 4000.0).unwrap(),
        vertical_rows: SpectrogramRows::DEFAULT,
    };
    build_spectrogram_scene(&sg, &zoomed_spec, &mut scene);
    let rev_zoomed = extract_rev(&scene);
    assert_ne!(rev_initial, rev_zoomed);

    // Different vertical resolution must produce a distinct revision; out-of-range refused.
    assert!(matches!(
        SpectrogramRows::new(0),
        Err(VizError::OutOfRange {
            field: "vertical_rows",
            ..
        })
    ));
    assert!(matches!(
        SpectrogramRows::new(10_000),
        Err(VizError::OutOfRange {
            field: "vertical_rows",
            ..
        })
    ));
    let tall_spec = SpectrogramViewSpec {
        vertical_rows: SpectrogramRows::new(128).unwrap(),
        ..default_spec
    };
    build_spectrogram_scene(&sg, &tall_spec, &mut scene);
    let rev_tall = extract_rev(&scene);
    assert_ne!(rev_initial, rev_tall);

    // Separate analyzer instance with identical settings/slice count gets a distinct revision.
    let mut sg_other = SpectrogramAnalyzer::new(SpectrogramConfig::default_for(sr)).unwrap();
    sg_other.push_mono(&vec![0.0; 2048]);
    build_spectrogram_scene(&sg_other, &default_spec, &mut scene);
    let rev_other = extract_rev(&scene);
    assert_ne!(rev_initial, rev_other);

    // Reset + identical slice count must produce a distinct revision from before reset.
    sg.reset();
    sg.push_mono(&tone);
    build_spectrogram_scene(&sg, &default_spec, &mut scene);
    let rev_post_reset = extract_rev(&scene);
    assert_ne!(rev_initial, rev_post_reset);

    // 3. WaveformMipmap hierarchical O(log N) query on unaligned range matches exact brute force.
    let len = 100_000usize;
    let pcm: Vec<f32> = (0..len)
        .map(|i| ((i as f64 * 0.037).sin() * 0.6) as f32)
        .collect();
    let mipmap = WaveformMipmap::build(&pcm, 1).unwrap();
    let mut got = Vec::new();
    mipmap.query_range(0, 1, len - 1, 7, &mut got).unwrap();
    assert_eq!(got.len(), 7);
    let span = (len - 1) - 1;
    for (b, bucket) in got.iter().enumerate() {
        let f0 = 1 + (span * b) / 7;
        let f1 = (1 + (span * (b + 1)) / 7).max(f0 + 1).min(len - 1);
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut sum_sq = 0.0_f64;
        for &s in &pcm[f0..f1] {
            min = min.min(s);
            max = max.max(s);
            sum_sq += f64::from(s) * f64::from(s);
        }
        let rms = (sum_sq / (f1 - f0) as f64).sqrt() as f32;
        assert!((bucket.min - min).abs() < 1e-6);
        assert!((bucket.max - max).abs() < 1e-6);
        assert!((bucket.rms - rms).abs() < 1e-5);
    }
}

//! Observation across remaps, stops and crossfades.
use super::*;

#[test]
fn stopping_observed_arrangement_mid_crossfade_succeeds_and_advertises_successor_during_fade() {
    let (doc, assets) = decode_fixture();
    let master_id = doc.data().master.id;
    let snap_a = snapshot_from_candidate(doc.clone().into_candidate(), assets.clone());
    let rate = DeviceSampleRate::DVD_QUALITY;

    let mut playback = ArrangementPlayback::prepare(&snap_a, rate).unwrap();
    let plan_a_id = playback.plan().id();
    let master_slot_a = playback
        .observation()
        .resolve(&ObservationTarget::MasterBus { bus: master_id })
        .unwrap();
    let mut consumer = playback
        .enable_telemetry(TapCount::limit(4).unwrap())
        .unwrap();
    let h_master = consumer
        .subscribe(playback.plan(), master_slot_a, Decimation::Raw)
        .unwrap();

    // Prime playback, then queue a running replacement with an added master observer node.
    let mut chunk = vec![0.0_f32; 128 * 2];
    let _ = playback.render(&mut chunk, true).unwrap();

    let mut edited = doc.into_candidate();
    let authority = AllocationAuthority::open(edited.allocation.clone());
    let mut batch = authority.begin();
    let meter_id: NodeId = batch.allocate().unwrap();
    edited.allocation = batch.candidate_snapshot(&authority).unwrap();
    edited.master.effects.nodes.push(GraphNode {
        id: meter_id,
        description: "added meter".to_owned(),
        definition: NodeDefinition::LevelMeter(LevelMeterDefinition {
            peak_hold: sec(1.0),
        }),
    });
    edited.master.effect_order.push(meter_id);
    let snap_b = snapshot_from_candidate(edited, assets);

    assert_eq!(
        playback.replace_running(&snap_b, &BTreeMap::new()).unwrap(),
        ReplaceAttempt::Queued
    );

    // Render tiny 16-frame slices until the crossfade has started (plan switches to successor)
    // but NOT yet completed (< 64 frames into the fade).
    let mut small = vec![0.0_f32; 16 * 2];
    let mut caught_mid_fade = false;
    for _ in 0..32 {
        let progress = playback.render(&mut small, true).unwrap();
        if progress.replacement.is_none() && playback.plan().id() != plan_a_id {
            caught_mid_fade = true;
            // During the fade, `plan()` and `observation()` must expose the successor plan
            // so subscribing to the newly added observer node succeeds immediately!
            let new_meter_slot = playback
                .observation()
                .resolve(&ObservationTarget::ObserverNode { node: meter_id })
                .expect("successor observation map must be active during fade");
            let h_new = consumer
                .subscribe(playback.plan(), new_meter_slot, Decimation::Raw)
                .expect("subscribing to successor during fade must not fail with ForeignPlan");
            assert!(consumer.unsubscribe(h_new));
            break;
        }
    }
    assert!(
        caught_mid_fade,
        "should observe active crossfade before completion with 16-frame renders"
    );

    // Stopping partway through the observed crossfade must succeed cleanly and end telemetry!
    playback
        .stop()
        .expect("orderly stop() partway through observed crossfade must succeed");
    let mut buf = vec![0.0_f32; 256];
    let read = consumer.read(h_master, &mut buf).unwrap();
    assert!(read.ended, "stopping playback must mark telemetry ended");
}

#[test]
fn namespace_fences_remap_cloned_spectrogram_gets_fresh_id_flush_no_decay_and_freerun_exact_window()
{
    let sr = DeviceSampleRate::DVD_QUALITY;

    // 1. Cross-namespace remap refusal: two projects with identical local IDs but different
    // ProjectNamespace MUST NOT remap taps across each other.
    let (doc, assets) = decode_fixture();
    let cand_a = doc.into_candidate();
    let mut cand_b = cand_a.clone();
    let other_ns = perty_project::identity::ProjectNamespace::from_bytes([0x5A; 16]);
    let other_authority =
        AllocationAuthority::open(perty_project::identity::AllocationState::new(other_ns));
    let mut other_batch = other_authority.begin();
    for _ in 0..cand_a.allocation.high_water().as_u64() {
        let _: NodeId = other_batch.allocate().unwrap();
    }
    cand_b.allocation = other_batch.candidate_snapshot(&other_authority).unwrap();
    let snap_a = snapshot_from_candidate(cand_a, assets.clone());
    let snap_b = snapshot_from_candidate(cand_b, assets);
    let prog_a = PreparedArrangementProgram::compile(&snap_a, sr).unwrap();
    let prog_b = PreparedArrangementProgram::compile(&snap_b, sr).unwrap();
    let master_id = snap_a.document().data().master.id;
    let slot_a = prog_a
        .observation()
        .resolve(&ObservationTarget::MasterBus { bus: master_id })
        .unwrap();
    assert_eq!(
        prog_a
            .observation()
            .remap_slot(slot_a, prog_b.observation()),
        None,
        "remap_slot must refuse remapping across distinct ProjectNamespaces (ADR-0084)"
    );

    // 2. Cloned SpectrogramAnalyzer gets a distinct instance_id and heatmap revision.
    let mut sg = SpectrogramAnalyzer::new(SpectrogramConfig::default_for(sr)).unwrap();
    sg.push_mono(&sine_mono(1000.0, sr.as_u32(), 2048, 0.5, 0.0));
    let sg_clone = sg.clone();
    assert_ne!(sg.instance_id(), sg_clone.instance_id());
    let mut scene_a = VizScene::default();
    let mut scene_b = VizScene::default();
    build_spectrogram_scene(&sg, &SpectrogramViewSpec::default(), &mut scene_a);
    build_spectrogram_scene(&sg_clone, &SpectrogramViewSpec::default(), &mut scene_b);
    let rev = |s: &VizScene| {
        s.primitives
            .iter()
            .find_map(|p| match p {
                VizPrimitive::Heatmap2D { revision, .. } => Some(*revision),
                _ => None,
            })
            .unwrap()
    };
    assert_ne!(rev(&scene_a), rev(&scene_b));

    // 3. Repeated SpectrumAnalyzer::flush() with 0 new frames causes zero peak decay.
    let bin_freq = FftSize::N2048.bin_frequency_hz(sr, 43);
    let mut spec = SpectrumAnalyzer::new(SpectrumConfig {
        sample_rate: sr,
        fft_size: FftSize::N2048,
        window: WindowFunction::Hann,
        hop_size: 512,
        smoothing: SmoothingFactor::NONE,
        floor: DecibelFloor::STANDARD,
        gain: DisplayGain::UNITY,
        peak_decay_db_per_sec: 24.0,
    })
    .unwrap();
    spec.push_mono(&sine_mono(f64::from(bin_freq), sr.as_u32(), 2048, 1.0, 0.0));
    let peak_before = spec.peak_hold_db()[43];
    for _ in 0..10 {
        spec.flush();
    }
    assert!(
        (spec.peak_hold_db()[43] - peak_before).abs() < 1e-5,
        "flushing without advancing audio frames must not decay peak hold"
    );

    // 4. Free-running oscilloscope displays complete window immediately at `window_frames`.
    let mut free_scope = OscilloscopeAnalyzer::new(OscilloscopeConfig {
        sample_rate: sr,
        window_frames: 16,
        trigger: TriggerMode::FreeRun,
        hysteresis: 0.0,
        gain: DisplayGain::UNITY,
        initially_frozen: false,
    })
    .unwrap();
    let samples = vec![0.42_f32; 16];
    free_scope.push_mono(&samples);
    assert_eq!(free_scope.frame().left, samples);

    // 5. Oscilloscope trigger marker applies frame display gain.
    let trig = TriggerMode::RisingEdge(TriggerLevel::new(0.25).unwrap());
    let mut gained_scope = OscilloscopeAnalyzer::new(OscilloscopeConfig {
        sample_rate: sr,
        window_frames: 16,
        trigger: trig,
        hysteresis: 0.0,
        gain: DisplayGain::new(2.0).unwrap(),
        initially_frozen: false,
    })
    .unwrap();
    let mut ramp = vec![0.4_f32; 17];
    ramp[0] = 0.0;
    gained_scope.push_mono(&ramp);
    let mut scope_scene = VizScene::default();
    build_oscilloscope_scene(
        gained_scope.frame(),
        &OscilloscopeViewSpec {
            trigger_overlay: Some(trig),
            ..OscilloscopeViewSpec::default()
        },
        &mut scope_scene,
    );
    let trig_y = scope_scene
        .primitives
        .iter()
        .find_map(|p| match p {
            VizPrimitive::MarkerLine {
                horizontal: true,
                pos,
                role: perty_render::viz::VizRole::MarkerTrigger,
                ..
            } => Some(*pos),
            _ => None,
        })
        .expect("trigger marker line");
    // Level 0.25 * gain 2.0 = +0.5 on [-1, +1] -> norm 0.75 -> y = 1.0 - 0.75 = 0.25!
    assert!(
        (trig_y - 0.25).abs() < 1e-4,
        "expected gain-scaled trigger marker at y=0.25, got {trig_y}"
    );

    // 6. Waveform overview past recording end aligns buckets with playhead and bounds query size.
    let pcm_short = vec![0.5_f32; 1000];
    let mm = WaveformMipmap::build(&pcm_short, 1).unwrap();
    let mut dummy = Vec::new();
    assert!(matches!(
        mm.query_range(0, 0, 1000, usize::MAX, &mut dummy),
        Err(AnalysisError::InvalidSize {
            field: "target_buckets"
        })
    ));
    let mut wf_scene = VizScene::default();
    assert!(matches!(
        WaveformBucketCount::new(1),
        Err(VizError::OutOfRange {
            field: "target_buckets",
            ..
        })
    ));
    build_waveform_overview_scene(
        &mm,
        &WaveformViewSpec {
            channel: WaveformChannel::LEFT,
            start_frame: WaveformFrame::ZERO,
            end_frame: WaveformFrame::new(2000),
            target_buckets: WaveformBucketCount::new(64).unwrap(),
            playhead_frame: Some(WaveformFrame::new(1000)),
            loop_range: None,
        },
        &mut wf_scene,
    );
    let max_x = wf_scene
        .primitives
        .iter()
        .find_map(|p| match p {
            VizPrimitive::MinMaxBand { xs, .. } => xs.last().copied(),
            _ => None,
        })
        .expect("waveform band");
    assert!(
        (max_x - 0.5).abs() < 1e-4,
        "1000-frame waveform in [0..2000) viewport must end at x=0.5, got {max_x}"
    );

    // 7. Spectrogram rows above Nyquist remain 0.0, and narrow-band tones between row centers
    // (bin 210 = 9843.75 Hz at 48 kHz / 1024 FFT / 64 rows) are preserved via max-pooling.
    let sr_low = DeviceSampleRate::new(32_000).unwrap(); // Nyquist = 16 kHz
    let mut sg_low = SpectrogramAnalyzer::new(SpectrogramConfig::default_for(sr_low)).unwrap();
    // Feed a 15.5 kHz sine near Nyquist.
    sg_low.push_mono(&sine_mono(15_500.0, 32_000, 2048, 0.9, 0.0));
    let mut sg_scene = VizScene::default();
    build_spectrogram_scene(&sg_low, &SpectrogramViewSpec::default(), &mut sg_scene);
    let (width, values) = sg_scene
        .primitives
        .iter()
        .find_map(|p| match p {
            VizPrimitive::Heatmap2D { width, values, .. } => Some((*width, values)),
            _ => None,
        })
        .expect("heatmap");
    // Top row is 20 kHz > 16 kHz Nyquist -> must be strictly 0.0!
    assert!(
        values[..width].iter().all(|&v| v == 0.0),
        "spectrogram rows above Nyquist must stay empty (0.0)"
    );

    let mut sg_mid = SpectrogramAnalyzer::new(SpectrogramConfig::default_for(sr)).unwrap();
    let bin_210_hz = f64::from(FftSize::N1024.bin_frequency_hz(sr, 210));
    sg_mid.push_mono(&sine_mono(bin_210_hz, sr.as_u32(), 2048, 0.9, 0.0));
    build_spectrogram_scene(&sg_mid, &SpectrogramViewSpec::default(), &mut sg_scene);
    let max_cell = sg_scene
        .primitives
        .iter()
        .find_map(|p| match p {
            VizPrimitive::Heatmap2D { values, .. } => values.iter().copied().max_by(f32::total_cmp),
            _ => None,
        })
        .unwrap_or(0.0);
    assert!(
        max_cell > 0.9,
        "bin-210 tone between log-frequency row centers must not vanish, got max={max_cell}"
    );

    // 8. Tuner rejects pitches outside representable MIDI 0..=127 range instead of clamping,
    // and includes `max_lag` so narrow high-frequency bands (4000..4100 Hz at 48 kHz) lock.
    let mut high_tuner = TunerAnalyzer::new(TunerConfig {
        sample_rate: sr,
        min_frequency: perty_core::Hertz::new(100.0).unwrap(),
        max_frequency: perty_core::Hertz::new(10_000.0).unwrap(),
        reference_a4: perty_core::Hertz::new(220.0).unwrap(),
        yin_threshold: 0.15,
        min_rms: 1e-3,
    })
    .unwrap();
    // 8 kHz relative to A4 = 220 Hz is MIDI ~131.2 > 127 -> must return None.
    high_tuner.push_mono(&sine_mono(8000.0, sr.as_u32(), 4096, 0.5, 0.0));
    assert!(
        high_tuner.estimate().is_none(),
        "pitch above MIDI 127 must be rejected rather than clamped"
    );

    let mut narrow_tuner = TunerAnalyzer::new(TunerConfig {
        sample_rate: sr,
        min_frequency: perty_core::Hertz::new(4000.0).unwrap(),
        max_frequency: perty_core::Hertz::new(4100.0).unwrap(),
        reference_a4: perty_core::Hertz::A4,
        yin_threshold: 0.15,
        min_rms: 1e-3,
    })
    .unwrap();
    narrow_tuner.push_mono(&sine_mono(4050.0, sr.as_u32(), 512, 0.5, 0.0));
    let narrow_est = narrow_tuner
        .estimate()
        .expect("4050 Hz tone in [4000, 4100] Hz range must lock using max_lag");
    assert!(
        (narrow_est.frequency.as_f32() - 4050.0).abs() < 15.0,
        "expected ~4050 Hz, got {}",
        narrow_est.frequency
    );
}

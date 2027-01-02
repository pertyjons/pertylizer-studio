//! Pad synth, beat detector and frequency shifter.
use super::*;

// ============================================================================
// Falsifier 1 (A3.1): PadSynth exact A4 pitch across 44.1 / 48 / 96 / 192 kHz
// ============================================================================
#[test]
fn a3_1_pad_synth_plays_exact_440hz_across_sample_rates() {
    for sr in [44_100.0_f32, 48_000.0, 96_000.0, 192_000.0] {
        let rate = SampleRate::new(sr).unwrap();
        let settings = PadSynthSettings {
            bandwidth: norm(0.1),
            tilt: norm(0.8),
            detune: norm(0.0),
            base_freq: hz(261.63),
            level: norm(1.0),
        };
        let (prepared, mut state, table, mut history) = prepare_node_with_table(
            IrNodeKind::PadSynth { settings },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        // Capture ~0.25 s so frequency resolution is <= 4 Hz at every sample rate.
        let total = ((0.25 * sr) as usize).next_multiple_of(64);
        let mut out = vec![0.0_f32; total];
        let trigger = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(440.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        for (block_idx, chunk) in out.chunks_mut(64).enumerate() {
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut history,
                table: &table,
                timeline: QuantumTimeline::linear(None),
                controls: if block_idx == 0 { &trigger } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            };
            kernels::pad_synth(&prepared, &mut state, &mut io);
        }
        let steady = &out[total / 4..];
        let peak = find_peak_hz(steady, 400.0, 480.0, 1.0, f64::from(sr));
        let err_pct = ((peak - 440.0) / 440.0).abs() * 100.0;
        assert!(
            err_pct < 0.2,
            "PadSynth at {sr} Hz: fundamental peak {peak:.2} Hz deviates {err_pct:.3}% from 440 Hz"
        );
        // Ensure energy at 440 Hz strongly dominates the old ~9.8 kHz buggy fundamental.
        let mag_440 = dft_mag_hann(steady, 440.0, f64::from(sr));
        let mag_buggy = dft_mag_hann(
            steady,
            440.0 * (261.63 * 4096.0 / f64::from(sr)),
            f64::from(sr),
        );
        assert!(
            mag_440 > mag_buggy * 5.0,
            "PadSynth at {sr} Hz: 440 Hz ({mag_440}) must dominate unscaled harmonic ({mag_buggy})"
        );
    }

    // base_freq = 0.0 is an accepted native value and must keep the prepared table silent.
    let zero_pad = PadSynthSettings {
        bandwidth: norm(0.1),
        tilt: norm(0.8),
        detune: norm(0.0),
        base_freq: hz(0.0),
        level: norm(1.0),
    };
    let (p_zero, mut s_zero, t_zero, mut h_zero) = prepare_node_with_table(
        IrNodeKind::PadSynth { settings: zero_pad },
        SampleRate::DVD_QUALITY,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut zero_out = [99.0_f32; 64];
    let trig_zero = [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(440.0).unwrap(),
        ),
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_TRIGGER,
            ParameterValue::ONE,
        ),
    ];
    kernels::pad_synth(
        &p_zero,
        &mut s_zero,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut zero_out,
            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
            channels: ChannelLayout::Mono,
            history: &mut h_zero,
            table: &t_zero,
            timeline: QuantumTimeline::linear(None),
            controls: &trig_zero,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    assert!(
        zero_out.iter().all(|&v| v == 0.0),
        "PadSynth base_freq=0.0 must stay silent (got {:?})",
        &zero_out[..4]
    );

    // High base_freq near Nyquist (23,990 Hz @ 48 kHz) with detune=1.0 must keep harmonic 1
    // in-band instead of silencing the entire prepared table.
    let hi_pad = PadSynthSettings {
        bandwidth: norm(0.1),
        tilt: norm(0.8),
        detune: norm(1.0),
        base_freq: hz(23_990.0),
        level: norm(1.0),
    };
    let (p_hi, mut s_hi, t_hi, mut h_hi) = prepare_node_with_table(
        IrNodeKind::PadSynth { settings: hi_pad },
        SampleRate::DVD_QUALITY,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let table_peak = t_hi[..4096].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        table_peak > 0.99,
        "PadSynth near-Nyquist base_freq=23990 Hz with detune=1.0 must populate and normalize table (table_peak={table_peak})"
    );
    let mut hi_out = [0.0_f32; 4096];
    for (b, chunk) in hi_out.chunks_mut(64).enumerate() {
        kernels::pad_synth(
            &p_hi,
            &mut s_hi,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut h_hi,
                table: &t_hi,
                timeline: QuantumTimeline::linear(None),
                controls: if b == 0 { &trig_zero } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let hi_peak = hi_out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        hi_peak > 1e-3,
        "PadSynth near-Nyquist base_freq=23990 Hz with detune=1.0 must produce non-silent output (peak={hi_peak})"
    );

    // Extended [-8, +8] octave pitch CV must advance phase at the un-clamped tuned frequency:
    // 1) 440 Hz + 6 octaves = 28,160 Hz at 96 kHz (above 20 kHz, below 48 kHz Nyquist).
    // 2) 110 Hz - 8 octaves = 0.4296875 Hz at 48 kHz (below 1 Hz).
    {
        let pad_cv = PadSynthSettings {
            bandwidth: norm(0.05),
            tilt: norm(0.8),
            detune: norm(0.0),
            base_freq: hz(261.63),
            level: norm(1.0),
        };
        let (p_hi96, mut s_hi96, t_hi96, mut h_hi96) = prepare_node_with_table(
            IrNodeKind::PadSynth { settings: pad_cv },
            SampleRate::new(96_000.0).unwrap(),
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig_hi96 = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(440.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        let cv_pos6 = [6.0_f32; 64];
        let mut out_hi96 = vec![0.0_f32; 96_000 / 8];
        for (b, chunk) in out_hi96.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_pos6);
            kernels::pad_synth(
                &p_hi96,
                &mut s_hi96,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_hi96,
                    table: &t_hi96,
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig_hi96 } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let mag_28160 = dft_mag_hann(&out_hi96, 28_160.0, 96_000.0);
        let mag_20000 = dft_mag_hann(&out_hi96, 20_000.0, 96_000.0);
        assert!(
            mag_28160 > mag_20000 * 10.0,
            "PadSynth 440 Hz +6 oct @ 96 kHz must advance at 28,160 Hz, not clamped 20 kHz (28160={mag_28160}, 20000={mag_20000})"
        );

        let (p_sub, mut s_sub, t_sub, mut h_sub) = prepare_node_with_table(
            IrNodeKind::PadSynth { settings: pad_cv },
            SampleRate::DVD_QUALITY,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig_sub = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(110.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        let cv_neg8 = [-8.0_f32; 64];
        let mut out_sub = vec![0.0_f32; 16_384];
        for (b, chunk) in out_sub.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_neg8);
            kernels::pad_synth(
                &p_sub,
                &mut s_sub,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_sub,
                    table: &t_sub,
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig_sub } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let PreparedNode::PadSynth { base_bin, .. } = p_sub else {
            panic!("expected PadSynth");
        };
        let table_len = t_sub.len();
        let mut max_err_unclamped = 0.0_f32;
        let mut max_err_clamped_1hz = 0.0_f32;
        for (i, &sample) in out_sub.iter().enumerate() {
            let expected_phase =
                (i as f64 * (110.0_f64 / 256.0) / (base_bin * 48_000.0)).rem_euclid(1.0);
            let pos = expected_phase * table_len as f64;
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            let expected =
                t_sub[idx % table_len] * (1.0 - frac) + t_sub[(idx + 1) % table_len] * frac;
            max_err_unclamped = max_err_unclamped.max((sample - expected).abs());

            let clamped_phase = (i as f64 * 1.0_f64 / (base_bin * 48_000.0)).rem_euclid(1.0);
            let cpos = clamped_phase * table_len as f64;
            let cidx = cpos as usize;
            let cfrac = (cpos - cidx as f64) as f32;
            let clamped =
                t_sub[cidx % table_len] * (1.0 - cfrac) + t_sub[(cidx + 1) % table_len] * cfrac;
            max_err_clamped_1hz = max_err_clamped_1hz.max((sample - clamped).abs());
        }
        assert!(
            max_err_unclamped < 1e-5 && max_err_clamped_1hz > 1e-2,
            "PadSynth 110 Hz -8 oct must advance phase at ~0.4297 Hz, not clamped 1 Hz (unclamped_err={max_err_unclamped}, clamped_1hz_err={max_err_clamped_1hz})"
        );
    }
}

// ============================================================================
// Falsifier 2 (A3.2): BeatDetector one-pole filter direction and step response
// ============================================================================
#[test]
fn a3_2_beat_detector_step_response_scales_monotonically_with_filter_freq() {
    let rate = SampleRate::DVD_QUALITY;
    let run_step = |cutoff: f32| -> Vec<f32> {
        let settings = BeatDetectorSettings {
            sensitivity: norm(0.5),
            filter_freq: hz(cutoff),
            hold_time: ms(50.0),
        };
        let (prepared, mut state, mut history) =
            prepare_voice_control_node(IrNodeKind::BeatDetector { settings }, rate);
        let input = [1.0_f32; 64];
        let mut out = [0.0_f32; 64];
        let mut gate = [0.0_f32; 64];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&input);
        let mut io = NodeIo {
            assignments: Default::default(),
            auxiliary: [Some(&mut gate), None, None],
            out: &mut out,
            inputs,
            channels: ChannelLayout::Mono,
            history: &mut history,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        };
        kernels::beat_detector(&prepared, &mut state, &mut io);
        out.to_vec()
    };
    let fast = run_step(150.0);
    let slow = run_step(50.0);
    assert!(
        fast[0] < 0.05,
        "BeatDetector at 150 Hz / 48 kHz must not jump >50% in 1 sample (got {})",
        fast[0]
    );
    assert!(
        slow[16] < fast[16],
        "Lower filter_freq (50 Hz -> {}) must rise slower than higher filter_freq (150 Hz -> {})",
        slow[16],
        fast[16]
    );
}

// ============================================================================
// Falsifier 4 (A3.4): FrequencyShifter >20 dB SSB image rejection
// ============================================================================
#[test]
fn a3_4_frequency_shifter_achieves_strong_ssb_image_rejection() {
    let rate = SampleRate::DVD_QUALITY;
    let sr = f64::from(rate.as_f32());
    for (mode, wanted_hz, image_hz) in [
        (
            perty_engine::inserts::FrequencyShifterMode::Up,
            1100.0,
            900.0,
        ),
        (
            perty_engine::inserts::FrequencyShifterMode::Down,
            900.0,
            1100.0,
        ),
    ] {
        let settings = FrequencyShifterSettings {
            shift: perty_engine::quantities::FrequencyOffset::new(100.0).unwrap(),
            mix: norm(1.0),
            mode,
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::FrequencyShifter { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let frames = 8192;
        let mut audio = vec![0.0_f32; frames * 2];
        for i in 0..frames {
            let s = (std::f64::consts::TAU * 1000.0 * i as f64 / sr).sin() as f32;
            audio[i * 2] = s;
            audio[i * 2 + 1] = s;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut history,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            };
            kernels::frequency_shifter(&prepared, &mut state, &mut io);
        }
        let left: Vec<f32> = audio[4096 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let wanted = dft_mag_hann(&left, wanted_hz, sr);
        let image = dft_mag_hann(&left, image_hz, sr);
        let rejection_db = 20.0 * (wanted / image.max(1e-12)).log10();
        assert!(
            rejection_db > 30.0,
            "FrequencyShifter mode={mode:?}: SSB rejection {rejection_db:.2} dB must exceed 30 dB (wanted={wanted}, image={image})"
        );
    }
}

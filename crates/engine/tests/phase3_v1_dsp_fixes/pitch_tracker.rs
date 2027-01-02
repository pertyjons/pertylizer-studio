//! Pitch tracker lock, snap and silence.
use super::*;

// ============================================================================
// Falsifier 3 (A3.3): PitchTracker pure 440 Hz lock, default sensitivity,
// silence gate-off, and smoothing=1.0 first-lock snap
// ============================================================================
#[test]
fn a3_3_pitch_tracker_locks_440hz_at_default_sensitivity_snaps_and_closes_on_silence() {
    for rate in [
        SampleRate::CD_QUALITY,
        SampleRate::DVD_QUALITY,
        SampleRate::new(192_000.0).unwrap(),
    ] {
        let settings = PitchTrackerSettings {
            sensitivity: norm(0.5),
            min_freq: hz(50.0),
            max_freq: hz(2000.0),
            smoothing: norm(1.0),
        };
        let (prepared, mut state, mut history) =
            prepare_voice_control_node(IrNodeKind::PitchTracker { settings }, rate);
        let sr = f64::from(rate.as_f32());
        let mut locked_cv = 0.0_f32;
        let mut ever_opened = false;
        // Feed 4096 frames of pure 440 Hz sine.
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                input[i] = (std::f64::consts::TAU * 440.0 * n as f64 / sr).sin() as f32 * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut gate), None, None],
                out: &mut cv,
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
            kernels::pitch_tracker(&prepared, &mut state, &mut io);
            if b == 63 {
                ever_opened = gate[63] > 0.5;
                locked_cv = cv[63];
            }
        }
        assert!(
            ever_opened,
            "PitchTracker gate must open on a pure 440 Hz sine at default sensitivity=0.5 (rate={} Hz)",
            rate.as_f32()
        );
        let tracked_hz = 261.63 * 2.0_f32.powf(locked_cv);
        let err_pct = ((tracked_hz - 440.0) / 440.0).abs() * 100.0;
        assert!(
            err_pct < 1.0,
            "PitchTracker with smoothing=1.0 must snap and track 440 Hz within 1% at {} Hz (got {tracked_hz:.2} Hz)",
            rate.as_f32()
        );

        // Now feed 4096 frames of digital silence: gate must close cleanly.
        let silence = [0.0_f32; 64];
        let mut final_gate = 1.0_f32;
        for b in 0..64 {
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&silence);
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut gate), None, None],
                out: &mut cv,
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
            kernels::pitch_tracker(&prepared, &mut state, &mut io);
            if b == 63 {
                final_gate = gate[63];
            }
        }
        assert_eq!(
            final_gate,
            0.0,
            "PitchTracker gate must close after input drops to silence (rate={} Hz)",
            rate.as_f32()
        );
    }

    // Boundary-lag tone: 1976.5625 Hz at 48 kHz (period 24.285 -> integer peak at minimum=24).
    // Parabolic interpolation at boundary lag must track 1976.5625 Hz and keep gate open.
    let rate = SampleRate::DVD_QUALITY;
    let settings = PitchTrackerSettings {
        sensitivity: norm(0.5),
        min_freq: hz(50.0),
        max_freq: hz(2000.0),
        smoothing: norm(1.0),
    };
    let (prepared, mut state, mut history) =
        prepare_voice_control_node(IrNodeKind::PitchTracker { settings }, rate);
    let mut boundary_gate = 0.0_f32;
    let mut boundary_cv = 0.0_f32;
    for b in 0..64 {
        let mut input = [0.0_f32; 64];
        for i in 0..64 {
            let n = b * 64 + i;
            input[i] = (std::f64::consts::TAU * 1976.5625 * n as f64 / 48_000.0).sin() as f32 * 0.5;
        }
        let mut cv = [0.0_f32; 64];
        let mut gate = [0.0_f32; 64];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&input);
        kernels::pitch_tracker(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut gate), None, None],
                out: &mut cv,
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
            },
        );
        if b == 63 {
            boundary_gate = gate[63];
            boundary_cv = cv[63];
        }
    }
    assert!(
        boundary_gate > 0.5,
        "PitchTracker must open gate on 1976.5625 Hz tone at minimum lag boundary"
    );
    let boundary_hz = 261.63 * 2.0_f32.powf(boundary_cv);
    assert!(
        ((boundary_hz - 1976.5625) / 1976.5625).abs() < 0.01,
        "PitchTracker boundary interpolation must track 1976.5625 Hz within 1% (got {boundary_hz:.2} Hz)"
    );

    // Short fractional periods (within max_freq=8000 Hz):
    // 6785 Hz & 7600 Hz at 44.1 kHz, plus 7500 Hz at 32 kHz (4.27-sample period).
    let hi_settings = PitchTrackerSettings {
        sensitivity: norm(0.5),
        min_freq: hz(50.0),
        max_freq: hz(8000.0),
        smoothing: norm(1.0),
    };
    for (sr_f32, target_hz) in [
        (44_100.0_f32, 6785.0_f64),
        (44_100.0_f32, 7600.0_f64),
        (32_000.0_f32, 7500.0_f64),
    ] {
        let rate_hi = SampleRate::new(sr_f32).unwrap();
        let (p_hi, mut s_hi, mut h_hi) = prepare_voice_control_node(
            IrNodeKind::PitchTracker {
                settings: hi_settings,
            },
            rate_hi,
        );
        let mut hi_gate = 0.0_f32;
        let mut hi_cv = 0.0_f32;
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                input[i] = (std::f64::consts::TAU * target_hz * n as f64 / f64::from(sr_f32)).sin()
                    as f32
                    * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            kernels::pitch_tracker(
                &p_hi,
                &mut s_hi,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_hi,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 63 {
                hi_gate = gate[63];
                hi_cv = cv[63];
            }
        }
        assert!(
            hi_gate > 0.5,
            "PitchTracker must open gate on {target_hz} Hz at {sr_f32} Hz"
        );
        let hi_hz = 261.63 * 2.0_f32.powf(hi_cv);
        assert!(
            ((f64::from(hi_hz) - target_hz) / target_hz).abs() < 0.015,
            "PitchTracker must track {target_hz} Hz fundamental at {sr_f32} Hz (got {hi_hz:.1} Hz)"
        );
    }

    // Low-frequency tone with smoothing=1.0 must wait for a full 2048-sample analysis window
    // instead of latching a biased partial-window frequency on the first 512-sample hop.
    {
        let low_settings = PitchTrackerSettings {
            sensitivity: norm(0.5),
            min_freq: hz(50.0),
            max_freq: hz(200.0),
            smoothing: norm(1.0),
        };
        let rate_48k = SampleRate::DVD_QUALITY;
        let (p_lo, mut s_lo, mut h_lo) = prepare_voice_control_node(
            IrNodeKind::PitchTracker {
                settings: low_settings,
            },
            rate_48k,
        );
        let mut lo_gate = 0.0_f32;
        let mut lo_cv = 0.0_f32;
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                input[i] = (std::f64::consts::TAU * 130.0 * n as f64 / 48_000.0).sin() as f32 * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            kernels::pitch_tracker(
                &p_lo,
                &mut s_lo,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_lo,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 63 {
                lo_gate = gate[63];
                lo_cv = cv[63];
            }
        }
        assert!(
            lo_gate > 0.5,
            "PitchTracker must open gate on 130 Hz at 48 kHz"
        );
        let lo_hz = 261.63 * 2.0_f32.powf(lo_cv);
        assert!(
            ((f64::from(lo_hz) - 130.0) / 130.0).abs() < 0.01,
            "PitchTracker must lock 130 Hz within 1% even with smoothing=1.0 (got {lo_hz:.2} Hz)"
        );
    }

    // Unsupported low frequency whose true period exceeds the 1024-sample autocorrelation
    // lag ceiling (e.g. 160 Hz at 192 kHz, period 1200) must keep the gate closed instead
    // of locking onto the 1024-sample search boundary (187.5 Hz).
    {
        let out_of_range = PitchTrackerSettings {
            sensitivity: norm(0.5),
            min_freq: hz(50.0),
            max_freq: hz(200.0),
            smoothing: norm(0.0),
        };
        let rate_192k = SampleRate::new(192_000.0).unwrap();
        let (p_oob, mut s_oob, mut h_oob) = prepare_voice_control_node(
            IrNodeKind::PitchTracker {
                settings: out_of_range,
            },
            rate_192k,
        );
        let mut max_gate = 0.0_f32;
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                input[i] =
                    (std::f64::consts::TAU * 160.0 * n as f64 / 192_000.0).sin() as f32 * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            kernels::pitch_tracker(
                &p_oob,
                &mut s_oob,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_oob,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            for &g in &gate {
                max_gate = max_gate.max(g);
            }
        }
        assert!(
            max_gate < 0.5,
            "PitchTracker must keep gate closed when true period exceeds lag ceiling (160 Hz @ 192 kHz)"
        );
    }

    // In-range tone just above min_freq whose fractional period rounds up past `floor(sr/min_freq)`
    // (401.1 Hz @ 48 kHz, period 119.67 -> integer peak at lag 120, min_freq = 401 Hz) must still
    // open the gate and track accurately.
    {
        let edge_low = PitchTrackerSettings {
            sensitivity: norm(0.5),
            min_freq: hz(401.0),
            max_freq: hz(2000.0),
            smoothing: norm(0.0),
        };
        let rate_48k = SampleRate::DVD_QUALITY;
        let (p_el, mut s_el, mut h_el) =
            prepare_voice_control_node(IrNodeKind::PitchTracker { settings: edge_low }, rate_48k);
        let mut edge_gate = 0.0_f32;
        let mut edge_cv = 0.0_f32;
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                input[i] = (std::f64::consts::TAU * 401.1 * n as f64 / 48_000.0).sin() as f32 * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            kernels::pitch_tracker(
                &p_el,
                &mut s_el,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_el,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 63 {
                edge_gate = gate[63];
                edge_cv = cv[63];
            }
        }
        assert!(
            edge_gate > 0.5,
            "PitchTracker must open gate for in-range 401.1 Hz tone near min_freq=401 Hz"
        );
        let edge_hz = 261.63 * 2.0_f32.powf(edge_cv);
        assert!(
            ((f64::from(edge_hz) - 401.1) / 401.1).abs() < 0.01,
            "PitchTracker must track 401.1 Hz within 1% (got {edge_hz:.2} Hz)"
        );
    }

    // Out-of-range high tones whose 2x subharmonic falls inside [min_freq, max_freq]
    // (375 Hz @ 192 kHz, sensitivity=0.5/0.3/0.05; 470 Hz @ 192 kHz, sensitivity=0.3;
    // AND 400 Hz @ 192 kHz with max_freq=399.5 where the fundamental peaks right at
    // lag = minimum = 480) must keep the gate closed instead of locking onto a subharmonic.
    for (target_hz, max_freq_hz, sensitivity) in [
        (375.0_f64, 350.0_f32, 0.5_f32),
        (375.0_f64, 350.0_f32, 0.3_f32),
        (375.0_f64, 350.0_f32, 0.05_f32),
        (470.0_f64, 350.0_f32, 0.3_f32),
        (400.0_f64, 399.5_f32, 0.05_f32),
    ] {
        let upper_oob = PitchTrackerSettings {
            sensitivity: norm(sensitivity),
            min_freq: hz(50.0),
            max_freq: hz(max_freq_hz),
            smoothing: norm(0.0),
        };
        let rate_192k = SampleRate::new(192_000.0).unwrap();
        let (p_hi_oob, mut s_hi_oob, mut h_hi_oob) = prepare_voice_control_node(
            IrNodeKind::PitchTracker {
                settings: upper_oob,
            },
            rate_192k,
        );
        let mut max_gate = 0.0_f32;
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                input[i] =
                    (std::f64::consts::TAU * target_hz * n as f64 / 192_000.0).sin() as f32 * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            kernels::pitch_tracker(
                &p_hi_oob,
                &mut s_hi_oob,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_hi_oob,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            for &g in &gate {
                max_gate = max_gate.max(g);
            }
        }
        assert!(
            max_gate < 0.5,
            "PitchTracker must keep gate closed when {target_hz} Hz > max_freq={max_freq_hz} Hz at 192 kHz (sensitivity={sensitivity})"
        );
    }

    // Valid fundamental with a 5x or 10x stronger 2nd harmonic (375 Hz + k*750 Hz at 48 kHz,
    // sensitivity=0.3) must open the gate and lock 375 Hz both when 750 Hz is above
    // max_freq (600 Hz) and when 750 Hz is inside the default range (2000 Hz).
    for (harmonic_gain, max_freq_hz) in [
        (5.0_f64, 600.0_f32),
        (5.0_f64, 2000.0_f32),
        (10.0_f64, 600.0_f32),
        (10.0_f64, 2000.0_f32),
    ] {
        let harm_settings = PitchTrackerSettings {
            sensitivity: norm(0.3),
            min_freq: hz(50.0),
            max_freq: hz(max_freq_hz),
            smoothing: norm(0.0),
        };
        let (p_hm, mut s_hm, mut h_hm) = prepare_voice_control_node(
            IrNodeKind::PitchTracker {
                settings: harm_settings,
            },
            SampleRate::DVD_QUALITY,
        );
        let mut hm_gate = 0.0_f32;
        let mut hm_cv = 0.0_f32;
        for b in 0..64 {
            let mut input = [0.0_f32; 64];
            for i in 0..64 {
                let n = b * 64 + i;
                let s1 = (std::f64::consts::TAU * 375.0 * n as f64 / 48_000.0).sin();
                let s2 = (std::f64::consts::TAU * 750.0 * n as f64 / 48_000.0).sin();
                input[i] = ((s1 + harmonic_gain * s2) / (1.0 + harmonic_gain)) as f32 * 0.5;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&input);
            kernels::pitch_tracker(
                &p_hm,
                &mut s_hm,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_hm,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 63 {
                hm_gate = gate[63];
                hm_cv = cv[63];
            }
        }
        assert!(
            hm_gate > 0.5,
            "PitchTracker must open gate for 375 Hz fundamental even with {harmonic_gain}x stronger 750 Hz harmonic (max_freq={max_freq_hz})"
        );
        let hm_hz = 261.63 * 2.0_f32.powf(hm_cv);
        assert!(
            ((f64::from(hm_hz) - 375.0) / 375.0).abs() < 0.01,
            "PitchTracker must track 375 Hz fundamental beneath {harmonic_gain}x 750 Hz harmonic (max_freq={max_freq_hz}, got {hm_hz:.2} Hz)"
        );
    }
}

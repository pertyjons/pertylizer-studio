//! High sample rates and minor fixes.
use super::*;

// ============================================================================
// Falsifier 12 (A3.11, A3.15): High-sample-rate invariance (48 vs 96 vs 192 kHz)
// and minor A3.15 defects (VocalTract, Convolver, Vocoder, ReverseGateReverb,
// SpatialPanner, NoiseType::Brown, MechanicalNoise, KineticModulator, RingMod, AmFormant)
// ============================================================================
#[test]
fn a3_15_high_sample_rate_invariance_and_minor_dsp_fixes() {
    let rate_48 = SampleRate::DVD_QUALITY;
    let rate_96 = SampleRate::new(96_000.0).unwrap();
    let rate_192 = SampleRate::new(192_000.0).unwrap();

    // 1. Vocoder scales max window up to 50 ms at 192 kHz (9600 frames, not capped at 2048).
    let voc = VocoderSettings {
        order: perty_engine::voice::StepCount::new(18),
        window_size: ms(50.0),
        mix: norm(1.0),
        sidechain_enabled: false,
    };
    assert_eq!(
        timing_of(IrNodeKind::Vocoder { settings: voc }, rate_192)
            .history
            .as_u64(),
        9600
    );

    // 2. Convolver scales 2 s IR ceiling to 192 kHz (384,000 IR samples, > 4x 48 kHz frames).
    let conv_hall = ConvolverSettings {
        source: perty_engine::inserts::ConvolverSource::Generated(ImpulseResponse::Hall),
        decay: ConvolverDecay::FULL,
        mix: norm(1.0),
        pre_delay: ms(0.0),
        brightness: norm(0.3),
        dynamic: norm(0.0),
    };
    let h48 = timing_of(
        IrNodeKind::Convolver {
            settings: conv_hall,
        },
        rate_48,
    )
    .history
    .as_u64();
    let h192 = timing_of(
        IrNodeKind::Convolver {
            settings: conv_hall,
        },
        rate_192,
    )
    .history
    .as_u64();
    assert!(
        h192 > h48 * 3,
        "Convolver 192 kHz IR history ({h192}) must scale with sample rate rather than truncating at 96,000 samples (h48={h48})"
    );

    // 3. ReverseGateReverb triggers on anti-phase stereo and scales RMS window with sample rate.
    let rgr = ReverseGateReverbSettings {
        window: ms(100.0),
        mode: ReverseGateMode::Gate,
        trigger: ReverseGateTrigger::Threshold,
        threshold: Decibels::new(-20.0).unwrap(),
        gate_time: ms(50.0),
        mix: norm(1.0),
    };
    let trigger_ms = |rate: SampleRate| -> f64 {
        let (p, mut st, mut h) = prepare_node(
            IrNodeKind::ReverseGateReverb { settings: rgr },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let sr = rate.as_f32();
        // Align pre_frames to the 256-sample RMS window at 192 kHz (also a multiple of 64 at 48 kHz)
        // so both rates start the burst cleanly at RMS window boundary count == 0.
        let pre_frames = ((0.105 * sr) as usize).next_multiple_of(256); // 105 ms quiet pre-fill (> 100 ms window)
        let burst_frames = ((0.015 * sr) as usize).next_multiple_of(64);
        let total = pre_frames + burst_frames;
        let mut audio = vec![0.0_f32; total * 2];
        // Quiet anti-phase pre-fill (-40 dBFS, below -20 dB threshold) so the captured window
        // contains non-zero audio when the loud anti-phase burst triggers playback.
        for i in 0..pre_frames {
            audio[i * 2] = 0.01;
            audio[i * 2 + 1] = -0.01;
        }
        for i in pre_frames..total {
            // Pure anti-phase stereo: (L + R) * 0.5 == 0.0!
            audio[i * 2] = 0.5;
            audio[i * 2 + 1] = -0.5;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::reverse_gate_reverb(
                &p,
                &mut st,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut h,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let first_nz = audio[pre_frames * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .position(|f| f[0].abs() > 1e-4 || f[1].abs() > 1e-4)
            .expect("ReverseGateReverb must trigger on anti-phase stereo");
        first_nz as f64 / f64::from(sr) * 1000.0
    };
    let t48 = trigger_ms(rate_48);
    let t192 = trigger_ms(rate_192);
    assert!(
        (t48 - t192).abs() < 0.25,
        "ReverseGateReverb RMS trigger time must match across sample rates: 48k={t48:.3} ms, 192k={t192:.3} ms"
    );

    // 4. SpatialPanner at 192 kHz achieves full ~95-sample ITD (not capped at 63) + per-sample CV.
    let panner_right = SpatialPannerSettings {
        x: bip(1.0),
        y: bip(0.0),
        z: bip(0.0),
        diffusion: norm(0.0),
        er_level: norm(0.0),
        direct_level: norm(1.0),
        absorption: norm(0.0),
        air_absorption: norm(0.0),
        distance: norm(1.0),
    };
    let (p_sp, mut s_sp, mut h_sp) = prepare_node(
        IrNodeKind::SpatialPanner {
            settings: panner_right,
        },
        rate_192,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    assert_eq!(
        s_sp,
        NodeState::initial(&p_sp),
        "freshly constructed SpatialPannerState must satisfy PartialEq reflexivity"
    );
    let mut left_192 = vec![0.0_f32; 256];
    let mut right_192 = vec![0.0_f32; 256];
    for b in 0..4 {
        let mut inp = [0.0_f32; 64];
        if b == 0 {
            inp[0] = 1.0;
        }
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&inp);
        kernels::spatial_panner(
            &p_sp,
            &mut s_sp,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut right_192[b * 64..(b + 1) * 64]), None, None],
                out: &mut left_192[b * 64..(b + 1) * 64],
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_sp,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let pk_r = right_192
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap()
        .0;
    let pk_l = left_192
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap()
        .0;
    let itd_samples = pk_l.saturating_sub(pk_r);
    assert!(
        (85..=105).contains(&itd_samples),
        "SpatialPanner 192 kHz hard-right ITD must be ~95 samples (got {itd_samples}, not capped at 63)"
    );
    // Head-shadow scaling at 192 kHz must stay continuous near center (no 1e-4 threshold jump).
    let shadow_hf_rms = |x_pos: f32| -> f32 {
        let panner = SpatialPannerSettings {
            x: bip(x_pos),
            y: bip(1.0),
            z: bip(0.0),
            diffusion: norm(0.0),
            er_level: norm(0.0),
            direct_level: norm(1.0),
            absorption: norm(0.0),
            air_absorption: norm(0.0),
            distance: norm(1.0),
        };
        let (p, mut st, mut h) = prepare_node(
            IrNodeKind::SpatialPanner { settings: panner },
            rate_192,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let mut l_out = [0.0_f32; 64];
        let mut r_out = [0.0_f32; 64];
        let mut tone = [0.0_f32; 64];
        for (i, sample) in tone.iter_mut().enumerate() {
            *sample = (std::f32::consts::TAU * 10_000.0 * i as f32 / 192_000.0).sin();
        }
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&tone);
        kernels::spatial_panner(
            &p,
            &mut st,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut r_out), None, None],
                out: &mut l_out,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        (l_out[32..].iter().map(|v| v * v).sum::<f32>() / 32.0).sqrt()
    };
    let s_zero = shadow_hf_rms(0.0);
    let s_below = shadow_hf_rms(0.0001);
    let s_above = shadow_hf_rms(0.0003);
    assert!(
        (s_zero - s_below).abs() < 0.01 && (s_below - s_above).abs() < 0.01,
        "SpatialPanner 192 kHz head-shadow must be continuous across median plane ({s_zero} vs {s_below} vs {s_above})"
    );

    // 5. NoiseType::Brown maintains consistent RMS between 48 kHz and 192 kHz.
    let brown_rms = |rate: SampleRate| -> f64 {
        let settings = NoiseSettings {
            color: NoiseType::Brown,
            level: gain(1.0),
            seed: VoiceNoiseSeed::new(42),
        };
        let (p, mut st, mut h) = prepare_node(
            IrNodeKind::Noise { settings },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let frames = ((0.5 * rate.as_f32()) as usize).next_multiple_of(64);
        let mut out = vec![0.0_f32; frames];
        for chunk in out.chunks_mut(64) {
            kernels::noise(
                &p,
                &mut st,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    channels: ChannelLayout::Mono,
                    history: &mut h,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        (out.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / out.len() as f64).sqrt()
    };
    let rms48 = brown_rms(rate_48);
    let rms192 = brown_rms(rate_192);
    let ratio_db = 20.0 * (rms192 / rms48).log10();
    assert!(
        ratio_db.abs() < 3.0,
        "Brown noise RMS must stay consistent across 48 kHz ({rms48:.3}) and 192 kHz ({rms192:.3}): {ratio_db:.2} dB"
    );

    // 6. MechanicalNoise KeyUp does not fire when not held.
    let mech = MechanicalNoiseSettings {
        noise_type: MechanicalNoiseType::KeyUp,
        duration: ms(10.0),
        cutoff: hz(2000.0),
        vel_sens: norm(0.5),
        level: gain(1.0),
        seed: VoiceNoiseSeed::new(7),
    };
    let (p_m, mut s_m, mut h_m) = prepare_node(
        IrNodeKind::MechanicalNoise { settings: mech },
        rate_48,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let release_only = [TimedControl::parameter(
        QuantumOffset::ZERO,
        kernels::SAMPLER_TRIGGER,
        ParameterValue::ZERO,
    )];
    let mut m_out = [0.0_f32; 64];
    kernels::mechanical_noise(
        &p_m,
        &mut s_m,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut m_out,
            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
            channels: ChannelLayout::Mono,
            history: &mut h_m,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &release_only,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    assert!(
        m_out.iter().all(|&v| v == 0.0),
        "MechanicalNoise KeyUp must not fire when note was never held"
    );

    // 7. KineticModulator zeroes vel/acc when stopped and negates vel on reverse PingPong.
    let kin = KineticModulatorSettings {
        curve: EasingCurve::Linear,
        duration: sec(0.01), // 480 samples per leg at 48 kHz
        loop_mode: KineticLoopMode::PingPong,
        overshoot: norm(0.0),
        bipolar: false,
        retrigger: true,
    };
    let (p_k, mut s_k, mut h_k) =
        prepare_voice_control_node(IrNodeKind::KineticModulator { settings: kin }, rate_48);
    // Before trigger: idle -> vel == 0, acc == 0.
    let mut k_pos = [0.0_f32; 64];
    let mut k_vel = [0.0_f32; 64];
    let mut k_acc = [0.0_f32; 64];
    kernels::kinetic_modulator(
        &p_k,
        &mut s_k,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [Some(&mut k_vel), Some(&mut k_acc), None],
            out: &mut k_pos,
            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
            channels: ChannelLayout::Mono,
            history: &mut h_k,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    assert!(
        k_vel.iter().all(|&v| v == 0.0),
        "idle KineticModulator vel must be 0"
    );
    assert!(
        k_acc.iter().all(|&v| v == 0.0),
        "idle KineticModulator acc must be 0"
    );
    // Trigger and run 640 frames (10 quanta): frames 0..479 go forward (vel > 0), 480..639 reverse (vel < 0).
    let trig = [TimedControl::parameter(
        QuantumOffset::ZERO,
        kernels::SAMPLER_TRIGGER,
        ParameterValue::ONE,
    )];
    let mut all_vel = vec![0.0_f32; 640];
    let mut all_pos = vec![0.0_f32; 640];
    let mut all_acc = vec![0.0_f32; 640];
    for b in 0..10 {
        kernels::kinetic_modulator(
            &p_k,
            &mut s_k,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [
                    Some(&mut all_vel[b * 64..(b + 1) * 64]),
                    Some(&mut all_acc[b * 64..(b + 1) * 64]),
                    None,
                ],
                out: &mut all_pos[b * 64..(b + 1) * 64],
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut h_k,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: if b == 0 { &trig } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert!(
        all_vel[100] > 0.0,
        "forward PingPong leg must have positive velocity"
    );
    assert!(
        all_vel[550] < 0.0,
        "reverse PingPong leg must have negative velocity"
    );

    // 8. AmFormant evaluates vowel_cv per sample (mid-quantum step changes sample 32 immediately).
    let am = AmFormantSettings {
        vowel: norm(0.0),
        carrier_ratio: perty_engine::quantities::Ratio::new(1.0).unwrap(),
        depth: norm(0.5),
        level: norm(1.0),
    };
    let (p_am, mut s_am_a, mut h_am_a) = prepare_node(
        IrNodeKind::AmFormant { settings: am },
        rate_48,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut s_am_b = s_am_a;
    let mut h_am_b = h_am_a.clone();
    let mut cv_zero = [0.0_f32; 64];
    let mut cv_step = [0.0_f32; 64];
    cv_step[32..].fill(0.8);
    let am_trig = [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(220.0).unwrap(),
        ),
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_TRIGGER,
            ParameterValue::ONE,
        ),
    ];
    let mut out_a = [0.0_f32; 64];
    let mut out_b = [0.0_f32; 64];
    let mut in_a = [InputBuffer::Unpatched; MAX_INPUTS];
    in_a[1] = InputBuffer::Patched(&cv_zero);
    let mut in_b = [InputBuffer::Unpatched; MAX_INPUTS];
    in_b[1] = InputBuffer::Patched(&cv_step);
    kernels::am_formant(
        &p_am,
        &mut s_am_a,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out_a,
            inputs: in_a,
            channels: ChannelLayout::Mono,
            history: &mut h_am_a,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &am_trig,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    kernels::am_formant(
        &p_am,
        &mut s_am_b,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out_b,
            inputs: in_b,
            channels: ChannelLayout::Mono,
            history: &mut h_am_b,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &am_trig,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    assert_eq!(out_a[..32], out_b[..32]);
    assert!(
        out_a[32..]
            .iter()
            .zip(&out_b[32..])
            .any(|(a, b)| (a - b).abs() > 0.01),
        "AmFormant must respond to mid-quantum vowel_cv change starting at frame 32"
    );
    let _ = &mut cv_zero;

    // 9. RingMod DsfSaw is band-limited at high carrier frequency.
    let rm = RingModSettings {
        carrier_freq: hz(5000.0),
        carrier_wave: Waveform::DsfSaw,
        mix: norm(1.0),
        freq_ratio: perty_engine::quantities::Ratio::new(1.0).unwrap(),
        key_track: norm(0.0),
    };
    let (p_rm, mut s_rm, mut h_rm) = prepare_node(
        IrNodeKind::RingMod { settings: rm },
        rate_48,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut rm_out = vec![0.0_f32; 4096];
    let dc = [1.0_f32; 64];
    for chunk in rm_out.chunks_mut(64) {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&dc);
        kernels::ring_mod(
            &p_rm,
            &mut s_rm,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_rm,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    // With 5 kHz carrier at 48 kHz, 5th harmonic (25 kHz) aliases to 23 kHz on a naive saw
    // (~14 dB below fundamental), whereas band-limited DsfSaw stops at harmonic 4 (20 kHz).
    let rm_fund = dft_mag_hann(&rm_out[1024..], 5000.0, 48_000.0);
    let rm_alias = dft_mag_hann(&rm_out[1024..], 23_000.0, 48_000.0);
    let rm_rej_db = 20.0 * (rm_fund / rm_alias.max(1e-12)).log10();
    assert!(
        rm_rej_db > 50.0,
        "RingMod DsfSaw must suppress 23 kHz alias >50 dB (got {rm_rej_db:.1} dB)"
    );
    // Above-Nyquist DsfSaw carrier (20 kHz * 2.0 = 40 kHz at 48 kHz) must output silence, not an 8 kHz alias.
    let rm_hi = RingModSettings {
        carrier_freq: hz(20_000.0),
        carrier_wave: Waveform::DsfSaw,
        mix: norm(1.0),
        freq_ratio: perty_engine::quantities::Ratio::new(2.0).unwrap(), // 2.0x -> 40 kHz
        key_track: norm(0.0),
    };
    let (p_rm_hi, mut s_rm_hi, mut h_rm_hi) = prepare_node(
        IrNodeKind::RingMod { settings: rm_hi },
        rate_48,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut rm_hi_out = [99.0_f32; 64];
    let mut rm_hi_in = [InputBuffer::Unpatched; MAX_INPUTS];
    rm_hi_in[0] = InputBuffer::Patched(&dc);
    kernels::ring_mod(
        &p_rm_hi,
        &mut s_rm_hi,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut rm_hi_out,
            inputs: rm_hi_in,
            channels: ChannelLayout::Mono,
            history: &mut h_rm_hi,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    assert!(
        rm_hi_out.iter().all(|&v| v == 0.0),
        "RingMod DsfSaw above Nyquist must output exact silence (got {:?})",
        &rm_hi_out[..4]
    );

    // 10. VocalTract keeps consistent formant peak across 48 kHz, 96 kHz, and 192 kHz.
    let vt_peak = |rate: SampleRate| -> f64 {
        let vt = VocalTractSettings {
            tongue: norm(0.5),
            constriction: norm(0.2),
            lips: norm(0.7),
            length: norm(0.5),
            nasality: norm(0.0),
            breathiness: norm(0.0),
            level: norm(1.0),
        };
        let (p, mut st, mut h) = prepare_node(
            IrNodeKind::VocalTract { settings: vt },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let sr = rate.as_f32();
        let frames = ((0.15 * sr) as usize).next_multiple_of(64);
        let mut out = vec![0.0_f32; frames];
        let trig = [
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
        for (b, chunk) in out.chunks_mut(64).enumerate() {
            kernels::vocal_tract(
                &p,
                &mut st,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    channels: ChannelLayout::Mono,
                    history: &mut h,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        // Spectral centroid over 200..3000 Hz measures vocal tract formant placement.
        let steady = &out[frames / 3..];
        let mut num = 0.0_f64;
        let mut den = 0.0_f64;
        let mut f = 220.0;
        while f <= 2860.0 {
            let m = dft_mag_hann(steady, f, f64::from(sr));
            num += f * m;
            den += m;
            f += 110.0;
        }
        num / den.max(1e-12)
    };
    let c48 = vt_peak(rate_48);
    let c44 = vt_peak(SampleRate::CD_QUALITY);
    let c22 = vt_peak(SampleRate::new(22_050.0).unwrap());
    let c96 = vt_peak(rate_96);
    let c192 = vt_peak(rate_192);
    assert!(
        ((c44 - c48) / c48).abs() < 0.12
            && ((c22 - c48) / c48).abs() < 0.12
            && ((c96 - c48) / c48).abs() < 0.12
            && ((c192 - c48) / c48).abs() < 0.15,
        "VocalTract formant centroid must remain consistent across integer and fractional sample rates: 22.05k={c22:.1} Hz, 44.1k={c44:.1} Hz, 48k={c48:.1} Hz, 96k={c96:.1} Hz, 192k={c192:.1} Hz"
    );
    // Abrupt downward pitch jump (880 Hz -> 110 Hz) without retrigger must not spike excitation 8x.
    {
        let vt = VocalTractSettings {
            tongue: norm(0.5),
            constriction: norm(0.2),
            lips: norm(0.7),
            length: norm(0.5),
            nasality: norm(0.0),
            breathiness: norm(0.0),
            level: norm(1.0),
        };
        let (p_vt, mut s_vt, mut h_vt) = prepare_node(
            IrNodeKind::VocalTract { settings: vt },
            rate_48,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig_hi = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(880.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        let drop_lo = [TimedControl::parameter(
            QuantumOffset::new(32).unwrap(),
            kernels::SAMPLER_PITCH,
            ParameterValue::new(110.0).unwrap(),
        )];
        let mut steady_peak = 0.0_f32;
        let mut jump_peak = 0.0_f32;
        for b in 0..40 {
            let mut chunk = [0.0_f32; 64];
            let ctrl: &[TimedControl] = if b == 0 {
                &trig_hi
            } else if b == 20 {
                &drop_lo
            } else {
                &[]
            };
            kernels::vocal_tract(
                &p_vt,
                &mut s_vt,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut chunk,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    channels: ChannelLayout::Mono,
                    history: &mut h_vt,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: ctrl,
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            let pk = chunk.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
            if (10..20).contains(&b) {
                steady_peak = steady_peak.max(pk);
            } else if (20..24).contains(&b) {
                jump_peak = jump_peak.max(pk);
            }
        }
        assert!(
            steady_peak > 0.01 && jump_peak < steady_peak * 2.0,
            "VocalTract 880->110 Hz pitch jump must not produce an 8x derivative transient (steady={steady_peak:.4}, jump={jump_peak:.4})"
        );
    }
    // 192 kHz vs 96 kHz at 6 kHz excitation: tube excitation runs on the invariant 96 kHz
    // clock so 192 kHz never drops every second flow difference (odd samples at 192 kHz
    // match 96 kHz bit-for-bit).
    {
        let vt6k = VocalTractSettings {
            tongue: norm(0.5),
            constriction: norm(0.2),
            lips: norm(0.7),
            length: norm(0.5),
            nasality: norm(0.0),
            breathiness: norm(0.0),
            level: norm(1.0),
        };
        let trig6k = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(6000.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        let render_vt = |sr: SampleRate, n_blocks: usize| -> Vec<f32> {
            let (p, mut s, mut h) = prepare_node(
                IrNodeKind::VocalTract { settings: vt6k },
                sr,
                ExecutionScope::Voice,
                ChannelLayout::Mono,
            );
            let mut out = vec![0.0_f32; n_blocks * 64];
            for (b, chunk) in out.chunks_mut(64).enumerate() {
                kernels::vocal_tract(
                    &p,
                    &mut s,
                    &mut NodeIo {
                        assignments: Default::default(),
                        auxiliary: [None, None, None],
                        out: chunk,
                        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                        channels: ChannelLayout::Mono,
                        history: &mut h,
                        table: &[],
                        timeline: QuantumTimeline::linear(None),
                        controls: if b == 0 { &trig6k } else { &[] },
                        slots: &[],
                        samples: &[],
                        scripts: Default::default(),
                        sampler_maps: Default::default(),
                    },
                );
            }
            out
        };
        let out96 = render_vt(rate_96, 32);
        let out192 = render_vt(rate_192, 64);
        // Linear interpolation between `prev_out` and `curr_out` has a 1-tube-step (2-sample at
        // 192 kHz) causal delay, so `out192[2 * k + 3]` must equal `out96[k]` bit-for-bit.
        let max_diff = out96[..out96.len() - 1]
            .iter()
            .enumerate()
            .map(|(k, &v96)| (v96 - out192[2 * k + 3]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-6,
            "VocalTract at 192 kHz must run identical 96 kHz glottal excitation without dropping samples (max_diff={max_diff})"
        );
    }

    // 11. ShimmerReverb pitch-shifter produces click-free smooth output across 16,384 frames.
    let shimmer = ShimmerReverbSettings {
        room_size: norm(0.2),
        decay: norm(0.7),
        damping: norm(0.3),
        pre_delay: sec(0.0),
        pitch: Semitones::new(12.0).unwrap(),
        shimmer: norm(1.0),
        mix: norm(1.0),
    };
    let (p_sh, mut s_sh, mut h_sh) = prepare_node(
        IrNodeKind::ShimmerReverb { settings: shimmer },
        rate_48,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let mut sh_audio = vec![0.0_f32; 16_384 * 2];
    for i in 0..16_384 {
        let v = (std::f64::consts::TAU * 440.0 * i as f64 / 48_000.0).sin() as f32 * 0.3;
        sh_audio[i * 2] = v;
        sh_audio[i * 2 + 1] = v;
    }
    for chunk in sh_audio.chunks_mut(128) {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::shimmer_reverb(
            &p_sh,
            &mut s_sh,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_sh,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert!(sh_audio.iter().all(|v| v.is_finite()));
    let sh_tail: Vec<f32> = sh_audio[8192 * 2..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[0])
        .collect();
    let rms_tail =
        (sh_tail.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / sh_tail.len() as f64).sqrt();
    let max_diff = sh_tail
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        rms_tail > 0.05,
        "ShimmerReverb must sustain audible wet shimmer"
    );
    assert!(
        f64::from(max_diff) < rms_tail * 2.5,
        "ShimmerReverb tail must not exhibit pitch-shifter read/write click spikes (max_diff={max_diff:.4}, rms={rms_tail:.4})"
    );

    // 10. SubOscillator DsfSaw must suppress harmonics above Nyquist when extended +8 oct pitch CV
    // drives a 220 Hz sub above 24 kHz at 48 kHz (no 8,320 Hz aliasing).
    {
        let sub_settings = perty_engine::voice::SubOscillatorSettings {
            waveform: perty_engine::voice::SubOscWaveform::DsfSaw,
            octave: perty_engine::voice::SubOscOctave::MinusOne,
            level: Gain::UNITY,
            glide_time: perty_engine::quantities::Seconds::ZERO,
        };
        let (p_sub, mut s_sub, mut h_sub) = prepare_node(
            IrNodeKind::SubOscillator {
                settings: sub_settings,
            },
            rate_48,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig = [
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
        let cv_hi = [8.0_f32; 64];
        let mut sub_out = [99.0_f32; 64];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&cv_hi);
        kernels::sub_oscillator(
            &p_sub,
            &mut s_sub,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut sub_out,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_sub,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &trig,
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        assert!(
            sub_out.iter().all(|&v| v == 0.0),
            "SubOscillator DsfSaw driven above Nyquist (+8 oct CV) must output 0.0 instead of aliasing (got {:?})",
            &sub_out[..4]
        );
    }

    // 10b. RingMod non-DSF and DSF carriers driven above Nyquist via extended pitch CV
    // (8 kHz carrier * 1.0 ratio + +2 octaves CV = 32 kHz @ 48 kHz) must output 0.0 rather than
    // folding back into the audible band or breaking PolyBLEP.
    {
        for wave in [
            Waveform::Sine,
            Waveform::Triangle,
            Waveform::Sawtooth,
            Waveform::Square,
            Waveform::Pulse,
            Waveform::DsfSaw,
        ] {
            let rm_settings = RingModSettings {
                carrier_freq: hz(8_000.0),
                carrier_wave: wave,
                freq_ratio: perty_engine::quantities::Ratio::new(1.0).unwrap(),
                key_track: norm(0.0),
                mix: norm(1.0),
            };
            let (p_rm, mut s_rm, mut h_rm) = prepare_node(
                IrNodeKind::RingMod {
                    settings: rm_settings,
                },
                rate_48,
                ExecutionScope::Voice,
                ChannelLayout::Mono,
            );
            let dry = [0.75_f32; 64];
            let cv_hi = [2.0_f32; 64]; // 8 kHz * 2^2 = 32 kHz >= 24 kHz Nyquist
            let mut rm_out = [99.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&dry);
            inputs[1] = InputBuffer::Patched(&cv_hi);
            kernels::ring_mod(
                &p_rm,
                &mut s_rm,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut rm_out,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_rm,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            assert!(
                rm_out.iter().all(|&v| v == 0.0),
                "RingMod {wave:?} carrier above Nyquist (32 kHz @ 48 kHz) must suppress to 0.0 (got {:?})",
                &rm_out[..4]
            );
        }

        // Sub-ULP phase advance under sustained -8 octaves pitch CV (0.1 Hz * 0.5 * 2^-8 / 48 kHz
        // = 8.14e-9 cycles/sample): once phase reaches ~0.5 (where f32 ULP is 5.96e-8), compensated
        // phase accumulation must keep advancing smoothly rather than stalling permanently.
        let rm_slow = perty_engine::voice::RingModSettings {
            carrier_freq: hz(0.1),
            carrier_wave: perty_engine::voice::Waveform::Sine,
            mix: norm(1.0),
            freq_ratio: perty_engine::quantities::Ratio::new(0.25).unwrap(), // 0.25x
            key_track: norm(0.0),
        };
        let (p_slow, mut s_slow, mut h_slow) = prepare_node(
            IrNodeKind::RingMod { settings: rm_slow },
            rate_48,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let dry_one = [1.0_f32; 64];
        let cv_fast = [8.0_f32; 64]; // 0.1 * 0.25 * 256 = 6.4 Hz -> 3750 samples = 0.5 cycle
        let mut scratch = [0.0_f32; 64];
        for _ in 0..60 {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&dry_one);
            inputs[1] = InputBuffer::Patched(&cv_fast);
            kernels::ring_mod(
                &p_slow,
                &mut s_slow,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut scratch,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_slow,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let mut start_val = 0.0_f32;
        let cv_slow = [-8.0_f32; 64];
        for b in 0..3125 {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&dry_one);
            inputs[1] = InputBuffer::Patched(&cv_slow);
            kernels::ring_mod(
                &p_slow,
                &mut s_slow,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut scratch,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_slow,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 0 {
                start_val = scratch[0];
            }
        }
        let end_val = scratch[63];
        // Over 199,999 samples at dt = 0.1 * 0.25 * 2^-8 / 48000 = 2.0345e-9, phase advances
        // by 0.0004069 cycles (~0.00255 rad), changing sin(2pi*phase) by ~-0.00255 near 0.512.
        let delta = (end_val - start_val).abs();
        assert!(
            (delta - 0.00255).abs() < 0.0002,
            "RingMod carrier at 0.1 Hz * 0.25 with -8 oct CV must advance accurately past phase ~0.5 instead of stalling (start={start_val}, end={end_val}, delta={delta})"
        );

        // AdditiveOsc & FractalOsc at 1 Hz - 8 oct @ 192 kHz (dt = 2.0345e-8 < half-ULP at 0.5)
        // must advance smoothly past phase 0.5 instead of stalling.
        let add_settings = perty_engine::voice::AdditiveOscSettings {
            tilt: norm(1.0),
            odd_even: norm(0.5),
            brightness: norm(0.0),
            randomize: norm(0.0),
            stretch: norm(0.0),
            level: norm(1.0),
            glide_time: sec(0.0),
        };
        let (p_add, mut s_add, mut h_add) = prepare_node(
            IrNodeKind::AdditiveOsc {
                settings: add_settings,
            },
            rate_192,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let set_1hz = [TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(1.0).unwrap(),
        )];
        // Warm up to phase ~0.5 at +8 oct (256 Hz -> 375 samples at 192 kHz = 0.5 cycle).
        let mut add_buf = [0.0_f32; 64];
        for b in 0..6 {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_fast);
            kernels::additive_osc(
                &p_add,
                &mut s_add,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut add_buf,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_add,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &set_1hz } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let mut add_start = 0.0_f32;
        for b in 0..1000 {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_slow);
            kernels::additive_osc(
                &p_add,
                &mut s_add,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut add_buf,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_add,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 0 {
                add_start = add_buf[0];
            }
        }
        assert!(
            (add_buf[63] - add_start).abs() > 0.002,
            "AdditiveOsc at 1 Hz -8 oct @ 192 kHz must advance past phase ~0.5 (start={add_start}, end={})",
            add_buf[63]
        );

        let frac_settings = perty_engine::voice::FractalOscSettings {
            roughness: norm(0.0), // fundamental only (a = 0)
            spacing: norm(0.5),
            dispersion: norm(0.0),
            spread: norm(0.0),
            level: norm(1.0),
            glide_time: sec(0.0),
        };
        let (p_fr, mut s_fr, mut h_fr) = prepare_node(
            IrNodeKind::FractalOsc {
                settings: frac_settings,
            },
            rate_192,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let mut fr_buf = [0.0_f32; 64];
        for b in 0..6 {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_fast);
            kernels::fractal_osc(
                &p_fr,
                &mut s_fr,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut fr_buf,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_fr,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &set_1hz } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let mut fr_start = 0.0_f32;
        for b in 0..1000 {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_slow);
            kernels::fractal_osc(
                &p_fr,
                &mut s_fr,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: &mut fr_buf,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_fr,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            if b == 0 {
                fr_start = fr_buf[0];
            }
        }
        assert!(
            (fr_buf[63] - fr_start).abs() > 0.002,
            "FractalOsc at 1 Hz -8 oct @ 192 kHz must advance past phase ~0.5 (start={fr_start}, end={})",
            fr_buf[63]
        );
    }

    // 10c. AmFormant driven above Nyquist via +7 octaves pitch CV (440 Hz * 128 = 56,320 Hz
    // at 48 kHz) must suppress AC amplitude modulation so no aliased 8,320 Hz sidebands appear.
    {
        let am_settings = perty_engine::voice::AmFormantSettings {
            vowel: norm(0.0),
            carrier_ratio: perty_engine::quantities::Ratio::new(1.0).unwrap(), // 1.0x formant carrier
            depth: norm(1.0),
            level: norm(1.0),
        };
        let (p_am, mut s_am, mut h_am) = prepare_node(
            IrNodeKind::AmFormant {
                settings: am_settings,
            },
            rate_48,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig = [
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
        let mut am_out = vec![0.0_f32; 4096];
        let cv_hi = [7.0_f32; 64]; // 440 * 2^7 = 56,320 Hz (would alias to 8,320 Hz)
        for (b, chunk) in am_out.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_hi);
            kernels::am_formant(
                &p_am,
                &mut s_am,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_am,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        // Carrier F1 at vowel=0.0 (/a/) is 800 Hz; an aliased 8,320 Hz modulator would create
        // strong sidebands at 8,320 +/- 800 Hz (7,520 and 9,120 Hz).
        let carrier_mag = dft_mag_hann(&am_out, 800.0, 48_000.0);
        let alias_sb =
            dft_mag_hann(&am_out, 7_520.0, 48_000.0).max(dft_mag_hann(&am_out, 9_120.0, 48_000.0));
        assert!(
            carrier_mag > 100.0 && alias_sb < carrier_mag * 1e-3,
            "AmFormant +7 oct pitch CV must suppress aliased 8,320 Hz sidebands (carrier={carrier_mag:.4}, alias_sb={alias_sb:.6})"
        );
    }

    // 11. Public timing_of / history_bytes queries must never overflow for extreme constructible
    // SampleRate::new(f32::MAX) across rate-scaled inserts (Convolver, ShimmerReverb, Vocoder).
    {
        let extreme_rate = SampleRate::new(f32::MAX).unwrap();
        let conv_kind = IrNodeKind::Convolver {
            settings: ConvolverSettings {
                source: perty_engine::inserts::ConvolverSource::Generated(ImpulseResponse::Hall),
                decay: ConvolverDecay::new(1.0).unwrap(),
                mix: norm(1.0),
                pre_delay: ms(200.0),
                brightness: norm(1.0),
                dynamic: norm(1.0),
            },
        };
        let shim_kind = IrNodeKind::ShimmerReverb {
            settings: ShimmerReverbSettings {
                room_size: norm(1.0),
                decay: norm(0.8),
                damping: norm(0.5),
                pre_delay: perty_engine::quantities::Seconds::new(0.5).unwrap(),
                pitch: Semitones::new(12.0).unwrap(),
                shimmer: norm(0.5),
                mix: norm(1.0),
            },
        };
        let voc_kind = IrNodeKind::Vocoder {
            settings: VocoderSettings {
                order: perty_engine::voice::StepCount::new(18),
                window_size: ms(50.0),
                mix: norm(1.0),
                sidechain_enabled: false,
            },
        };
        for kind in [conv_kind, shim_kind, voc_kind] {
            let timing = perty_engine::node::timing_of(kind, extreme_rate);
            assert!(timing.history.as_u64() > 0);
            let bytes = perty_engine::node::history_bytes(kind, extreme_rate);
            assert!(bytes > 0);
        }
    }
}

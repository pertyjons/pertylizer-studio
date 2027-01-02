//! Formant filter, fooglers and body resonance.
use super::*;

// ============================================================================
// Falsifier 6 (A3.6): FormantFilter vowel_cv stability + formant -3 dB BW
// ============================================================================
#[test]
fn a3_6_formant_filter_vowel_cv_is_stable_and_bandwidth_matches_spec() {
    let rate = SampleRate::DVD_QUALITY;
    let sr = f64::from(rate.as_f32());

    // 1. Constant vowel_cv=0.2 on vowel=0.2 must equal static vowel=0.3 across 4 quanta.
    let settings_cv = FormantFilterSettings {
        vowel: norm(0.2),
        resonance: norm(0.0),
        cutoff: hz(1000.0),
        mix: norm(1.0),
    };
    let settings_static = FormantFilterSettings {
        vowel: norm(0.3),
        ..settings_cv
    };
    let (p_cv, mut s_cv, mut h_cv) = prepare_node(
        IrNodeKind::FormantFilter {
            settings: settings_cv,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let (p_st, mut s_st, mut h_st) = prepare_node(
        IrNodeKind::FormantFilter {
            settings: settings_static,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let cv_buf = [0.2_f32; 64];
    for b in 0..4 {
        let mut inp = [0.0_f32; 64];
        for i in 0..64 {
            inp[i] = ((b * 64 + i) as f32 * 0.13).sin();
        }
        let mut out_cv = [0.0_f32; 64];
        let mut out_st = [0.0_f32; 64];
        let mut in_cv = [InputBuffer::Unpatched; MAX_INPUTS];
        in_cv[0] = InputBuffer::Patched(&inp);
        in_cv[1] = InputBuffer::Patched(&cv_buf);
        let mut in_st = [InputBuffer::Unpatched; MAX_INPUTS];
        in_st[0] = InputBuffer::Patched(&inp);
        kernels::formant_filter(
            &p_cv,
            &mut s_cv,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut out_cv,
                inputs: in_cv,
                channels: ChannelLayout::Mono,
                history: &mut h_cv,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        kernels::formant_filter(
            &p_st,
            &mut s_st,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut out_st,
                inputs: in_st,
                channels: ChannelLayout::Mono,
                history: &mut h_st,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        for i in 0..64 {
            assert!(
                (out_cv[i] - out_st[i]).abs() < 1e-5,
                "FormantFilter vowel_cv drifted at block {b} frame {i}: {} vs {}",
                out_cv[i],
                out_st[i]
            );
        }
    }

    // 2. Measure -3 dB bandwidth of FormantFilter around /i/ F1 (vowel = 0.5 -> F1 = 270 Hz, bw = 60 Hz).
    let settings_i = FormantFilterSettings {
        vowel: norm(0.5),
        resonance: norm(0.0),
        cutoff: hz(1000.0),
        mix: norm(1.0),
    };
    let (p_i, _, _) = prepare_node(
        IrNodeKind::FormantFilter {
            settings: settings_i,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let probe_gain = |freq_hz: f64| -> f64 {
        let mut st = NodeState::initial(&p_i);
        let mut out = vec![0.0_f32; 4096];
        for (b, chunk) in out.chunks_mut(64).enumerate() {
            let mut inp = [0.0_f32; 64];
            for i in 0..64 {
                inp[i] = (std::f64::consts::TAU * freq_hz * (b * 64 + i) as f64 / sr).sin() as f32;
            }
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&inp);
            kernels::formant_filter(
                &p_i,
                &mut st,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut [],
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
        let tail = &out[2048..];
        (tail.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / tail.len() as f64).sqrt()
    };
    let peak = probe_gain(270.0);
    let target = peak * std::f64::consts::FRAC_1_SQRT_2;
    let mut lo = 270.0;
    while lo > 150.0 && probe_gain(lo) > target {
        lo -= 2.0;
    }
    let mut hi = 270.0;
    while hi < 400.0 && probe_gain(hi) > target {
        hi += 2.0;
    }
    let measured_bw = hi - lo;
    assert!(
        (measured_bw - 60.0).abs() <= 15.0,
        "FormantFilter /i/ F1 -3 dB bandwidth {measured_bw:.1} Hz must be within 25% of 60 Hz (lo={lo}, hi={hi})"
    );

    // 3. Also verify VoiceSynth /i/ F1 energy spread (wider than the buggy ~2 Hz sin(w) filter).
    // VoiceSynth: vowel=0.5 (/i/, F1 = 270 Hz, BW1 = 60 Hz, F2 = 2140 Hz) driven at f0 = 10 Hz
    // produces harmonics every 10 Hz across F1 so we can measure the true -3 dB formant bandwidth.
    let vs = VoiceSynthSettings {
        vowel: norm(0.5),
        formant_shift: norm(0.5),
        breathiness: norm(0.0),
        open_quotient: norm(0.5),
        tilt: norm(0.0),
        vibrato_rate: hz(0.0),
        vibrato_depth: perty_engine::quantities::PitchCents::new(0.0).unwrap(),
        unison_voices: perty_engine::voice::StepCount::new(1),
        unison_detune: perty_engine::quantities::PitchCents::new(0.0).unwrap(),
        unison_spread: norm(0.0),
        level: norm(1.0),
    };
    let (p_vs, mut s_vs, mut h_vs) = prepare_node(
        IrNodeKind::VoiceSynth { settings: vs },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut vs_out = vec![0.0_f32; 14_400]; // 300 ms = 3 full cycles at 10 Hz
    let trig = [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(10.0).unwrap(),
        ),
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_TRIGGER,
            ParameterValue::ONE,
        ),
    ];
    for (b, chunk) in vs_out.chunks_mut(64).enumerate() {
        kernels::voice_synth(
            &p_vs,
            &mut s_vs,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut h_vs,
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
    assert!(vs_out.iter().all(|v| v.is_finite()));
    let steady_vs = &vs_out[4800..];
    let vs_peak = dft_mag_hann(steady_vs, 270.0, sr);
    assert!(vs_peak > 1e-4, "VoiceSynth F1 peak at 270 Hz too weak");
    let vs_half = vs_peak * std::f64::consts::FRAC_1_SQRT_2;
    let freqs: Vec<f64> = (18..=36).map(|k| k as f64 * 10.0).collect();
    let mags: Vec<f64> = freqs
        .iter()
        .map(|&f| dft_mag_hann(steady_vs, f, sr))
        .collect();
    // Linearly interpolate lower and upper -3 dB crossings around 270 Hz (index 9).
    let mut low_3db = freqs[0];
    for idx in (0..9).rev() {
        if mags[idx] <= vs_half {
            let frac = (vs_half - mags[idx]) / (mags[idx + 1] - mags[idx]).max(1e-12);
            low_3db = freqs[idx] + frac * (freqs[idx + 1] - freqs[idx]);
            break;
        }
    }
    let mut high_3db = freqs[freqs.len() - 1];
    for idx in 9..(freqs.len() - 1) {
        if mags[idx + 1] <= vs_half {
            let frac = (mags[idx] - vs_half) / (mags[idx] - mags[idx + 1]).max(1e-12);
            high_3db = freqs[idx] + frac * (freqs[idx + 1] - freqs[idx]);
            break;
        }
    }
    let vs_bw = high_3db - low_3db;
    assert!(
        (45.0..=75.0).contains(&vs_bw),
        "VoiceSynth F1 -3 dB bandwidth must be within 25% of 60 Hz (got {vs_bw:.1} Hz: [{low_3db:.1}, {high_3db:.1}])"
    );

    // FormantFilter sub-0.001 vowel CV transition (0.2 -> 0.201) must be invariant to
    // render block partitioning (one 64-sample block vs two 32-sample blocks).
    let ff_settings = FormantFilterSettings {
        vowel: norm(0.2),
        resonance: norm(0.7),
        cutoff: hz(1000.0),
        mix: norm(1.0),
    };
    let (p_ff64, mut s_ff64, mut h_ff64) = prepare_node(
        IrNodeKind::FormantFilter {
            settings: ff_settings,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let (p_ff32, mut s_ff32, mut h_ff32) = prepare_node(
        IrNodeKind::FormantFilter {
            settings: ff_settings,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut audio_in = [0.0_f32; 64];
    let mut cv_in = [0.2_f32; 64];
    for i in 0..64 {
        audio_in[i] = (i as f32 * 0.17).sin() * 0.5;
        if i >= 32 {
            cv_in[i] = 0.201;
        }
    }
    let mut out_64 = [0.0_f32; 64];
    let mut inputs64 = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs64[0] = InputBuffer::Patched(&audio_in);
    inputs64[1] = InputBuffer::Patched(&cv_in);
    kernels::formant_filter(
        &p_ff64,
        &mut s_ff64,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out_64,
            inputs: inputs64,
            channels: ChannelLayout::Mono,
            history: &mut h_ff64,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    let mut out_32 = [0.0_f32; 64];
    for half in 0..2 {
        let range = half * 32..(half + 1) * 32;
        let mut inputs32 = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs32[0] = InputBuffer::Patched(&audio_in[range.clone()]);
        inputs32[1] = InputBuffer::Patched(&cv_in[range.clone()]);
        kernels::formant_filter(
            &p_ff32,
            &mut s_ff32,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut out_32[range],
                inputs: inputs32,
                channels: ChannelLayout::Mono,
                history: &mut h_ff32,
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
    assert_eq!(
        out_64, out_32,
        "FormantFilter vowel CV modulation must be invariant to render block partitioning"
    );

    // Rapid periodic vowel_cv alternation (0.1 <-> 1.0 every 24 samples at 48 kHz) after a
    // single unit impulse must decay passively rather than pumping Direct Form I states to >1e7.
    let stab_settings = FormantFilterSettings {
        vowel: norm(0.0),
        resonance: norm(0.0),
        cutoff: hz(1000.0),
        mix: norm(1.0),
    };
    let (p_st, mut s_st, mut h_st) = prepare_node(
        IrNodeKind::FormantFilter {
            settings: stab_settings,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut stab_out = vec![0.0_f32; 2048];
    for b in 0..32 {
        let mut inp = [0.0_f32; 64];
        let mut cv = [0.0_f32; 64];
        if b == 0 {
            inp[0] = 1.0;
        }
        for i in 0..64 {
            let n = b * 64 + i;
            cv[i] = if (n / 24) % 2 == 0 { 0.1 } else { 1.0 };
        }
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&inp);
        inputs[1] = InputBuffer::Patched(&cv);
        kernels::formant_filter(
            &p_st,
            &mut s_st,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut stab_out[b * 64..(b + 1) * 64],
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_st,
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
    let max_abs = stab_out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    let tail_abs = stab_out[1536..].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        stab_out.iter().all(|v| v.is_finite()) && max_abs < 2.0 && tail_abs < 0.05,
        "FormantFilter must remain passive and decay under rapid alternating vowel_cv (max={max_abs}, tail={tail_abs})"
    );
}

// ============================================================================
// Falsifier 7 (A3.7): Fooglers trigger excitation and damping=1.0 LP attenuation
// ============================================================================
#[test]
fn a3_7_fooglers_rings_on_trigger_with_zero_input_and_damps_highs_at_max() {
    let rate = SampleRate::DVD_QUALITY;
    let settings = FooglersSettings {
        tap1: norm(0.1),
        tap2: norm(0.3),
        feedback: norm(0.85),
        damping: norm(0.2),
        level: norm(1.0),
    };
    let (prepared, mut state, mut history) = prepare_node(
        IrNodeKind::Fooglers { settings },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut out = vec![0.0_f32; 512];
    let trig = [TimedControl::parameter(
        QuantumOffset::ZERO,
        kernels::SAMPLER_TRIGGER,
        ParameterValue::ONE,
    )];
    for (b, chunk) in out.chunks_mut(64).enumerate() {
        kernels::fooglers(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut history,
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
    let peak = out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        peak > 0.05,
        "Fooglers trigger with zero audio input must excite the resonator (peak={peak})"
    );

    // Compare Nyquist transmission at damping=0.0 vs damping=1.0
    let nyquist_rms = |damp: f32| -> f64 {
        let s = FooglersSettings {
            tap1: norm(0.05),
            tap2: norm(0.05),
            feedback: norm(0.0),
            damping: norm(damp),
            level: norm(1.0),
        };
        let (p, mut st, mut h) = prepare_node(
            IrNodeKind::Fooglers { settings: s },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let mut buf = vec![0.0_f32; 1024];
        for (b, chunk) in buf.chunks_mut(64).enumerate() {
            let mut inp = [0.0_f32; 64];
            for i in 0..64 {
                inp[i] = if (b * 64 + i) % 2 == 0 { 1.0 } else { -1.0 };
            }
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&inp);
            kernels::fooglers(
                &p,
                &mut st,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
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
        }
        (buf[512..]
            .iter()
            .map(|v| f64::from(*v).powi(2))
            .sum::<f64>()
            / 512.0)
            .sqrt()
    };
    let undamped = nyquist_rms(0.0);
    let damped = nyquist_rms(1.0);
    let atten_db = 20.0 * (undamped / damped.max(1e-12)).log10();
    assert!(
        atten_db > 15.0,
        "Fooglers damping=1.0 must strongly attenuate Nyquist (got {atten_db:.1} dB; undamped={undamped}, damped={damped})"
    );
}

// ============================================================================
// Falsifier 9 (A3.9): BodyResonance RBJ bandpass Nyquist zero
// ============================================================================
#[test]
fn a3_9_body_resonance_attenuates_nyquist_to_zero() {
    let rate = SampleRate::DVD_QUALITY;
    let settings = BodyResonanceSettings {
        freq: hz(400.0),
        size: norm(0.4),
        bright: norm(0.5),
        resonance: norm(0.6),
        mix: norm(1.0),
    };
    let (prepared, mut state, mut history) = prepare_node(
        IrNodeKind::BodyResonance { settings },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut out = vec![0.0_f32; 2048];
    for (b, chunk) in out.chunks_mut(64).enumerate() {
        let mut inp = [0.0_f32; 64];
        for i in 0..64 {
            inp[i] = if (b * 64 + i) % 2 == 0 { 1.0 } else { -1.0 };
        }
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&inp);
        kernels::body_resonance(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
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
    }
    let tail_peak = out[1024..].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        tail_peak < 1e-4,
        "BodyResonance RBJ bandpass must have a zero at Nyquist (tail_peak={tail_peak})"
    );
}

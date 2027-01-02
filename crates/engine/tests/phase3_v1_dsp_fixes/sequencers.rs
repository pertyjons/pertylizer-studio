//! Euclidean and Turing machine sources.
use super::*;

// ============================================================================
// Falsifier 8 (A3.8): Euclidean step 0 + external gate & TuringMachine 2-oct CV
// ============================================================================
#[test]
fn a3_8_euclidean_and_turing_machine_external_clock_step0_and_full_two_octave_cv() {
    let rate = SampleRate::DVD_QUALITY;
    // Euclidean: steps=4, pulses=1, rotation=1 -> Bjorklund pattern = [true, false, false, false]
    let euc = EuclideanSettings {
        tempo: Bpm::new(600.0).unwrap(), // samples_per_step = 1200 -> 50% gate = 600 samples
        steps: StepCount::new(4),
        pulses: StepCount::new(1),
        rotation: StepCount::new(1),
        swing: norm(0.0),
    };
    let (p_euc, mut s_euc, mut h_euc) =
        prepare_voice_control_node(IrNodeKind::Euclidean { settings: euc }, rate);
    // Drive external clock with rising edges at frames 0 and 2048.
    let mut gate_out = vec![0.0_f32; 2560];
    let mut accent_out = vec![0.0_f32; 2560];
    for b in 0..40 {
        let mut clk = [0.0_f32; 64];
        if b == 0 || b == 32 {
            clk[0] = 1.0;
        }
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&clk);
        kernels::euclidean(
            &p_euc,
            &mut s_euc,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut accent_out[b * 64..(b + 1) * 64]), None, None],
                out: &mut gate_out[b * 64..(b + 1) * 64],
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_euc,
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
        gate_out[0], 1.0,
        "Euclidean must play step 0 on the first clock edge after reset"
    );
    assert_eq!(
        accent_out[0], 1.0,
        "Euclidean step 0 must carry downbeat accent 1.0"
    );
    assert_eq!(
        gate_out[1000], 0.0,
        "Euclidean external-clock gate must drop low after 50% pulse width rather than latching"
    );
    assert_eq!(
        gate_out[2048], 0.0,
        "Euclidean step 1 must be a rest in (4, 1)"
    );

    // TuringMachine: range=1.0, mutation=1.0, external clock every 2048 samples -> gate drops low,
    // and pitch CV spans upper octave > 1.5 (not clipped at 1.0).
    let tm = TuringMachineSettings {
        tempo: Bpm::new(600.0).unwrap(),
        mutation: norm(1.0),
        range: norm(1.0),
        scale: TuringScale::Chromatic,
        length: StepCount::new(8),
    };
    let (p_tm, mut s_tm, mut h_tm) =
        prepare_voice_control_node(IrNodeKind::TuringMachine { settings: tm }, rate);
    let mut max_cv = 0.0_f32;
    let mut saw_gate_high = false;
    let mut saw_gate_low_between_pulses = false;
    for step in 0..64 {
        for sub in 0..32 {
            let mut clk = [0.0_f32; 64];
            if sub == 0 {
                clk[0] = 1.0;
            }
            let mut cv = [0.0_f32; 64];
            let mut gate = [0.0_f32; 64];
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&clk);
            kernels::turing_machine(
                &p_tm,
                &mut s_tm,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gate), None, None],
                    out: &mut cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_tm,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            for &v in &cv {
                max_cv = max_cv.max(v);
            }
            if step == 0 && sub == 0 && gate[0] > 0.5 {
                saw_gate_high = true;
            }
            if step == 0 && sub == 20 && gate[0] < 0.5 {
                saw_gate_low_between_pulses = true;
            }
        }
    }
    assert!(saw_gate_high, "TuringMachine gate must rise on clock edge");
    assert!(
        saw_gate_low_between_pulses,
        "TuringMachine external-clock gate must drop low rather than latching permanently"
    );
    assert!(
        max_cv > 1.5,
        "TuringMachine range=1.0 must reach upper octave >1.5 V (got max_cv={max_cv})"
    );
    // Downstream 1V/oct consumer (PadSynth) must follow TuringMachine's second-octave CV (> 1.0 V)
    // rather than clamping to +1 octave (880 Hz).
    let pad = PadSynthSettings {
        bandwidth: norm(0.1),
        tilt: norm(0.8),
        detune: norm(0.0),
        base_freq: hz(261.63),
        level: norm(1.0),
    };
    let (p_pad, mut s_pad, t_pad, mut h_pad) = prepare_node_with_table(
        IrNodeKind::PadSynth { settings: pad },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let cv_high = [max_cv; 64];
    let pad_trig = [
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
    let mut pad_out = vec![0.0_f32; 4096];
    for (b, chunk) in pad_out.chunks_mut(64).enumerate() {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&cv_high);
        kernels::pad_synth(
            &p_pad,
            &mut s_pad,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_pad,
                table: &t_pad,
                timeline: QuantumTimeline::linear(None),
                controls: if b == 0 { &pad_trig } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let expected_hz = 440.0 * 2.0_f64.powf(f64::from(max_cv));
    let measured_hz = find_peak_hz(
        &pad_out[1024..],
        expected_hz - 100.0,
        expected_hz + 100.0,
        2.0,
        48_000.0,
    );
    assert!(
        (measured_hz - expected_hz).abs() < 15.0 && measured_hz > 1100.0,
        "PadSynth must track TuringMachine CV={max_cv:.3} (>1 oct) to ~{expected_hz:.1} Hz (got {measured_hz:.1} Hz)"
    );

    // Fast external clock (every 2000 samples at 48 kHz while internal tempo is 120 BPM / 3000-sample half-step):
    // consecutive pulses on both Euclidean (4/4) and TuringMachine must stay cleanly separated (no latching/merging).
    let euc_fast = EuclideanSettings {
        tempo: Bpm::new(120.0).unwrap(),
        steps: StepCount::new(4),
        pulses: StepCount::new(4),
        rotation: StepCount::new(0),
        swing: norm(0.0),
    };
    let (p_ef, mut s_ef, mut h_ef) =
        prepare_voice_control_node(IrNodeKind::Euclidean { settings: euc_fast }, rate);
    let tm_fast = TuringMachineSettings {
        tempo: Bpm::new(120.0).unwrap(),
        mutation: norm(0.0),
        range: norm(1.0),
        scale: TuringScale::Chromatic,
        length: StepCount::new(8),
    };
    let (p_tf, mut s_tf, mut h_tf) =
        prepare_voice_control_node(IrNodeKind::TuringMachine { settings: tm_fast }, rate);
    let total_fast = 8_000usize; // 4 external edges at 0, 2000, 4000, 6000
    let mut euc_gates = vec![0.0_f32; total_fast];
    let mut tm_gates = vec![0.0_f32; total_fast];
    for chunk_idx in 0..(total_fast / 64) {
        let base = chunk_idx * 64;
        let mut clk = [0.0_f32; 64];
        for i in 0..64 {
            if (base + i).is_multiple_of(2000) {
                clk[i] = 1.0;
            }
        }
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&clk);
        let mut dummy_acc = [0.0_f32; 64];
        kernels::euclidean(
            &p_ef,
            &mut s_ef,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut dummy_acc), None, None],
                out: &mut euc_gates[base..base + 64],
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_ef,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        let mut dummy_cv = [0.0_f32; 64];
        kernels::turing_machine(
            &p_tf,
            &mut s_tf,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut tm_gates[base..base + 64]), None, None],
                out: &mut dummy_cv,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_tf,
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
    for edge in 0..4 {
        let start = edge * 2000;
        assert_eq!(
            euc_gates[start], 1.0,
            "Euclidean fast external pulse {edge} must rise"
        );
        assert!(
            euc_gates[start..start + 2000].contains(&0.0),
            "Euclidean fast external pulse {edge} must drop low before next edge"
        );
        assert_eq!(
            tm_gates[start], 1.0,
            "TuringMachine fast external pulse {edge} must rise"
        );
        assert!(
            tm_gates[start..start + 2000].contains(&0.0),
            "TuringMachine fast external pulse {edge} must drop low before next edge"
        );
    }

    // Sub-10ms fast external clock from the very first two pulses (edges at 0, 240, 480, 720)
    // AND sudden mid-stream tempo jump (0, 2000, 2240, 2480): every clock edge must produce a
    // distinct rising edge on both Euclidean and TuringMachine.
    for edges in [
        &[0usize, 240, 480, 720][..],
        &[0usize, 2000, 2240, 2480][..],
    ] {
        let (p_e2, mut s_e2, mut h_e2) =
            prepare_voice_control_node(IrNodeKind::Euclidean { settings: euc_fast }, rate);
        let (p_t2, mut s_t2, mut h_t2) =
            prepare_voice_control_node(IrNodeKind::TuringMachine { settings: tm_fast }, rate);
        let total = (edges[edges.len() - 1] + 512).next_multiple_of(64);
        let mut eg = vec![0.0_f32; total];
        let mut tg = vec![0.0_f32; total];
        for chunk_idx in 0..(total / 64) {
            let base = chunk_idx * 64;
            let mut clk = [0.0_f32; 64];
            for i in 0..64 {
                if edges.contains(&(base + i)) {
                    clk[i] = 1.0;
                }
            }
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&clk);
            let mut dummy_acc = [0.0_f32; 64];
            kernels::euclidean(
                &p_e2,
                &mut s_e2,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut dummy_acc), None, None],
                    out: &mut eg[base..base + 64],
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_e2,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            let mut dummy_cv = [0.0_f32; 64];
            kernels::turing_machine(
                &p_t2,
                &mut s_t2,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut tg[base..base + 64]), None, None],
                    out: &mut dummy_cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_t2,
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
        let count_edges = |sig: &[f32]| -> usize {
            let mut prev = 0.0_f32;
            let mut n = 0usize;
            for &v in sig {
                if v > 0.5 && prev <= 0.5 {
                    n += 1;
                }
                prev = v;
            }
            n
        };
        assert_eq!(
            count_edges(&eg),
            edges.len(),
            "Euclidean must emit one distinct rising edge per clock trigger for {edges:?}"
        );
        assert_eq!(
            count_edges(&tg),
            edges.len(),
            "TuringMachine must emit one distinct rising edge per clock trigger for {edges:?}"
        );
    }

    // Simultaneous SAMPLER_TRIGGER + external clock rising edge while prior measured gate
    // is still high (edges at 0, 2000, 2240 with note retrigger at 2240): both Euclidean and
    // TuringMachine must insert a 1-sample low break so all 3 steps produce distinct rising edges.
    {
        let (p_er, mut s_er, mut h_er) =
            prepare_voice_control_node(IrNodeKind::Euclidean { settings: euc_fast }, rate);
        let (p_tr, mut s_tr, mut h_tr) =
            prepare_voice_control_node(IrNodeKind::TuringMachine { settings: tm_fast }, rate);
        let edges = [0usize, 2000, 2240];
        let total = 3072usize;
        let mut eg = vec![0.0_f32; total];
        let mut tg = vec![0.0_f32; total];
        for chunk_idx in 0..(total / 64) {
            let base = chunk_idx * 64;
            let mut clk = [0.0_f32; 64];
            for i in 0..64 {
                if edges.contains(&(base + i)) {
                    clk[i] = 1.0;
                }
            }
            let retrigger = [TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            )];
            let controls = if base == 2240 { &retrigger[..] } else { &[] };
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&clk);
            let mut dummy_acc = [0.0_f32; 64];
            kernels::euclidean(
                &p_er,
                &mut s_er,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut dummy_acc), None, None],
                    out: &mut eg[base..base + 64],
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_er,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls,
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            let mut dummy_cv = [0.0_f32; 64];
            kernels::turing_machine(
                &p_tr,
                &mut s_tr,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut tg[base..base + 64]), None, None],
                    out: &mut dummy_cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_tr,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls,
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let count_edges = |sig: &[f32]| -> usize {
            let mut prev = 0.0_f32;
            let mut n = 0usize;
            for &v in sig {
                if v > 0.5 && prev <= 0.5 {
                    n += 1;
                }
                prev = v;
            }
            n
        };
        assert_eq!(
            count_edges(&eg),
            3,
            "Euclidean must preserve gate separation when SAMPLER_TRIGGER coincides with external clock edge"
        );
        assert_eq!(
            count_edges(&tg),
            3,
            "TuringMachine must preserve gate separation when SAMPLER_TRIGGER coincides with external clock edge"
        );
    }

    // Slow external clock (period = 24,000 samples @ 48 kHz with 120 BPM internal tempo = 6,000
    // samples/step): once measured on the 2nd pulse, gate width must follow ~50% of the measured
    // external period (12,000 samples), not be capped at half the internal step (3,000 samples).
    {
        let (p_es, mut s_es, mut h_es) =
            prepare_voice_control_node(IrNodeKind::Euclidean { settings: euc_fast }, rate);
        let (p_ts, mut s_ts, mut h_ts) =
            prepare_voice_control_node(IrNodeKind::TuringMachine { settings: tm_fast }, rate);
        let total = 48_000usize; // edges at 0 and 24,000
        let mut eg = vec![0.0_f32; total];
        let mut tg = vec![0.0_f32; total];
        for chunk_idx in 0..(total / 64) {
            let base = chunk_idx * 64;
            let mut clk = [0.0_f32; 64];
            for i in 0..64 {
                if (base + i) == 0 || (base + i) == 24_000 {
                    clk[i] = 1.0;
                }
            }
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&clk);
            let mut dummy_acc = [0.0_f32; 64];
            kernels::euclidean(
                &p_es,
                &mut s_es,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut dummy_acc), None, None],
                    out: &mut eg[base..base + 64],
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_es,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            let mut dummy_cv = [0.0_f32; 64];
            kernels::turing_machine(
                &p_ts,
                &mut s_ts,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut tg[base..base + 64]), None, None],
                    out: &mut dummy_cv,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_ts,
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
        let euc_high = eg[24_000..48_000].iter().filter(|&&v| v > 0.5).count();
        let tm_high = tg[24_000..48_000].iter().filter(|&&v| v > 0.5).count();
        assert_eq!(
            euc_high, 12_000,
            "Euclidean measured external clock gate width must be 50% of 24,000-sample period (got {euc_high})"
        );
        assert_eq!(
            tm_high, 12_000,
            "TuringMachine measured external clock gate width must be 50% of 24,000-sample period (got {tm_high})"
        );
    }

    // Sustained-high external clock with a single rising edge and no second edge must drop low
    // after the fallback half-step duration rather than latching indefinitely.
    let (p_es, mut s_es, mut h_es) =
        prepare_voice_control_node(IrNodeKind::Euclidean { settings: euc_fast }, rate);
    let (p_ts, mut s_ts, mut h_ts) =
        prepare_voice_control_node(IrNodeKind::TuringMachine { settings: tm_fast }, rate);
    let high_clk = [1.0_f32; 64];
    let mut es_tail = 1.0_f32;
    let mut ts_tail = 1.0_f32;
    for b in 0..80 {
        // 80 * 64 = 5120 frames > 3000-sample fallback half-step at 120 BPM / 48 kHz
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&high_clk);
        let mut eg = [0.0_f32; 64];
        let mut ea = [0.0_f32; 64];
        kernels::euclidean(
            &p_es,
            &mut s_es,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut ea), None, None],
                out: &mut eg,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_es,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        let mut tc = [0.0_f32; 64];
        let mut tg = [0.0_f32; 64];
        kernels::turing_machine(
            &p_ts,
            &mut s_ts,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut tg), None, None],
                out: &mut tc,
                inputs,
                channels: ChannelLayout::Mono,
                history: &mut h_ts,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        if b == 79 {
            es_tail = eg[63];
            ts_tail = tg[63];
        }
    }
    assert_eq!(
        es_tail, 0.0,
        "Euclidean sustained-high external clock must drop low rather than latching"
    );
    assert_eq!(
        ts_tail, 0.0,
        "TuringMachine sustained-high external clock must drop low rather than latching"
    );
}
